use crate::{
    games::{self, kuro, mihoyo, tajiduo},
    logger, notify, qqbot,
    redact::redact,
    runner, s, scheduler,
    storage::{self, hhmm},
    system, val, weblogin, Core, R, V,
};
use chrono::Local;
use serde_json::json;
use std::sync::Arc;
use tauri::Manager;
pub fn changed(core: &Core, reason: &str, catch: bool) {
    scheduler::reschedule(core, catch);
    core.emit("event:accounts", json!({"reason":reason}))
}
fn same_account(g: &str, old_cred: &V, new_cred: &V) -> bool {
    let eq_nonempty = |k: &str| {
        let a = val(&old_cred[k]);
        let b = val(&new_cred[k]);
        !a.is_empty() && a != "0" && a == b
    };
    match g {
        "mihoyo" => eq_nonempty("userId") || eq_nonempty("gameUid") || eq_nonempty("cookie"),
        "tajiduo" => {
            eq_nonempty("phone")
                || eq_nonempty("account_uid")
                || eq_nonempty("uid")
                || eq_nonempty("token")
        }
        "kuro" => eq_nonempty("userId") || eq_nonempty("mobile") || eq_nonempty("token"),
        _ => false,
    }
}
pub fn save_account(core: &Core, g: &str, cred: V, fallback: &str, _web: bool) -> R<V> {
    let mut a = json!({"id":storage::id(),"game":g,"enabled":true,"credentials":cred});
    let nick = games::summary(&a)["nickname"].take();
    let final_nick = if s(&nick).is_empty() {
        fallback.to_owned()
    } else {
        s(&nick).to_owned()
    };
    a["nickname"] = json!(final_nick);

    core.store.edit(|list| {
        // 同游戏同账号重登（如过期重绑或刷新登录）：原地更新凭据并保留原自定义签到时间与启用状态，
        // 避免列表里堆叠重复条目或留下被服务端顶掉失效的旧凭据。
        if let Some(existing) = list
            .iter_mut()
            .find(|x| x["game"] == g && same_account(g, &x["credentials"], &a["credentials"]))
        {
            // 保留老凭据中未被新凭据覆盖的稳定辅助字段（如网页↔短信切换时保留手机号），
            // 避免下次换登录方式时无法识别为同一账号。
            let mut merged = a["credentials"].clone();
            for keep in ["mobile", "phone", "userId", "account_uid", "gameUid"] {
                if val(&merged[keep]).is_empty() && !val(&existing["credentials"][keep]).is_empty()
                {
                    merged[keep] = existing["credentials"][keep].clone();
                }
            }
            existing["credentials"] = merged;
            if (!final_nick.is_empty() && final_nick != "网页登录账号" && final_nick != "粘贴账号")
                || s(&existing["nickname"]).is_empty()
            {
                existing["nickname"] = json!(final_nick);
            }
            if let Some(obj) = existing.as_object_mut() {
                obj.remove("_decryptFailed");
            }
            return Ok(games::summary(existing));
        }
        let summary = games::summary(&a);
        list.push(a);
        Ok(summary)
    })
}
fn finish(core: &Core, g: &str, cred: V, fallback: &str) -> R<V> {
    let account = save_account(core, g, cred, fallback, false)?;
    changed(core, "added", false);
    Ok(json!({"ok":true,"account":account}))
}
fn validate_mobile(m: &str) -> R<()> {
    if m.len() != 11 || !m.starts_with('1') || !m.bytes().all(|b| b.is_ascii_digit()) {
        Err("手机号格式不正确（应为 11 位大陆手机号）".into())
    } else {
        Ok(())
    }
}
async fn sms(core: &Core, p: &V, send: bool) -> R<V> {
    let (g, m) = (s(&p["game"]), s(&p["mobile"]));
    validate_mobile(m)?;
    if !matches!(g, "kuro" | "tajiduo") {
        return Err("该游戏不支持短信验证码登录".into());
    }
    let now = Local::now().timestamp();
    let cached = {
        let mut sessions = core.sessions.lock().unwrap();
        sessions.retain(|_, v| v["ts"].as_i64().is_some_and(|t| now - t < 600));
        let same = |x: &&V| x["game"] == g && x["mobile"] == m;
        sessions
            .get(s(&p["session"]))
            .filter(same)
            .or_else(|| {
                sessions
                    .values()
                    .filter(same)
                    .max_by_key(|x| x["ts"].as_i64())
            })
            .map(|v| v["fp"].clone())
    };
    let fp = if g == "tajiduo" {
        match cached {
            Some(v) if !send => v,
            _ => core.store.fingerprint()?,
        }
    } else {
        V::Null
    };
    if send {
        let mut r = if g == "kuro" {
            kuro::send_sms(&core.http, m).await?
        } else {
            tajiduo::send_sms(&core.http, m, &fp).await?
        };
        r["session"] = V::Null;
        if r["ok"] == true {
            let id = storage::id();
            core.sessions
                .lock()
                .unwrap()
                .insert(id.clone(), json!({"fp":fp,"game":g,"mobile":m,"ts":now}));
            r["session"] = json!(id)
        }
        r["msg"] = json!(redact(s(&r["msg"])));
        return Ok(r);
    }
    let code = val(&p["code"]);
    let code = code.trim();
    if !(4..=8).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err("验证码格式不正确".into());
    }
    let cred = if g == "kuro" {
        kuro::sms(&core.http, m, code).await?
    } else {
        tajiduo::sms(&core.http, m, code, &fp).await?
    };
    finish(core, g, cred, "短信账号")
}
fn edit_account(core: &Core, channel: &str, p: &V) -> R<V> {
    let id = s(&p["id"]);
    if id.is_empty() {
        return Err("参数错误".into());
    }
    let remove = channel == "accounts:remove";
    let settings = core.store.settings()?;
    core.store.edit(|list| {
        if remove {
            list.retain(|a| a["id"] != id);
            return Ok(());
        }
        let a = list
            .iter_mut()
            .find(|a| a["id"] == id)
            .ok_or("账号不存在")?;
        if channel == "accounts:setEnabled" {
            a["enabled"] = json!(p["enabled"].as_bool().ok_or("参数错误")?)
        } else if p["time"].is_null() || p["time"] == "" {
            a.as_object_mut().unwrap().remove("time");
        } else {
            let t = hhmm(s(&p["time"])).ok_or("时间格式不正确（应为 HH:mm）")?;
            if t.as_str() > s(&settings["defaultTime"]) {
                return Err(format!(
                    "账号时间不能晚于全局统一时间（{}）",
                    s(&settings["defaultTime"])
                ));
            }
            a["time"] = json!(t)
        }
        Ok(())
    })?;
    changed(core, if remove { "removed" } else { "updated" }, !remove);
    Ok(json!({"ok":true}))
}
async fn save(core: &Core, p: &V) -> R<V> {
    let _guard = core.system_lock.lock().await;
    let old = core.store.settings()?;
    let c = core.store.save_settings(p)?;
    scheduler::reschedule(core, true);
    core.log(&format!(
        "设置已保存，全局签到时间 {}",
        s(&c["defaultTime"])
    ));
    if let Some(enabled) = p["autoStart"].as_bool() {
        system::autostart(&core.store, enabled, old["autoStart"] != enabled)?
    }
    let task = if c["useSystemTask"] == true
        || p["useSystemTask"].is_boolean()
        || old["useSystemTask"] == true
    {
        match system::sync(&core.store, &c, false).await {
            Ok(v) => json!({"ok":v["ok"],"detail":v["detail"]}),
            Err(e) => json!({"ok":false,"detail":redact(&e)}),
        }
    } else {
        json!({"ok":true,"detail":"系统任务未启用"})
    };
    if task["ok"] == false {
        core.log(&format!("系统任务同步失败：{}", s(&task["detail"])))
    }
    Ok(json!({"ok":true,"taskSync":task}))
}
async fn handle(core: Arc<Core>, channel: &str, p: V) -> R<V> {
    let st = &core.store;
    let game = s(&p["game"]);
    match channel {
        "settings:load" => st.masked(),
        "settings:save" => save(&core, &p["settings"]).await,
        "games:list" => Ok(json!({"ok":true,"games":games::list(),"loadErrors":[]})),
        "accounts:list" => Ok(
            json!({"ok":true,"accounts":st.accounts()?.iter().map(games::summary).collect::<Vec<_>>()}),
        ),
        "accounts:remove" | "accounts:setEnabled" | "accounts:setTime" => {
            edit_account(&core, channel, &p)
        }
        "login:sendSms" | "login:sms" => sms(&core, &p, channel == "login:sendSms").await,
        "login:webOpen" => weblogin::open(core.clone(), game).await,
        "login:webCancel" => {
            weblogin::cancel(&core, game)?;
            Ok(json!({"ok":true}))
        }
        "login:paste" => {
            let raw = s(&p["raw"]).trim();
            if raw.is_empty() {
                return Err("粘贴内容为空".into());
            }
            let cred = match game {
                "kuro" => kuro::paste_verify(&core.http, raw).await?,
                "mihoyo" => {
                    let c = mihoyo::login_by_cookie(&core.http, raw).await?;
                    if c["_cookieValid"] != true {
                        return Err(
                            "Cookie 无效或已过期，未保存账号（请重新获取，或改用「一键网页登录」）"
                                .into(),
                        );
                    }
                    c
                }
                "tajiduo" => tajiduo::paste_verify(&core.http, raw, &st.fingerprint()?).await?,
                _ => return Err("未知游戏".into()),
            };
            finish(&core, game, cred, "粘贴账号")
        }
        "run:account" => runner::account(&core, s(&p["id"])).await,
        "run:game" | "run:all" => {
            let only = if channel == "run:game" {
                let g = s(&p["gameId"]);
                if !games::IDS.contains(&g) {
                    return Err("未知游戏".into());
                }
                Some(g)
            } else {
                None
            };
            let out = runner::run(&core, only, false).await?;
            Ok(json!({"ok":true,"summary":out}))
        }
        "logs:recent" => {
            let n = p["n"]
                .as_i64()
                .filter(|x| *x != 0)
                .unwrap_or(100)
                .clamp(1, 500);
            Ok(json!({"ok":true,"logs":core.logger.recent(n as usize)}))
        }
        "results:today" => Ok(json!({"ok":true,"results":core.logger.results(&logger::today())?})),
        "results:history" => Ok(json!({"ok":true,"results":core.logger.results(s(&p["date"]))?})),
        "calendar:month" => {
            let mut active: std::collections::HashMap<String, Vec<String>> =
                std::collections::HashMap::new();
            if let Ok(accs) = st.accounts() {
                for a in accs {
                    if a["enabled"] != false {
                        let g = s(&a["game"]).to_owned();
                        let id = s(&a["id"]).to_owned();
                        if !g.is_empty() && !id.is_empty() {
                            active.entry(g).or_default().push(id);
                        }
                    }
                }
            }
            core.logger.month_results_for(
                val(&p["year"]).parse().map_err(|_| "参数错误")?,
                val(&p["month"]).parse().map_err(|_| "参数错误")?,
                &active,
            )
        }
        "notify:test" => notify::test(&core, &p).await,
        "qqbot:bind:start" => qqbot::start_bind(core.clone()),
        "qqbot:status" => core.qq.status(st),
        "qqbot:bind:cancel" => {
            core.qq.cancel();
            Ok(json!({"ok":true}))
        }
        "system:autostart:get" => system::get(st),
        "system:autostart:set" => {
            let _guard = core.system_lock.lock().await;
            let enabled = p["enabled"].as_bool().ok_or("参数错误")?;
            system::autostart(st, enabled, true)?;
            st.save_settings(&json!({"autoStart":enabled}))?;
            Ok(json!({"ok":true,"enabled":enabled}))
        }
        "system:task:status" => system::status(st).await,
        "system:task:sync" => {
            let _guard = core.system_lock.lock().await;
            system::sync(st, &st.settings()?, p["dryRun"] == true).await
        }
        "scheduler:info" => scheduler::info(&core),
        "app:info" => Ok(
            json!({"ok":true,"info":{"version":env!("CARGO_PKG_VERSION"),"runtime":"Rust + Tauri v2 (WebView2)","packaged":!cfg!(debug_assertions),"dataDir":st.dir,"encryption":st.encryption()?}}),
        ),
        "app:quit" => {
            core.quit();
            Ok(json!({"ok":true}))
        }
        _ => Err("未知通道".into()),
    }
}
#[tauri::command]
pub async fn dispatch(window: tauri::WebviewWindow, channel: String, payload: Option<V>) -> V {
    if !window.label().starts_with("main") {
        return json!({"ok":false,"error":"无权访问"});
    }
    let core = window.state::<Arc<Core>>().inner().clone();
    handle(core, &channel, payload.unwrap_or_else(|| json!({})))
        .await
        .unwrap_or_else(|e| json!({"ok":false,"error":redact(&e)}))
}
#[test]
fn same_account_dedup() {
    assert!(same_account(
        "mihoyo",
        &json!({"userId": "1001", "cookie": "old"}),
        &json!({"userId": "1001", "cookie": "new"})
    ));
    assert!(!same_account(
        "mihoyo",
        &json!({"userId": "1001"}),
        &json!({"userId": "1002"})
    ));
    assert!(same_account(
        "tajiduo",
        &json!({"phone": "13800138000", "uid": "0", "token": "old"}),
        &json!({"phone": "13800138000", "uid": "0", "token": "new"})
    ));
    assert!(!same_account(
        "tajiduo",
        &json!({"phone": "13800138000", "uid": "0"}),
        &json!({"phone": "13900139000", "uid": "0"})
    ));
    assert!(same_account(
        "kuro",
        &json!({"userId": "999", "token": "old"}),
        &json!({"userId": "999", "token": "new"})
    ));
}
