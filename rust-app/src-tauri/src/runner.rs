use crate::{
    arr, games, iso, logger::today, notify, redact::redact, s, storage::Store, Core, R, V,
};
use rand::Rng;
use serde_json::json;
use std::time::Duration;
fn account_gap_secs() -> u64 {
    rand::thread_rng().gen_range(4..=12)
}
fn clean(r: &mut V) {
    for k in ["title", "reward", "accountName", "roleName"] {
        if let Some(x) = r[k].as_str() {
            r[k] = json!(redact(x))
        }
    }
    if let Some(l) = r["lines"].as_array_mut() {
        for x in l {
            *x = json!(redact(s(x)))
        }
    }
}
fn persist(store: &Store, id: &str, patch: &V, last: &V) -> R<()> {
    store.edit(|list| {
        if let Some(a) = list.iter_mut().find(|x| x["id"] == id) {
            if a["_decryptFailed"] != true {
                games::extend(&mut a["credentials"], patch)
            }
            a["lastResult"] = last.clone()
        }
        Ok(())
    })
}
fn progress(core: &Core, g: &str, id: &str, r: &V) {
    core.emit(
        "event:progress",
        json!({"type":"account-done","gameId":g,"accountId":id,"result":r,"summary":r["title"]}),
    )
}
async fn run_one(core: &Core, initial: &V, group: bool, automatic: bool) -> R<V> {
    let id = s(&initial["id"]);
    let g = s(&initial["game"]);
    let latest = core.store.accounts()?.into_iter().find(|a| a["id"] == id);
    let skip = if latest.is_none() {
        Some("账号已删除，跳过")
    } else if group && latest.as_ref().is_some_and(|a| a["enabled"] == false) {
        Some("账号已停用，跳过")
    } else {
        None
    };
    if let Some(title) = skip {
        let r = json!({"ok":false,"skipped":true,"title":title});
        progress(core, g, id, &r);
        return Ok(r);
    }
    let a = latest.unwrap();
    if automatic
        && !crate::scheduler::is_due(
            &a,
            &core.store.settings()?,
            &core.logger.results(&today())?,
            &chrono::Local::now().format("%R").to_string(),
        )
    {
        return Ok(json!({"ok":false,"skipped":true,"title":"今日已有记录或未到时间"}));
    }
    let start = iso();
    let (mut r, update) = games::signin(&core.http, &a).await;
    clean(&mut r);
    let day = today();
    let last = json!({"date":day,"title":r["title"],"ok":r["ok"],"reward":r["reward"],"at":start});
    let record = json!({"accountId":id,"nickname":r["accountName"],"title":r["title"],"ok":r["ok"],"reward":r["reward"],"at":start});
    let saved = persist(&core.store, id, &update, &last);
    core.logger.record(&day, g, record)?;
    saved?;
    let name = games::profile(g).0;
    for line in arr(&r["lines"]) {
        core.log(&format!("[{name}] {}", s(line)))
    }
    core.log(&format!("[{name}] {}", s(&r["title"])));
    progress(core, g, id, &r);
    Ok(r)
}
async fn game(core: &Core, g: &str, accounts: &[V], auto: bool) -> R<V> {
    let name = games::profile(g).0;
    let mut results = vec![];
    let mut lines = vec![];
    let (mut ok, mut fail) = (0, 0);
    core.log(&format!("▶ {name} 开始签到，共 {} 个账号", accounts.len()));
    for (idx, a) in accounts.iter().enumerate() {
        // 自动定时/补签同游戏多账号时，账号之间随机停顿 4~12 秒，避免同社区瞬间连发触发风控。
        if auto && idx > 0 {
            let gap = account_gap_secs();
            core.log(&format!(
                "⏳ 同社区防风控错峰：等待 {gap} 秒后签到下一个账号"
            ));
            tokio::time::sleep(Duration::from_secs(gap)).await;
        }
        let r = run_one(core, a, true, auto).await?;
        if r["skipped"] != true {
            if r["ok"] == true {
                ok += 1
            } else {
                fail += 1
            }
            lines.push(format!(
                "• {}：{} {}",
                s(&r["accountName"]),
                s(&r["title"]),
                s(&r["reward"])
            ));
        }
        results.push(r);
    }
    core.log(&format!("{name} 签到结束（成功 {ok} / 失败 {fail}）"));
    if fail > 0 {
        notify::alert(
            core,
            &format!("⚠️ {name}签到部分失败"),
            &format!(
                "时间：{}\n{}",
                chrono::Local::now().format("%F %T"),
                lines.join("\n")
            ),
        )
        .await
    }
    core.emit(
        "event:progress",
        json!({"type":"game-done","gameId":g,"ok":ok,"fail":fail}),
    );
    Ok(json!({"gameId":g,"ok":ok,"fail":fail,"results":results}))
}
pub async fn account(core: &Core, id: &str) -> R<V> {
    let a = core
        .store
        .accounts()?
        .into_iter()
        .find(|v| v["id"] == id)
        .ok_or("账号不存在")?;
    let _guard = core.queue.lock().await;
    let r = run_one(core, &a, false, false).await?;
    Ok(json!({"ok":true,"summary":r["title"],"result":r}))
}
pub async fn run(core: &Core, only: Option<&str>, auto: bool) -> R<V> {
    let _guard = core.queue.lock().await;
    let c = core.store.settings()?;
    let list = core.store.accounts()?;
    let history = if auto {
        core.logger.results(&today())?
    } else {
        V::Null
    };
    let now = chrono::Local::now().format("%R").to_string();
    let mut out = vec![];
    for g in games::IDS {
        if only.map_or(c["games"][g]["enabled"] == false, |x| x != g) {
            continue;
        }
        let accounts: Vec<_> = list
            .iter()
            .filter(|a| {
                a["game"] == g
                    && a["enabled"] != false
                    && (!auto || crate::scheduler::is_due(a, &c, &history, &now))
            })
            .cloned()
            .collect();
        if auto && accounts.is_empty() {
            continue;
        }
        let summary = game(core, g, &accounts, auto).await?;
        if only.is_some() {
            return Ok(summary);
        }
        out.push(summary)
    }
    Ok(V::Array(out))
}
#[test]
fn merge_and_no_resurrection() {
    let dir = tempfile::tempdir().unwrap();
    let st = Store::new(dir.path().into(), true).unwrap();
    st.edit(|l| {
        l.push(json!({"id":"a","credentials":{"uid":"1","token":"old"}}));
        Ok(())
    })
    .unwrap();
    let patch = json!({"token":"new"});
    persist(&st, "a", &patch, &V::Null).unwrap();
    assert_eq!(
        st.accounts().unwrap()[0]["credentials"],
        json!({"uid":"1","token":"new"})
    );
    st.edit(|l| {
        l.clear();
        Ok(())
    })
    .unwrap();
    persist(&st, "a", &patch, &V::Null).unwrap();
    assert!(st.accounts().unwrap().is_empty());
    for _ in 0..16 {
        let g = account_gap_secs();
        assert!((4..=12).contains(&g));
    }
}
