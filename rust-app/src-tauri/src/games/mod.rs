pub mod kuro;
pub mod mihoyo;
pub mod tajiduo;
use crate::{arr, iso, redact::mask_mobile, s, val, R, V};
use md5::{Digest, Md5};
use reqwest::{Client, RequestBuilder};
use serde_json::json;
pub const IDS: [&str; 3] = ["kuro", "mihoyo", "tajiduo"];
pub fn profile(g: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match g {
        "kuro" => ("鸣潮", "库街区", "🌊", "05:50"),
        "mihoyo" => ("崩铁", "米游社", "🚂", "05:55"),
        "tajiduo" => ("异环", "塔吉多", "🌀", "06:00"),
        _ => ("未知游戏", "", "", ""),
    }
}
fn method(kind: &str, label: &str, hint: &str, steps: &[&str]) -> V {
    json!({"id":kind,"kind":kind,"label":label,"hint":hint,"help":{"steps":steps,"links":[]}})
}
pub fn list() -> Vec<V> {
    IDS.into_iter()
        .map(|g| {
            let (name, community, icon, _) = profile(g);
            let sms = method(
                "sms",
                "手机短信验证码",
                "请输入 11 位手机号，验证码只用于本次登录。",
                &[
                    "输入手机号，点击发送验证码。",
                    "收到短信后输入验证码，点击登录。",
                    "如需人机验证，请在官方应用完成验证或选择其他登录方式。",
                ],
            );
            let web = method(
                "web",
                "一键网页登录",
                "在官方页面登录，完成后会自动绑定并关闭窗口。",
                &[
                    "点击打开网页登录窗口。",
                    "按页面提示登录自己的账号。",
                    "窗口自动关闭后回到账号管理，点击测试签到。",
                ],
            );
            let label = if g == "mihoyo" {
                "粘贴 Cookie"
            } else {
                "粘贴 token"
            };
            let hint = match g {
                "mihoyo" => "请粘贴米游社完整 Cookie，包含 cookie_token_v2 和账号标识。",
                "kuro" => "粘贴库街区 token，或含 token 和 distinct_id 的 JSON。",
                _ => "粘贴塔吉多 token，或含 accessToken 的 JSON。",
            };
            let paste = method(
                "paste",
                label,
                hint,
                &[
                    "只使用本人账号的登录信息，请勿发给他人。",
                    "将完整内容粘贴到输入框，保存后点测试签到。",
                ],
            );
            let methods = match g {
                "kuro" => vec![web, sms, paste],
                "mihoyo" => vec![web, paste],
                _ => vec![sms, paste],
            };
            json!({
                "id":g,"name":name,"community":community,"icon":icon,
                "defaultEnabled":true,"source":"builtin","idHint":name,
                "meta":{"version":env!("CARGO_PKG_VERSION"),"author":"内置"},
                "loginMethods":methods
            })
        })
        .collect()
}
pub fn summary(a: &V) -> V {
    let c = &a["credentials"];
    let nick = first(a, &["nickname"]);
    let nickname = if !nick.is_empty() {
        nick
    } else if c["userName"].is_string() {
        val(&c["userName"])
    } else {
        let m = first(c, &["mobile", "phone"]);
        if m.is_empty() {
            String::new()
        } else {
            mask_mobile(&m)
        }
    };
    let bad = a["_decryptFailed"] == true;
    json!({
        "game":a["game"],"id":a["id"],"nickname":nickname,
        "enabled":a["enabled"]!=false,"time":s(&a["time"]),"lastResult":a["lastResult"],
        "roleWarning":if bad{"凭据解密失败，请重新登录"}else{s(&c["_roleWarning"])},
        "cookieValid":c["_cookieValid"],"_decryptFailed":bad
    })
}
pub fn first(v: &V, keys: &[&str]) -> String {
    keys.iter()
        .map(|&k| val(&v[k]))
        .find(|x| !x.is_empty())
        .unwrap_or_default()
}
pub fn md5(x: &str) -> String {
    hex::encode(Md5::digest(x.as_bytes()))
}
fn random() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}
pub fn extend(a: &mut V, b: &V) {
    if let (Some(dst), Some(src)) = (a.as_object_mut(), b.as_object()) {
        dst.extend(src.clone())
    }
}
fn award(name: &str, n: &str) -> String {
    if name.is_empty() || n.trim().is_empty() {
        name.into()
    } else {
        format!("{name} ×{n}")
    }
}
pub fn outcome(status: &str, title: &str, mut lines: Vec<String>, reward: &str) -> V {
    let level = match status {
        "success" => "success",
        "already" => "info",
        _ => "error",
    };
    if !reward.is_empty() {
        lines.push(format!("🎁 今日奖励：{reward}"))
    }
    json!({"ok":level!="error","level":level,"status":status,"title":title,"lines":lines,"reward":reward})
}
#[cfg(test)]
mod protocol_tests;
#[cfg(test)]
async fn fetch(r: RequestBuilder) -> R<(u16, V)> {
    protocol_tests::reply(r.build().unwrap())
}
#[cfg(not(test))]
async fn fetch(r: RequestBuilder) -> R<(u16, V)> {
    let res = r.send().await.map_err(crate::network_error)?;
    let code = res.status().as_u16();
    let j = res.json().await.or_else(|_| {
        if matches!(code, 401 | 402) {
            Ok(json!({"code":code}))
        } else {
            Err(format!("响应解析失败（HTTP {code}）"))
        }
    })?;
    Ok((code, j))
}
async fn request(r: RequestBuilder) -> R<V> {
    Ok(fetch(r).await?.1)
}
pub async fn signin(http: &Client, a: &V) -> (V, V) {
    let c = &a["credentials"];
    let mut update = json!({});
    let mut r = if a["_decryptFailed"] == true {
        Err("凭据解密失败，请重新登录".into())
    } else {
        match s(&a["game"]) {
            "kuro" => kuro::sign(http, c, &mut update).await,
            "mihoyo" => mihoyo::sign(http, c, &mut update).await,
            "tajiduo" => tajiduo::sign(http, c, &mut update).await,
            _ => Err("未知游戏".into()),
        }
    }
    .unwrap_or_else(|e| outcome("failed", &format!("❌ {e}"), vec![e], ""));
    if !r["accountName"].is_string() {
        r["accountName"] = summary(a)["nickname"].clone()
    }
    for (k, f) in [("roleName", "roleName"), ("userId", "userId")] {
        if r[k].is_null() {
            r[k] = json!(val(&c[f]))
        }
    }
    (r, update)
}
#[test]
fn login_methods() {
    for (g, expected) in list().iter().zip([
        vec!["web", "sms", "paste"],
        vec!["web", "paste"],
        vec!["sms", "paste"],
    ]) {
        assert_eq!(
            arr(&g["loginMethods"])
                .iter()
                .map(|m| s(&m["kind"]))
                .collect::<Vec<_>>(),
            expected
        )
    }
}
