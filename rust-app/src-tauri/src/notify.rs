use crate::{
    s,
    storage::{MASK, SECRETS},
    val, Core, R, V,
};
use lettre::{
    transport::smtp::authentication::Credentials, AsyncSmtpTransport, AsyncTransport, Message,
    Tokio1Executor,
};
use serde_json::json;
use std::time::Duration;
async fn smtp(c: &V, title: &str, content: &str) -> R<()> {
    let host = s(&c["smtpHost"]).trim();
    let port = val(&c["smtpPort"]).parse().unwrap_or(587);
    let user = s(&c["user"]).trim();
    let to = s(&c["to"])
        .split([';', ',', '，'])
        .next()
        .unwrap_or("")
        .trim();
    if host.is_empty() || s(&c["pass"]).is_empty() {
        return Err("请填写 SMTP 主机和授权码".into());
    }
    let message = Message::builder()
        .from(user.parse().map_err(|_| "发件邮箱格式错误")?)
        .to(to.parse().map_err(|_| "收件邮箱格式错误")?)
        .subject(title)
        .body(content.to_string())
        .map_err(|_| "邮件生成失败")?;
    type Mail = AsyncSmtpTransport<Tokio1Executor>;
    let mail = if port == 465 {
        Mail::relay(host)
    } else {
        Mail::starttls_relay(host)
    }
    .map_err(|_| "无法配置 SMTP 加密连接")?
    .port(port)
    .credentials(Credentials::new(user.into(), s(&c["pass"]).into()))
    .timeout(Some(Duration::from_secs(20)))
    .build();
    let response = mail
        .send(message)
        .await
        .map_err(|_| "SMTP 发送失败，请检查地址、端口和授权码")?;
    if response.is_positive() {
        Ok(())
    } else {
        Err("SMTP 未接受邮件".into())
    }
}
async fn send(core: &Core, k: &str, c: &V, title: &str, content: &str) -> R<()> {
    match k {
        "email" => smtp(c, title, content).await,
        "qqbot" => core.qq.send_text(&core.http, c, content, "").await,
        _ => Err("未知渠道".into()),
    }
}
pub async fn test(core: &Core, p: &V) -> R<V> {
    let k = s(&p["channel"]);
    let field = SECRETS.iter().find(|x| x.0 == k).ok_or("未知渠道")?.1;
    let mut cfg = core.store.settings()?["notify"][k].clone();
    let inc = &p["cfg"];
    if !s(&inc[field]).is_empty() && inc[field] != MASK {
        cfg[field] = json!(s(&inc[field]).trim())
    }
    if s(&cfg[field]).is_empty() {
        return Err("未配置通知密钥或授权码".into());
    }
    if k == "email" {
        for key in ["smtpHost", "smtpPort", "user", "to"] {
            if let Some(x) = inc.get(key) {
                cfg[key] = json!(val(x).trim())
            }
        }
    }
    if k == "qqbot" && !s(&inc["appId"]).trim().is_empty() {
        cfg["appId"] = json!(s(&inc["appId"]).trim())
    }
    Ok(
        match send(
            core,
            k,
            &cfg,
            "游戏社区签到助手 测试通知",
            "这是一条测试消息，收到即表示配置正确。",
        )
        .await
        {
            Ok(()) => json!({"ok":true,"detail":"发送成功","error":""}),
            Err(e) => {
                let e = crate::redact::redact(&e);
                json!({"ok":false,"detail":e,"error":e})
            }
        },
    )
}
pub async fn alert(core: &Core, title: &str, content: &str) {
    let Ok(c) = core.store.settings() else { return };
    if s(&c["notify"]["email"]["pass"]).is_empty() {
        return;
    }
    match send(core, "email", &c["notify"]["email"], title, content).await {
        Ok(()) => core.log("📣 email 失败告警已发送"),
        Err(e) => core.log(&format!("📣 email 告警失败：{e}")),
    }
}
#[test]
fn supported_channels_only() {
    assert_eq!(SECRETS, [("email", "pass"), ("qqbot", "appSecret")]);
}
