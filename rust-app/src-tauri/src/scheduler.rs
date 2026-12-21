use crate::{arr, games, runner, s, storage::effective_time_for, Core, R, V};
use chrono::{DateTime, Local, NaiveTime, TimeZone};
use rand::Rng;
use serde_json::json;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
const JITTER_MIN_SECS: u64 = 15;
const JITTER_MAX_SECS: u64 = 120;
fn trigger_jitter_secs() -> u64 {
    rand::thread_rng().gen_range(JITTER_MIN_SECS..=JITTER_MAX_SECS)
}
fn active(a: &V, c: &V) -> bool {
    let g = s(&a["game"]);
    games::IDS.contains(&g) && a["enabled"] != false && c["games"][g]["enabled"] != false
}
pub fn is_due(a: &V, c: &V, r: &V, now: &str) -> bool {
    let t = effective_time_for(a, c);
    active(a, c)
        && !t.is_empty()
        && t.as_str() <= now
        && !arr(&r[s(&a["game"])])
            .iter()
            .any(|x| x["accountId"] == a["id"])
}
fn next_run(list: &[V], c: &V, now: DateTime<Local>) -> V {
    let mut buckets: BTreeMap<_, BTreeMap<&str, Vec<&V>>> = BTreeMap::new();
    for a in list.iter().filter(|a| active(a, c)) {
        let Ok(t) = NaiveTime::parse_from_str(&effective_time_for(a, c), "%H:%M") else {
            continue;
        };
        let mut d = now.date_naive();
        if t <= now.time() {
            d = d.succ_opt().unwrap()
        }
        if let Some(at) = Local.from_local_datetime(&d.and_time(t)).earliest() {
            buckets
                .entry(at)
                .or_default()
                .entry(s(&a["game"]))
                .or_default()
                .push(&a["id"])
        }
    }
    let Some((at, by_game)) = buckets.first_key_value() else {
        return V::Null;
    };
    let groups: Vec<_> = by_game
        .iter()
        .map(|(g, ids)| json!({"gameId":g,"accountIds":ids}))
        .collect();
    json!({"ts":at.timestamp_millis(),"time":at.format("%R").to_string(),"groups":groups,"text":at.format("%Y/%m/%d %T").to_string()})
}
pub fn info(core: &Core) -> R<V> {
    let c = core.store.settings()?;
    let system = c["useSystemTask"] == true;
    let next = next_run(&core.store.accounts()?, &c, Local::now());
    let explain = if system {
        "后台运行时按账号时间签到，系统任务在全局时间拉起补签。"
    } else {
        "应用运行时按账号时间签到，退出后需下次启动补签。"
    };
    Ok(json!({
        "ok":true,"nextRun":next,"mode":if system{"framework+system"}else{"framework"},
        "systemTaskOn":system,"explain":explain
    }))
}
pub fn reschedule(core: &Core, catch: bool) {
    if catch {
        core.catch.store(true, std::sync::atomic::Ordering::Release)
    }
    core.changed.notify_one();
}
async fn catch_up(core: &Core) {
    if let Err(e) = runner::run(core, None, true).await {
        core.log(&format!("补签异常：{e}"))
    }
}
pub async fn start(core: Arc<Core>) {
    let mut check = true;
    let mut scheduled_fire = false;
    loop {
        let next = info(&core).unwrap_or_default()["nextRun"].take();
        let delay = next["ts"]
            .as_i64()
            .map(|t| (t - Local::now().timestamp_millis()).max(1) as u64)
            .unwrap_or(60000);
        let text = next["text"].as_str().unwrap_or("暂无计划");
        let _ = core.next.set_text(format!("下次签到：{text}"));
        // 先确定下次唤醒时间，再串行检查补签。每分钟校准，覆盖系统休眠和时钟跳变。
        let timer = tokio::time::sleep(Duration::from_millis(delay.min(60000)));
        check |= core.catch.swap(false, std::sync::atomic::Ordering::AcqRel);
        if check {
            if scheduled_fire {
                scheduled_fire = false;
                let jitter = trigger_jitter_secs();
                core.log(&format!(
                    "🎲 防风控随机错峰：将在 {jitter} 秒后执行本次定时签到"
                ));
                let interrupted = tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(jitter)) => false,
                    _ = core.changed.notified() => true,
                };
                if interrupted {
                    check = false;
                    continue;
                }
            }
            catch_up(&core).await
        }
        tokio::select! {
            _ = core.changed.notified() => {
                check = false;
                scheduled_fire = false;
            }
            _ = timer => {
                let due = next["ts"].as_i64().is_some_and(|t| t <= Local::now().timestamp_millis());
                check = due;
                scheduled_fire = due;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fallback_and_no_retry() {
        let mut c = json!({"defaultTime":"06:00","games":{"kuro":{"time":"05:00"}}});
        let mut a = json!({"game":"kuro","id":"x","time":"4:20"});
        assert_eq!(effective_time_for(&a, &c), "04:20");
        a["time"] = V::Null;
        assert_eq!(effective_time_for(&a, &c), "05:00");
        c["games"]["kuro"]["time"] = json!("");
        assert_eq!(effective_time_for(&a, &c), "06:00");
        assert!(!is_due(&a, &c, &V::Null, "05:59"));
        assert!(is_due(&a, &c, &V::Null, "06:00"));
        for ok in [true, false] {
            assert!(!is_due(
                &a,
                &c,
                &json!({"kuro":[{"accountId":"x","ok":ok}]}),
                "06:01"
            ))
        }
    }
    #[test]
    fn buckets() {
        let now = Local.with_ymd_and_hms(2026, 1, 2, 6, 0, 0).unwrap();
        let n = next_run(
            &[
                json!({"game":"kuro","id":"a"}),
                json!({"game":"kuro","id":"b"}),
                json!({"game":"mihoyo","id":"c","enabled":false}),
            ],
            &json!({"defaultTime":"06:00"}),
            now,
        );
        assert_eq!(n["groups"][0]["accountIds"], json!(["a", "b"]));
        assert_eq!(
            n["ts"],
            (now + chrono::Duration::days(1)).timestamp_millis()
        )
    }
    #[test]
    fn jitter_bounds() {
        for _ in 0..32 {
            let s = trigger_jitter_secs();
            assert!((JITTER_MIN_SECS..=JITTER_MAX_SECS).contains(&s));
        }
    }
}
