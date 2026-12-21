use crate::{
    games::{kuro, mihoyo},
    ipc, s, Core, R, V,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
const ORIGINS: [&str; 4] = [
    "https://user.mihoyo.com",
    "https://bbs.mihoyo.com",
    "https://api-takumi.mihoyo.com",
    "https://passport-api.mihoyo.com",
];
const KURO: &str = "https://www.kurobbs.com/mc/home/9";
const SAME_TAB_HOOK: &str = r#"(() => {
  try {
    if (window.__signinSameTabHooked) return;
    window.__signinSameTabHooked = true;
    const origOpen = window.open;
    window.open = function(url) {
      if (typeof url === 'string' && url && !url.startsWith('javascript:')) {
        try {
          const u = new URL(url, location.href);
          if (u.protocol === 'https:') { location.href = u.href; return window; }
        } catch (_) {}
      }
      return origOpen ? origOpen.apply(this, arguments) : null;
    };
    document.addEventListener('click', (e) => {
      const a = e.target && e.target.closest ? e.target.closest('a[target="_blank"]') : null;
      if (a && a.href && a.href.startsWith('https://')) {
        a.removeAttribute('target');
      }
    }, true);
  } catch (_) {}
})();"#;
const KURO_ORIGINS: [&str; 3] = [
    "https://www.kurobbs.com",
    "https://kurobbs.com",
    "https://api.kurobbs.com",
];
const KURO_INIT_HOOK: &str = r#"(() => {
  try {
    if (window.__kuroCaptureHooked) return;
    window.__kuroCaptureHooked = true;
    const cap = { token: '', distinct_id: '' };
    const save = (t, d) => {
      if (typeof t === 'string' && t.trim().length >= 12) cap.token = t.trim();
      if (typeof d === 'string' && d.trim()) cap.distinct_id = d.trim();
    };
    const isKuroUrl = (u) => typeof u === 'string' && /(?:^|\/\/)[^/]*kurobbs\.com/i.test(u);
    const readHeaders = (h) => {
      if (!h) return;
      try {
        if (typeof h.get === 'function') {
          save(h.get('token'), h.get('distinct_id') || h.get('devCode') || h.get('devcode'));
        } else if (Array.isArray(h)) {
          let t = '', d = '';
          for (const pair of h) {
            if (!Array.isArray(pair) || pair.length < 2) continue;
            const k = String(pair[0] || '').toLowerCase();
            if (k === 'token') t = String(pair[1] || '');
            if (k === 'distinct_id' || k === 'devcode') d = d || String(pair[1] || '');
          }
          save(t, d);
        } else if (typeof h === 'object') {
          let t = '', d = '';
          for (const k of Object.keys(h)) {
            const lk = k.toLowerCase();
            if (lk === 'token') t = String(h[k] || '');
            if (lk === 'distinct_id' || lk === 'devcode') d = d || String(h[k] || '');
          }
          save(t, d);
        }
      } catch (_) {}
    };
    const origFetch = window.fetch;
    if (typeof origFetch === 'function') {
      window.fetch = function(input, init) {
        try {
          const url = typeof input === 'string' ? input : (input && input.url) || '';
          if (isKuroUrl(url)) {
            if (init && init.headers) readHeaders(init.headers);
            if (input && input.headers) readHeaders(input.headers);
          }
        } catch (_) {}
        return origFetch.apply(this, arguments).then((res) => {
          try {
            const url = (res && res.url) || (typeof input === 'string' ? input : (input && input.url) || '');
            if (isKuroUrl(url) && /sdkLogin|login/i.test(url)) {
              res.clone().json().then((j) => {
                if (j && j.data && j.data.token) save(j.data.token, j.data.distinct_id || '');
              }).catch(() => {});
            }
          } catch (_) {}
          return res;
        });
      };
    }
    const origOpen = XMLHttpRequest.prototype.open;
    const origSetHeader = XMLHttpRequest.prototype.setRequestHeader;
    const origSend = XMLHttpRequest.prototype.send;
    XMLHttpRequest.prototype.open = function(method, url) {
      this.__kuroUrl = typeof url === 'string' ? url : String(url || '');
      return origOpen.apply(this, arguments);
    };
    XMLHttpRequest.prototype.setRequestHeader = function(name, value) {
      try {
        if (isKuroUrl(this.__kuroUrl)) {
          const lk = String(name || '').toLowerCase();
          if (lk === 'token') save(String(value || ''), '');
          if (lk === 'distinct_id' || lk === 'devcode') save('', String(value || ''));
        }
      } catch (_) {}
      return origSetHeader.apply(this, arguments);
    };
    XMLHttpRequest.prototype.send = function() {
      try {
        if (isKuroUrl(this.__kuroUrl) && /sdkLogin|login/i.test(this.__kuroUrl)) {
          this.addEventListener('load', () => {
            try {
              const j = JSON.parse(this.responseText || '{}');
              if (j && j.data && j.data.token) save(j.data.token, j.data.distinct_id || '');
            } catch (_) {}
          });
        }
      } catch (_) {}
      return origSend.apply(this, arguments);
    };
    window.__kuroReadCaptured = () => cap;
  } catch (_) {}
})();"#;
fn cookie_string(jar: BTreeMap<String, String>) -> Option<String> {
    let has = |key: &str| jar.get(key).is_some_and(|v| !v.trim().is_empty());
    if !(has("cookie_token_v2") || has("cookie_token"))
        || !["account_id_v2", "ltuid_v2", "account_id", "ltuid"]
            .iter()
            .any(|k| has(k))
    {
        return None;
    }
    Some(
        jar.into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; "),
    )
}
// Windows 的同步 Cookie API 会等待 WebView2 主线程回调，必须离开事件线程。
async fn read_cookie(w: WebviewWindow) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        let mut jar = BTreeMap::new();
        for url in ORIGINS {
            if let Ok(items) = w.cookies_for_url(url.parse().ok()?) {
                for item in items {
                    if !item.value().is_empty() {
                        jar.entry(item.name().to_owned())
                            .or_insert_with(|| item.value().to_owned());
                    }
                }
            }
        }
        cookie_string(jar)
    })
    .await
    .ok()
    .flatten()
}
fn extract_kuro_cookie(jar: &BTreeMap<String, String>) -> Option<(String, String)> {
    let token = [
        "user_token",
        "AUTH_TOKEN",
        "auth_token",
        "kuro_token",
        "token",
        "access_token",
    ]
    .iter()
    .find_map(|k| jar.get(*k).filter(|v| v.trim().len() >= 12))?
    .trim()
    .to_owned();
    let distinct = ["distinct_id", "kuro_distinct_id", "devCode", "devcode"]
        .iter()
        .find_map(|k| jar.get(*k).filter(|v| !v.trim().is_empty()))
        .map(|v| v.trim().to_owned())
        .unwrap_or_default();
    Some((token, distinct))
}
async fn read_kuro_cookies(w: WebviewWindow) -> (Option<(String, String)>, Vec<String>) {
    tokio::task::spawn_blocking(move || {
        let mut jar = BTreeMap::new();
        for url in KURO_ORIGINS {
            if let Ok(parsed) = url.parse() {
                if let Ok(items) = w.cookies_for_url(parsed) {
                    for item in items {
                        if !item.value().is_empty() {
                            jar.entry(item.name().to_owned())
                                .or_insert_with(|| item.value().to_owned());
                        }
                    }
                }
            }
        }
        let keys: Vec<String> = jar.keys().cloned().collect();
        (extract_kuro_cookie(&jar), keys)
    })
    .await
    .unwrap_or_default()
}
async fn read_kuro(w: &WebviewWindow) -> Option<V> {
    let (send, mut rx) = tokio::sync::mpsc::channel(1);
    // 仅在库街区顶层域读取，令牌不经过标题、日志、URL 或主窗口。
    // 同时检查请求头捕获、localStorage、sessionStorage 以及嵌套 JSON 字段。
    let script = r#"(() => {
        try {
            const host = location.hostname || '';
            if ((host !== 'kurobbs.com' && !host.endsWith('.kurobbs.com')) || self !== top) return null;
            let token = '', distinct_id = '';
            const pick = (t, d) => {
                if (!token && typeof t === 'string' && t.trim().length >= 12) token = t.trim();
                if (!distinct_id && typeof d === 'string' && d.trim()) distinct_id = d.trim();
            };
            if (typeof window.__kuroReadCaptured === 'function') {
                const c = window.__kuroReadCaptured();
                if (c) pick(c.token, c.distinct_id);
            }
            const tokenKeys = ['AUTH_TOKEN', 'user_token', 'auth_token', 'kuro_token', 'token', 'access_token'];
            const idKeys = ['distinct_id', 'kuro_distinct_id', 'devCode', 'devcode', 'dc'];
            const scanObj = (obj, depth) => {
                if (!obj || typeof obj !== 'object' || depth > 3) return;
                for (const k of Object.keys(obj)) {
                    const lk = k.toLowerCase();
                    const v = obj[k];
                    if (typeof v === 'string') {
                        if (lk === 'token' || lk === 'authtoken' || lk === 'auth_token' || lk === 'usertoken' || lk === 'user_token' || lk === 'accesstoken') pick(v, '');
                        if (lk === 'distinct_id' || lk === 'distinctid' || lk === 'devcode') pick('', v);
                    } else if (v && typeof v === 'object') {
                        scanObj(v, depth + 1);
                    }
                }
            };
            const lsKeys = [];
            for (const store of [localStorage, sessionStorage]) {
                try {
                    for (const k of tokenKeys) pick(store.getItem(k), '');
                    for (const k of idKeys) pick('', store.getItem(k));
                    for (let i = 0; i < store.length; i++) {
                        const k = store.key(i);
                        if (!k) continue;
                        if (store === localStorage) lsKeys.push(k);
                        const raw = store.getItem(k) || '';
                        if (raw.startsWith('{') || raw.startsWith('[')) {
                            try { scanObj(JSON.parse(raw), 0); } catch (_) {}
                        }
                    }
                } catch (_) {}
            }
            return { token, distinct_id, origin: location.origin, lsKeys: lsKeys.slice(0, 20) };
        } catch (e) {
            return { token: '', distinct_id: '', err: String(e && e.message || e) };
        }
    })()"#;
    w.eval_with_callback(script, move |v| {
        let _ = send.try_send(v);
    })
    .ok()?;
    let text = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .ok()??;
    let parsed: V = serde_json::from_str(&text).ok()?;
    // 兼容 WebView2 返回 JSON 字符串二次包裹的情况
    let v = match parsed {
        V::String(inner) => serde_json::from_str(&inner).ok()?,
        other => other,
    };
    if !s(&v["token"]).is_empty() {
        return Some(v);
    }
    let (cookie_hit, cookie_keys) = read_kuro_cookies(w.clone()).await;
    if let Some((tok, dist)) = cookie_hit {
        let d = if !s(&v["distinct_id"]).is_empty() {
            s(&v["distinct_id"]).to_owned()
        } else {
            dist
        };
        return Some(json!({"token": tok, "distinct_id": d}));
    }
    Some(json!({
        "token": "",
        "distinct_id": s(&v["distinct_id"]),
        "diag": {
            "origin": s(&v["origin"]),
            "lsKeys": v["lsKeys"],
            "cookieKeys": cookie_keys.into_iter().take(20).collect::<Vec<_>>()
        }
    }))
}
pub fn cancel(core: &Core, g: &str) -> R<()> {
    if !matches!(g, "kuro" | "mihoyo") {
        return Err("该游戏不支持网页登录".into());
    }
    if let Some(w) = core.app.get_webview_window(&format!("weblogin-{g}")) {
        w.destroy().map_err(|e| e.to_string())?
    }
    Ok(())
}
enum Phase {
    Open,
    Closed,
    Bound,
}
pub async fn open(core: Arc<Core>, g: &str) -> R<V> {
    let (game, url, title) = match g {
        "mihoyo" => ("mihoyo", ORIGINS[0], "米游社（崩铁）"),
        "kuro" => ("kuro", KURO, "库街区（鸣潮）"),
        _ => return Err("该游戏不支持网页登录".into()),
    };
    let label = format!("weblogin-{game}");
    if let Some(w) = core.app.get_webview_window(&label) {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(json!({"ok":true,"note":"窗口已存在"}));
    }
    let dir = core.store.dir.join("webview-login");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut builder = WebviewWindowBuilder::new(
        &core.app,
        label,
        WebviewUrl::External(url.parse().map_err(|_| "登录网址无效")?),
    )
    .title(format!("{title}登录 · 登录完成后窗口会自动关闭并绑定账号"))
    .inner_size(980., 720.)
    .data_directory(dir)
    .initialization_script(SAME_TAB_HOOK)
    .on_navigation(move |url| {
        if url.as_str() == "about:blank" {
            return true;
        }
        let host = url.host_str().unwrap_or("");
        let roots: &[&str] = if game == "kuro" {
            &[
                "kurobbs.com",
                "kurogames.com",
                "kurogame.com",
                "geetest.com",
            ]
        } else {
            &[
                "mihoyo.com",
                "miyoushe.com",
                "mihayo.com",
                "hoyoverse.com",
                "geetest.com",
            ]
        };
        url.scheme() == "https"
            && roots
                .iter()
                .any(|root| host == *root || host.ends_with(&format!(".{root}")))
    });
    if game == "kuro" {
        builder = builder.initialization_script(KURO_INIT_HOOK);
    }
    let w = builder.build().map_err(|e| e.to_string())?;
    let phase = Arc::new(Mutex::new(Phase::Open));
    let state = phase.clone();
    let a = core.clone();
    w.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let closed = {
                let mut st = state.lock().unwrap();
                let closed = matches!(*st, Phase::Open);
                *st = Phase::Closed;
                closed
            };
            if closed {
                a.emit("event:webLogin", json!({"game":game,"status":"closed"}));
                a.emit(
                    "event:webLogin",
                    json!({
                        "game":game,"status":"fail",
                        "error":"登录窗口已关闭，未能绑定账号。请重新登录或使用粘贴方式。"
                    }),
                );
            }
        }
    });
    tokio::spawn(async move {
        let mut logged_diag = false;
        let mut last_err = String::new();
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if !matches!(*phase.lock().unwrap(), Phase::Open) {
                break;
            }
            let result = if game == "mihoyo" {
                let Some(cookie) = read_cookie(w.clone()).await else {
                    continue;
                };
                mihoyo::login_by_cookie(&core.http, &cookie)
                    .await
                    .and_then(|c| {
                        if c["_cookieValid"] == true {
                            Ok(c)
                        } else {
                            Err("Cookie 校验未通过".into())
                        }
                    })
            } else {
                let Some(v) = read_kuro(&w).await else {
                    continue;
                };
                if s(&v["token"]).is_empty() {
                    if !logged_diag && v["diag"].is_object() {
                        logged_diag = true;
                        core.log(&format!(
                            "🌐 鸣潮网页登录等待中（当前域={}，已检 localStorage 键={}，Cookie 键={}）",
                            s(&v["diag"]["origin"]),
                            v["diag"]["lsKeys"],
                            v["diag"]["cookieKeys"]
                        ));
                    }
                    continue;
                }
                kuro::login_by_web_token(&core.http, s(&v["token"]), s(&v["distinct_id"])).await
            };
            let cred = match result {
                Ok(c) => c,
                Err(e) => {
                    let safe_err = crate::redact::redact(&e);
                    if safe_err != last_err {
                        core.log(&format!(
                            "⚠️ {title}网页登录校验未通过（继续等待）：{safe_err}"
                        ));
                        last_err = safe_err;
                    }
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    continue;
                }
            };
            let saved = {
                let mut p = phase.lock().unwrap();
                if !matches!(*p, Phase::Open) {
                    break;
                }
                let result = ipc::save_account(&core, game, cred, "网页登录账号", true);
                if result.is_ok() {
                    *p = Phase::Bound
                }
                result
            };
            match saved {
                Ok(account) => {
                    if w.destroy().is_err() {
                        let _ = w.close();
                    }
                    core.emit(
                        "event:webLogin",
                        json!({"game":game,"status":"success","account":account}),
                    );
                    ipc::changed(&core, "added", false);
                }
                Err(e) => {
                    core.log(&format!("网页登录保存失败：{e}"));
                    let _ = w.destroy();
                }
            }
            break;
        }
    });
    Ok(json!({"ok":true}))
}
#[test]
fn http_only_gate() {
    for key in ["account_id_v2", "ltuid_v2", "account_id", "ltuid"] {
        let mut jar = BTreeMap::from([(key.into(), "42".into())]);
        assert!(cookie_string(jar.clone()).is_none());
        jar.insert("cookie_token_v2".into(), "sample".into());
        assert!(cookie_string(jar).is_some())
    }
}
#[test]
fn kuro_cookie_extract() {
    let mut jar = BTreeMap::from([("other".into(), "123".into())]);
    assert!(extract_kuro_cookie(&jar).is_none());
    jar.insert("user_token".into(), "short".into());
    assert!(extract_kuro_cookie(&jar).is_none());
    jar.insert("user_token".into(), "valid_kuro_token_123456".into());
    jar.insert("distinct_id".into(), "dev-abc".into());
    assert_eq!(
        extract_kuro_cookie(&jar),
        Some(("valid_kuro_token_123456".into(), "dev-abc".into()))
    );
}
