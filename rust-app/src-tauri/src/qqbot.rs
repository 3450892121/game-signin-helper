use crate::{arr, games, logger, network_error, redact::redact, s, storage, val, Core, R, V};
use chrono::{Datelike, Local, Timelike};
use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use reqwest::{Client, RequestBuilder};
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    task::AbortHandle,
    time::{interval_at, timeout, Instant},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};
const API: &str = "https://api.bot.qq.com";
fn explain_code(code: i64, msg: &str) -> String {
    match code {
        0 => "",
        100001 => "请求过于频繁，请稍后重试",
        100007 => "AppID 无效，或机器人状态异常（被封禁/已删除），请到 QQ 开放平台检查",
        100016 => "AppID 或 AppSecret 不正确，请到 QQ 开放平台核对后重新填写",
        10004 => "AppID 对应的机器人不存在，请核对 AppID",
        11243 => "访问凭证未通过，请核对 AppSecret",
        11253 => "该机器人暂无此接口权限，请到 QQ 开放平台查看权限设置",
        22006 => "消息类型与内容不匹配（内部错误，请反馈）",
        40034006 => "消息内容被平台审核拦截，请修改内容后重试",
        40034100 => "主动消息发送超过频控限制（当天额度用尽或发送过快）",
        40034105 => "机器人暂无主动消息权限：请到 QQ 开放平台检查机器人权限设置",
        40034122 => "召回消息已达区间上限",
        40034127 => "无 markdown 模板权限（本应用使用纯文本，不应触发）",
        40054004 => "机器人还不是你的好友：请在 QQ 里把机器人添加为好友（或加入消息列表）后再试",
        40054005 => "消息被平台判为重复，请稍后重试",
        40054006 => "好友关系校验失败，请稍后重试",
        40054007 => "消息太长，超出平台限制",
        40054013 => "你已在 QQ 机器人资料卡关闭了「主动消息」推送，请在资料卡中重新开启",
        40054016 => "机器人已下线，请到 QQ 开放平台检查机器人状态",
        40054018 => "消息过长或异常",
        _ => return redact(&format!("发送失败（错误码 {code}）：{msg}")),
    }
    .into()
}
fn generate_code() -> String {
    let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::thread_rng();
    (0..6)
        .map(|_| alphabet[rng.gen_range(0..alphabet.len())] as char)
        .collect()
}
fn matches_code(x: &str, code: &str) -> bool {
    !code.is_empty()
        && x.split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase()
            .contains(&code.to_ascii_uppercase())
}
fn report_send_time(t: &str) -> Option<(u32, u32)> {
    let t = storage::hhmm(t)?;
    let n = (t[..2].parse::<u32>().ok()? * 60 + t[3..].parse::<u32>().ok()? + 30).min(1439);
    Some((n / 60, n % 60))
}
fn compose_daily_text(results: &V, c: &V, accounts: &[V], date: &str, until: &str) -> String {
    let mut lines = vec![format!("【签到日报】{date}（截至 {until}）")];
    let (mut ok, mut fail, mut none) = (0, 0, 0);
    for g in games::IDS {
        if c["games"][g]["enabled"] == false {
            continue;
        }
        let list = arr(&results[g]);
        let mut rows: Vec<_> = accounts
            .iter()
            .filter(|a| a["game"] == g && a["enabled"] != false)
            .map(|a| (s(&a["id"]), s(&a["nickname"])))
            .collect();
        for row in list {
            let id = s(&row["accountId"]);
            if !rows.iter().any(|x| x.0 == id) {
                rows.push((id, ""))
            }
        }
        if rows.is_empty() {
            continue;
        }
        let (name, community, _, _) = games::profile(g);
        lines.push(format!("── {name}（{community}）──"));
        for (id, nick) in rows {
            let recs: Vec<_> = list.iter().filter(|r| s(&r["accountId"]) == id).collect();
            let last = recs.last().copied().unwrap_or(&V::Null);
            let mut nick = if nick.is_empty() {
                val(&last["nickname"])
            } else {
                nick.into()
            };
            if nick.is_empty() {
                nick = format!(
                    "账号{}",
                    id.chars()
                        .skip(id.chars().count().saturating_sub(4))
                        .collect::<String>()
                )
            }
            if recs.iter().any(|x| x["ok"] == true) {
                ok += 1;
                let gift = recs
                    .iter()
                    .find(|x| x["ok"] == true && !s(&x["reward"]).is_empty())
                    .map(|x| format!("（奖励：{}）", s(&x["reward"])))
                    .unwrap_or_default();
                lines.push(format!("✅ {nick}：签到成功{gift}"))
            } else if !recs.is_empty() {
                fail += 1;
                let t = s(&last["title"]).trim_start_matches(['✅', '❌']).trim();
                lines.push(format!(
                    "❌ {nick}：{}",
                    if t.is_empty() { "签到失败" } else { t }
                ))
            } else {
                none += 1;
                lines.push(format!("⬜ {nick}：今日无签到记录"))
            }
        }
    }
    if ok + fail + none == 0 {
        lines.push("今日没有签到记录（应用未运行，或今天没有启用的签到任务）。".into())
    } else {
        lines.push(format!("合计：成功 {ok} · 失败 {fail} · 未跑 {none}"))
    }
    let text = redact(&lines.join("\n"));
    if text.encode_utf16().count() <= 2800 {
        return text;
    }
    let mut n = 0;
    let mut out: String = text
        .chars()
        .take_while(|c| {
            n += c.len_utf16();
            n <= 2784
        })
        .collect();
    out.push_str("\n…（内容过长已截断）");
    out
}
struct Cache {
    id: String,
    secret: String,
    token: String,
    expires: i64,
}
struct Bind {
    state: V,
    task: Option<AbortHandle>,
}
pub struct Bot {
    cache: tokio::sync::Mutex<Option<Cache>>,
    bind: Mutex<Bind>,
    seq: AtomicU32,
}
async fn api(r: RequestBuilder) -> R<V> {
    let res = r
        .timeout(Duration::from_secs(15))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send()
        .await
        .map_err(network_error)?;
    let status = res.status();
    let j = res
        .json::<V>()
        .await
        .map_err(|_| format!("QQ 返回无效响应 HTTP {status}"))?;
    let code = j
        .get("err_code")
        .or(j.get("code"))
        .map(|v| val(v).parse().unwrap_or(-1))
        .unwrap_or(0);
    if code != 0 {
        return Err(explain_code(code, s(&j["message"])));
    }
    if !status.is_success() || !j.is_object() {
        return Err(format!("QQ 请求失败 HTTP {status}"));
    }
    Ok(j)
}
impl Bot {
    pub fn new() -> Self {
        Self {
            cache: tokio::sync::Mutex::new(None),
            seq: AtomicU32::new(rand::thread_rng().gen_range(0..1000)),
            bind: Mutex::new(Bind {
                state: json!({"status":"idle","error":"","code":""}),
                task: None,
            }),
        }
    }
    async fn fetch_token(&self, h: &Client, c: &V) -> R<String> {
        let (id, secret) = (s(&c["appId"]), s(&c["appSecret"]));
        if id.is_empty() || secret.is_empty() {
            return Err("请先填写并保存 AppID 与 AppSecret".into());
        }
        let now = Local::now().timestamp();
        let mut cache = self.cache.lock().await;
        if let Some(a) = cache.as_ref() {
            if a.id == id && a.secret == secret && now < a.expires - 120 {
                return Ok(a.token.clone());
            }
        }
        let j = api(h
            .post(format!("{API}/app/getAppAccessToken"))
            .json(&json!({"appId":id,"clientSecret":secret})))
        .await?;
        let token = val(&j["access_token"]);
        if token.is_empty() {
            return Err("QQ 未返回访问凭据".into());
        }
        *cache = Some(Cache {
            id: id.into(),
            secret: secret.into(),
            token: token.clone(),
            expires: now
                + val(&j["expires_in"])
                    .parse::<i64>()
                    .unwrap_or(7200)
                    .clamp(0, 86400),
        });
        Ok(token)
    }
    pub async fn send_text(&self, h: &Client, c: &V, text: &str, msg_id: &str) -> R<()> {
        let openid = s(&c["openid"]);
        if openid.is_empty() {
            return Err("尚未绑定 QQ 机器人".into());
        }
        let token = self.fetch_token(h, c).await?;
        let mut body = json!({"msg_type":0,"content":text,"msg_seq":self.seq.fetch_add(1,Ordering::Relaxed)%60000+1});
        if !msg_id.is_empty() {
            body["msg_id"] = json!(msg_id)
        }
        api(h
            .post(format!(
                "{API}/v2/users/{}/messages",
                urlencoding::encode(openid)
            ))
            .header("Authorization", format!("QQBot {token}"))
            .json(&body))
        .await?;
        Ok(())
    }
    pub fn cancel(&self) {
        let mut b = self.bind.lock().unwrap();
        if let Some(t) = b.task.take() {
            t.abort();
            b.state = json!({"status":"idle","error":"","code":""})
        }
    }
    pub fn status(&self, store: &storage::Store) -> R<V> {
        let c = store.settings()?;
        let mut b = self.bind.lock().unwrap().state.clone();
        b["openid"] = c["notify"]["qqbot"]["openid"].clone();
        let st = storage::read(&store.dir.join("qqbot-state.json"), json!({}))?;
        let time = report_send_time(s(&c["defaultTime"])).map(|(h, m)| json!({"hh":h,"mm":m}));
        Ok(
            json!({"ok":true,"bind":b,"report":{"lastDate":s(&st["lastDate"]),"lastError":s(&st["lastError"]),"sendTime":time}}),
        )
    }
    async fn gateway(&self, h: &Client, c: &V, code: &str) -> R<(String, String)> {
        let token = self.fetch_token(h, c).await?;
        let auth = format!("QQBot {token}");
        let gw = api(h
            .get(format!("{API}/gateway/bot"))
            .header("Authorization", &auth))
        .await?;
        let url = gw["url"].as_str().unwrap_or(s(&gw["data"]["url"]));
        if !url.starts_with("wss://") {
            return Err("QQ 接入点无效".into());
        }
        let (mut ws, _) = connect_async(url).await.map_err(|_| "无法连接 QQ 接入点")?;
        {
            let mut b = self.bind.lock().unwrap();
            if b.state["code"] != code {
                return Err("绑定已取消".into());
            }
            b.state["status"] = json!("waiting");
        }
        let mut hb = None;
        let mut seq = V::Null;
        loop {
            let frame = tokio::select! {
                _ = async {
                    if let Some(i) = &mut hb {
                        tokio::time::Interval::tick(i).await;
                    }
                }, if hb.is_some() => {
                    let beat = json!({"op":1,"d":seq});
                    ws.send(Message::Text(beat.to_string())).await.map_err(|_|"QQ 心跳失败")?;
                    continue;
                }
                frame = ws.next() => frame,
            };
            let msg = frame.ok_or("QQ 连接断开")?.map_err(|_| "QQ 接收消息失败")?;
            if let Message::Close(reason) = msg {
                let code = reason.map(|f| u16::from(f.code)).unwrap_or_default();
                return Err(if matches!(code, 4013 | 4014) {
                    "机器人没有单聊消息事件权限".into()
                } else {
                    format!("连接断开，请重试（{code}）")
                });
            }
            let Ok(text) = msg.to_text() else { continue };
            let Ok(j) = serde_json::from_str::<V>(text) else {
                continue;
            };
            match j["op"].as_i64() {
                Some(10) => {
                    let interval = Duration::from_millis(
                        j["d"]["heartbeat_interval"]
                            .as_u64()
                            .unwrap_or(45000)
                            .clamp(1000, 180000),
                    );
                    let identify = json!({"op":2,"d":{
                        "token":auth,"intents":1<<25,"shard":[0,1],
                        "properties":{"$os":"Windows","$browser":"game-signin-helper","$device":"game-signin-helper"}
                    }});
                    ws.send(Message::Text(identify.to_string()))
                        .await
                        .map_err(|_| "QQ 鉴权发送失败")?;
                    hb = Some(interval_at(Instant::now() + interval, interval));
                }
                Some(0) => {
                    if j["s"].is_number() {
                        seq = j["s"].clone()
                    }
                    let d = &j["d"];
                    let id = s(&d["author"]["user_openid"]);
                    if j["t"] == "C2C_MESSAGE_CREATE"
                        && !id.is_empty()
                        && matches_code(s(&d["content"]), code)
                    {
                        return Ok((id.into(), val(&d["id"])));
                    }
                }
                Some(9) => return Err("QQ 鉴权被拒绝，请检查应用信息与单聊消息权限".into()),
                _ => (),
            }
        }
    }
}
pub fn start_bind(core: Arc<Core>) -> R<V> {
    let mut cfg = core.store.settings()?["notify"]["qqbot"].clone();
    if s(&cfg["appId"]).is_empty() || s(&cfg["appSecret"]).is_empty() {
        return Err("请先填写并保存 AppID 与 AppSecret".into());
    }
    let mut b = core.qq.bind.lock().unwrap();
    if let Some(t) = b.task.take() {
        t.abort()
    }
    let code = generate_code();
    b.state = json!({"status":"connecting","code":code,"error":""});
    let out = json!({"ok":true,"code":code});
    let a = core.clone();
    b.task = Some(
        tokio::spawn(async move {
            let res = timeout(Duration::from_secs(180), a.qq.gateway(&a.http, &cfg, &code)).await;
            let reply = {
                let mut b = a.qq.bind.lock().unwrap();
                if b.state["code"] != code {
                    return;
                }
                b.task = None;
                let (status, err, reply) = match res {
                    Err(_) => ("expired", "等待超时（3 分钟），请重新开始绑定".into(), None),
                    Ok(Err(e)) => ("error", e, None),
                    Ok(Ok((id, msg))) => match a.store.bind(&cfg, &id) {
                        Err(e) => ("error", e, None),
                        Ok(()) => {
                            cfg["openid"] = json!(id);
                            ("done", String::new(), Some(msg))
                        }
                    },
                };
                b.state = json!({"status":status,"error":redact(&err),"code":""});
                reply
            };
            if let Some(msg) = reply {
                a.log(&format!(
                    "QQ 绑定成功（{}）",
                    crate::redact::mask_id(s(&cfg["openid"]))
                ));
                if let Err(e) =
                    a.qq.send_text(
                        &a.http,
                        &cfg,
                        "✅ 绑定成功！以后每天的签到日报会发到这里。",
                        &msg,
                    )
                    .await
                {
                    a.log(&format!("发送绑定确认失败：{e}"))
                }
            }
        })
        .abort_handle(),
    );
    Ok(out)
}
fn due(st: &mut V, day: &str, now: i64, has_results: bool) -> bool {
    if st["lastDate"] == day
        || st["lastAttempt"]
            .as_i64()
            .is_some_and(|t| now.saturating_sub(t) < 1800000)
    {
        return false;
    }
    if !has_results {
        if st["noRecDate"] != day {
            st["noRecDate"] = json!(day);
            st["noRecAt"] = json!(now);
            return false;
        }
        if now.saturating_sub(st["noRecAt"].as_i64().unwrap_or(0)) < 900000 {
            return false;
        }
    } else if let Some(m) = st.as_object_mut() {
        m.remove("noRecDate");
        m.remove("noRecAt");
    }
    st["lastAttempt"] = json!(now);
    true
}
async fn report(a: &Core) -> R<()> {
    let c = a.store.settings()?;
    let q = &c["notify"]["qqbot"];
    if ["appId", "appSecret", "openid"]
        .iter()
        .any(|&k| s(&q[k]).is_empty())
    {
        return Ok(());
    }
    let now = Local::now();
    let Some((h, m)) = report_send_time(s(&c["defaultTime"])) else {
        return Ok(());
    };
    if (now.hour(), now.minute()) < (h, m) {
        return Ok(());
    }
    let day = logger::today();
    let path = a.store.dir.join("qqbot-state.json");
    let mut st = storage::read(&path, json!({}))?;
    if !st.is_object() {
        return Err("日报状态文件损坏".into());
    }
    let res = a.logger.results(&day)?;
    let old = st.clone();
    let send = due(
        &mut st,
        &day,
        now.timestamp_millis(),
        res.as_object()
            .is_some_and(|m| m.values().any(|l| !arr(l).is_empty())),
    );
    if st != old {
        storage::write(&path, &st)?
    }
    if !send {
        return Ok(());
    }
    let text = compose_daily_text(
        &res,
        &c,
        &a.store.accounts()?,
        &format!("{}月{}日", now.month(), now.day()),
        &format!("{h:02}:{m:02}"),
    );
    match a.qq.send_text(&a.http, q, &text, "").await {
        Ok(()) => {
            st["lastDate"] = json!(day);
            st["lastError"] = json!("");
            a.log("QQ 日报已发送")
        }
        Err(e) => {
            st["lastError"] = json!(redact(&e));
            a.log(&format!("QQ 日报发送失败：{e}"))
        }
    }
    storage::write(&path, &st)
}
pub async fn poll(a: Arc<Core>) {
    let mut timer = tokio::time::interval(Duration::from_secs(60));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        timer.tick().await;
        if let Err(e) = report(&a).await {
            a.log(&format!("QQ 日报检查异常：{e}"))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binding() {
        assert_eq!(generate_code().len(), 6);
        assert!(matches_code("码 ab cD e2", "ABCDE2"));
        assert!(!matches_code("其他", "ABCDE2"));
        assert!(!matches_code("", ""));
        assert!(explain_code(40054013, "").contains("主动消息"))
    }
    #[test]
    fn report_clock() {
        assert_eq!(report_send_time("5:41"), Some((6, 11)));
        assert_eq!(report_send_time("23:51"), Some((23, 59)));
        let mut st = json!({});
        assert!(!due(&mut st, "a", 10, false));
        assert!(!due(&mut st, "a", 900009, false));
        assert!(due(&mut st, "a", 900010, false));
        assert!(!due(&mut st, "a", 2700009, true));
        assert!(due(&mut st, "a", 2700010, true));
        st["lastDate"] = json!("a");
        assert!(!due(&mut st, "a", 8700010, true));
    }
    #[test]
    fn report_content() {
        let text = compose_daily_text(
            &json!({"kuro":[{"accountId":"x","ok":false},{"accountId":"x","ok":true,"reward":"星"},{"accountId":"z","ok":false}]}),
            &json!({}),
            &[
                json!({"game":"kuro","id":"x"}),
                json!({"game":"kuro","id":"y"}),
            ],
            "今天",
            "06:30",
        );
        assert!(text.contains("奖励：星"));
        assert!(text.contains("成功 1 · 失败 1 · 未跑 1"))
    }
}
