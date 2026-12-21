mod dpapi;
mod games;
mod redact;
mod storage;
use serde_json::Value as V;
type R<T> = Result<T, String>;
fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn arr(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn val(v: &V) -> String {
    match v {
        V::String(t) => t.clone(),
        V::Number(_) | V::Bool(_) => v.to_string(),
        _ => String::new(),
    }
}
fn iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn network_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "请求超时".into()
    } else {
        format!("网络请求失败：{}", e.without_url())
    }
}
mod logger;
mod notify;
mod qqbot;
mod runner;
mod scheduler;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{menu::MenuItem, AppHandle, Emitter, Manager};
struct Core {
    app: AppHandle,
    store: storage::Store,
    logger: logger::Logger,
    http: reqwest::Client,
    qq: qqbot::Bot,
    queue: tokio::sync::Mutex<()>,
    changed: tokio::sync::Notify,
    catch: AtomicBool,
    next: MenuItem<tauri::Wry>,
    quitting: AtomicBool,
    sessions: Mutex<HashMap<String, V>>,
    system_lock: tokio::sync::Mutex<()>,
    main_label: Mutex<Option<String>>,
    win_seq: AtomicU64,
    win_lock: Mutex<()>,
}
impl Core {
    fn emit(&self, event: &str, v: V) {
        if let Some(label) = self.main_label.lock().unwrap().clone() {
            let _ = self.app.emit_to(&label, event, v);
        }
    }
    fn log(&self, msg: &str) {
        self.emit("event:log", self.logger.log(msg))
    }
    fn quit(&self) {
        self.quitting.store(true, Ordering::Release);
        self.app.exit(0)
    }
}
mod ipc;
mod system;
mod weblogin;
use tauri::{
    menu::{Menu, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
const TITLE: &str = "游戏社区签到助手";
fn show_main_window(app: &AppHandle) -> tauri::Result<()> {
    let core = app.state::<Arc<Core>>();
    let _guard = core.win_lock.lock().unwrap();
    let existing = core
        .main_label
        .lock()
        .unwrap()
        .as_deref()
        .and_then(|label| app.get_webview_window(label));
    let win = if let Some(win) = existing {
        win
    } else {
        // 每次重建使用递增唯一 label，避免 Windows WebView2 销毁重建同名窗口触发 0x80070578 句柄竞态。
        let seq = core.win_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let label = format!("main-{seq}");
        let win = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
            .title(TITLE)
            .inner_size(1080., 720.)
            .min_inner_size(920., 600.)
            .data_directory(core.store.dir.join("webview-main"))
            .on_navigation(|url| {
                matches!(url.scheme(), "tauri" | "http" | "https")
                    && matches!(url.host_str(), Some("tauri.localhost" | "localhost"))
            })
            .build()?;
        *core.main_label.lock().unwrap() = Some(label.clone());
        let a = core.inner().clone();
        win.on_window_event(move |event| match event {
            WindowEvent::CloseRequested { .. } => {
                // 托盘模式放行关闭，最后一个窗口销毁时由 ExitRequested 保活并彻底释放 WebView2 内存。
                if a.quitting.load(Ordering::Acquire)
                    || a.store
                        .settings()
                        .is_ok_and(|c| c["closeBehavior"] == "exit")
                {
                    a.quit()
                } else {
                    a.log("窗口已最小化到托盘并释放界面内存（签到任务继续在后台运行）");
                }
            }
            WindowEvent::Destroyed => {
                let mut cur = a.main_label.lock().unwrap();
                if cur.as_deref() == Some(label.as_str()) {
                    *cur = None;
                }
            }
            _ => (),
        });
        win
    };
    win.show()?;
    let _ = win.unminimize();
    win.set_focus()
}
fn restore(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = show_main_window(&handle) {
            if let Some(core) = handle.try_state::<Arc<Core>>() {
                core.log(&format!("打开主窗口失败：{e}"))
            }
        }
    });
}
fn location(args: &[String]) -> R<(std::path::PathBuf, bool)> {
    if let Some(p) = args.iter().find_map(|arg| arg.strip_prefix("--data-dir=")) {
        if p.trim().is_empty() {
            return Err("数据目录不能为空".into());
        }
        return Ok((std::path::absolute(p).map_err(|e| e.to_string())?, true));
    }
    if cfg!(test) {
        return Err("测试必须提供临时目录".into());
    }
    Ok((
        std::path::PathBuf::from(std::env::var_os("APPDATA").ok_or("未找到应用数据目录")?)
            .join("签到助手"),
        false,
    ))
}
fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let (dir, isolated) = location(&args)?;
    let store = storage::Store::new(dir, isolated)?;
    let logger = logger::Logger::new(store.dir.join("logs"));
    logger.retain(365);
    let show = MenuItem::with_id(app, "show", "显示主界面", true, None::<&str>)?;
    let all = MenuItem::with_id(app, "all", "立即签到全部", true, None::<&str>)?;
    let next = MenuItem::with_id(app, "next", "下次签到：暂无计划", false, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &all, &next, &sep, &quit])?;
    let core = Arc::new(Core {
        app: app.handle().clone(),
        store,
        logger,
        next,
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .pool_idle_timeout(Duration::from_secs(20))
            .build()?,
        queue: Default::default(),
        system_lock: Default::default(),
        changed: Default::default(),
        catch: Default::default(),
        qq: qqbot::Bot::new(),
        quitting: Default::default(),
        sessions: Default::default(),
        main_label: Mutex::new(None),
        win_seq: AtomicU64::new(0),
        win_lock: Mutex::new(()),
    });
    app.manage(core.clone());
    TrayIconBuilder::with_id("signin")
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/32x32.png"
        ))?)
        .tooltip(TITLE)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            ) {
                restore(tray.app_handle())
            }
        })
        .on_menu_event(|app, event| {
            let core = app.state::<Arc<Core>>().inner().clone();
            match event.id.as_ref() {
                "show" => restore(app),
                "all" => {
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = runner::run(&core, None, false).await {
                            core.log(&format!("全部签到异常：{e}"))
                        }
                    });
                }
                "quit" => core.quit(),
                _ => (),
            }
        })
        .build(app)?;
    if !args.iter().any(|x| x == "--hidden") {
        show_main_window(app.handle())?
    }
    tauri::async_runtime::spawn(scheduler::start(core.clone()));
    tauri::async_runtime::spawn(qqbot::poll(core));
    Ok(())
}
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| restore(app)))
        .invoke_handler(tauri::generate_handler![ipc::dispatch])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("签到助手启动失败");
    app.run(|app, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if !app.state::<Arc<Core>>().quitting.load(Ordering::Acquire) {
                api.prevent_exit()
            }
        }
    })
}
#[test]
fn isolated_directory() {
    assert!(location(&[]).is_err());
    let dir = tempfile::tempdir().unwrap();
    let (path, isolated) = location(&[format!("--data-dir={}", dir.path().display())]).unwrap();
    assert!(isolated);
    assert_eq!(path, dir.path());
}
