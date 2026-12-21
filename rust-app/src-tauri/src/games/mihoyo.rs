use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
const ACT: &str = "e202304121516551";
const VERSION: &str = "2.102.1";
const SALT: &str = "yBh10ikxtLPoIhgwgPZSv5dmfaOTSJ6a";
const UA:&str="Mozilla/5.0 (Linux; Android 13; PHK110 Build/SKQ1.221119.001; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/126.0.6478.133 Mobile Safari/537.36 miHoYoBBS/";
fn ds(t: i64, r: &str) -> String {
    format!("{t},{r},{}", md5(&format!("salt={SALT}&t={t}&r={r}")))
}
fn web_ds() -> String {
    ds(chrono::Utc::now().timestamp(), &random()[..6])
}
fn parse(raw: &str) -> R<V> {
    let prefix = regex::Regex::new(r#"(?i)^["']?\s*cookie(?:\s*:\s*|\s+)"#).unwrap();
    let x = prefix.replace(raw.trim(), "");
    let start = regex::Regex::new(r"[A-Za-z0-9_-]+\s*=\s*[^;\s]")
        .unwrap()
        .find(&x)
        .map_or(0, |m| m.start());
    let cookie = x[start..]
        .split([';', '\r', '\n'])
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    let get = |name: &str| {
        cookie
            .split(';')
            .filter_map(|p| p.trim().split_once(['=', ':']))
            .find(|(k, v)| k.trim() == name && !v.trim().is_empty())
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let id = [
        "account_id_v2",
        "ltuid_v2",
        "account_id",
        "ltuid",
        "stuid",
        "login_uid",
    ]
    .iter()
    .map(|k| get(k))
    .find(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
    .ok_or("未识别到账号标识，请粘贴登录后的完整 Cookie")?;
    let mut c = json!({"userName":id,"userId":id,"cookie":cookie,"gameUid":"","region":"","roleName":"","source":"cookie","_roleWarning":""});
    if !get("stoken_v2").is_empty() && !get("mid").is_empty() {
        c["stokenV2"] = json!(get("stoken_v2"));
        c["mid"] = json!(get("mid"))
    } else if !get("stoken").is_empty() {
        c["stokenV1"] = json!(get("stoken"));
        c["stuid"] = json!(id)
    }
    Ok(c)
}
fn base(r: RequestBuilder, cookie: &str, ver: &str, post: bool) -> RequestBuilder {
    let r = r
        .header("Cookie", cookie)
        .header("Accept", "application/json, text/plain, */*")
        .header("User-Agent", format!("{UA}{ver}"));
    if post {
        r.header("Content-Type", "application/json; charset=utf-8")
    } else {
        r.header("Content-Type", "application/x-www-form-urlencoded")
            .header("Content-Length", "0")
    }
}
fn luna(h: &Client, c: &V, path: &str) -> RequestBuilder {
    let url = format!("https://api-takumi.mihoyo.com/event/luna/{path}");
    let body = json!({"act_id":ACT,"lang":"zh-cn","uid":s(&c["gameUid"]),"region":s(&c["region"])});
    let r = match path {
        "sign" => h.post(url).body(body.to_string()),
        "info" => h.get(url).query(&[
            ("act_id", ACT),
            ("lang", "zh-cn"),
            ("region", s(&c["region"])),
            ("uid", s(&c["gameUid"])),
        ]),
        _ => h.get(url).query(&[("act_id", ACT), ("lang", "zh-cn")]),
    };
    let fp: String = STANDARD
        .encode(rand::random::<[u8; 16]>())
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(13)
        .collect();
    base(r, s(&c["cookie"]), VERSION, path == "sign")
        .header("x-rpc-app_version", VERSION)
        .header("X-Requested-With", "com.mihoyo.hyperion")
        .header("x-rpc-client_type", "5")
        .header("Referer", "https://webstatic.mihoyo.com/")
        .header("Origin", "https://webstatic.mihoyo.com/")
        .header("DS", web_ds())
        .header("x-rpc-device_id", random())
        .header("x-rpc-device_fp", fp)
        .header("x-rpc-signgame", "hkrpg")
}
fn roles(c: &mut V, j: &V) -> bool {
    let list = arr(&j["data"]["list"]);
    for item in list {
        if val(&item["game_id"]) == "6"
            || item["game"] == "hkrpg"
            || s(&item["game_biz"]).starts_with("hkrpg")
        {
            c["gameUid"] = json!(first(item, &["game_role_id", "game_uid"]));
            c["region"] = json!(s(&item["region"]));
            c["roleName"] = json!(s(&item["nickname"]));
            if !s(&c["roleName"]).is_empty() {
                c["userName"] = c["roleName"].clone()
            }
            return true;
        }
    }
    if j["retcode"] == 0 || j["data"]["list"].is_array() {
        c["_roleWarning"] = json!("未找到星铁角色，可在官方社区确认后重新绑定");
        true
    } else {
        false
    }
}
pub async fn login_by_cookie(h: &Client, raw: &str) -> R<V> {
    let mut c = parse(raw)?;
    let mut card_ok = false;
    for v in ["2.34.1", VERSION, "2.55.0"] {
        let r = h
            .get("https://api-takumi-record.mihoyo.com/game_record/card/wapi/getGameRecordCard")
            .query(&[("uid", s(&c["userId"]))]);
        let r = base(r, s(&c["cookie"]), v, false)
            .header("x-rpc-client_type", "5")
            .header("x-rpc-app_version", v)
            .header("DS", web_ds());
        if let Ok(j) = request(r).await {
            if roles(&mut c, &j) {
                card_ok = true;
                break;
            }
        }
    }
    let valid = if !s(&c["gameUid"]).is_empty() && !s(&c["region"]).is_empty() {
        request(luna(h, &c, "info"))
            .await
            .is_ok_and(|j| j["retcode"] == 0)
    } else {
        card_ok
            && request(luna(h, &c, "home"))
                .await
                .is_ok_and(|j| j["retcode"] == 0)
    };
    c["_cookieValid"] = json!(valid);
    Ok(c)
}
fn replace(cookie: &str, token: &str) -> String {
    let mut parts: Vec<String> = cookie.split(';').map(|s| s.trim().to_string()).collect();
    let new = format!("cookie_token={token}");
    if let Some(v) = parts.iter_mut().find(|x| x.starts_with("cookie_token=")) {
        *v = new
    } else {
        parts.push(new)
    }
    parts.join("; ")
}
async fn renew(h: &Client, c: &V) -> R<String> {
    let mut req =
        h.get("https://passport-api.mihoyo.com/account/auth/api/getCookieAccountInfoBySToken");
    let auth = if !s(&c["stokenV2"]).is_empty() && !s(&c["mid"]).is_empty() {
        req = req.header(
            "x-rpc-device_id",
            c["deviceId"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(random),
        );
        format!("stoken_v2={}; mid={}", s(&c["stokenV2"]), s(&c["mid"]))
    } else if !s(&c["stokenV1"]).is_empty() && !s(&c["stuid"]).is_empty() {
        format!("stuid={}; stoken={}", s(&c["stuid"]), s(&c["stokenV1"]))
    } else {
        return Err("缺少续期信息".into());
    };
    let j = request(base(req, &auth, VERSION, false)).await?;
    let t = s(&j["data"]["cookie_token"]);
    if j["retcode"] != 0 || t.is_empty() {
        return Err(if j["retcode"] == -100 {
            "SToken 已失效"
        } else {
            "续期失败"
        }
        .into());
    }
    Ok(replace(s(&c["cookie"]), t))
}
fn reward(home: &V, info: &V) -> String {
    let d = &info["data"];
    if d["is_sign"] != true {
        return String::new();
    }
    let Some(idx) = val(&d["total_sign_day"])
        .parse::<usize>()
        .ok()
        .and_then(|x| x.checked_sub(1))
    else {
        return String::new();
    };
    let a = &home["data"]["awards"][idx];
    award(s(&a["name"]), &val(&a["cnt"]))
}
pub async fn sign(h: &Client, cred: &V, u: &mut V) -> R<V> {
    let mut c = cred.clone();
    let mut lines = vec![];
    if s(&c["cookie"]).is_empty() {
        return Err("缺少 Cookie，请重新登录".into());
    }
    if !first(&c, &["stokenV2", "stokenV1"]).is_empty() {
        match renew(h, &c).await {
            Ok(cookie) => {
                if c["cookie"] != cookie {
                    u["cookie"] = json!(cookie);
                    c["cookie"] = json!(cookie);
                    lines.push("已用 SToken 自动续期 Cookie".into())
                }
            }
            Err(e) => lines.push(format!("⚠️ {e}，继续使用原 Cookie")),
        }
    }
    let home = request(luna(h, &c, "home")).await?;
    let info = request(luna(h, &c, "info")).await?;
    let j = if info["data"]["is_sign"] == true {
        json!({"retcode":-5003})
    } else {
        request(luna(h, &c, "sign")).await?
    };
    let err = format!(
        "❌ 签到失败(retcode={})：{}",
        j["retcode"],
        s(&j["message"])
    );
    let (status, title) = match j["retcode"].as_i64() {
        Some(0) => ("success", "✅ 签到成功"),
        Some(-5003) => ("already", "ℹ️ 今天已签到过"),
        Some(-100) => ("auth-expired", "❌ 登录已过期，请重新登录"),
        _ => ("failed", err.as_str()),
    };
    lines.push(title.into());
    let d = request(luna(h, &c, "info")).await.unwrap_or(info);
    Ok(outcome(status, title, lines, &reward(&home, &d)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ds_vector() {
        assert_eq!(
            ds(123, "abcdef"),
            "123,abcdef,914a94e9ad092e52a900937adde3b595"
        )
    }
    #[test]
    fn cookie_first_and_post_headers() {
        let c = parse("cookie_token_v2=demo; ltuid_v2=7").unwrap();
        assert_eq!(c["cookie"], "cookie_token_v2=demo; ltuid_v2=7");
        let req = luna(&Client::new(), &c, "sign").build().unwrap();
        assert_eq!(req.headers().get_all("content-type").iter().count(), 1);
        assert_eq!(req.headers()["x-rpc-signgame"], "hkrpg");
        assert_eq!(req.url().path(), "/event/luna/sign");
    }
    #[test]
    fn cookies_and_roles() {
        let mut c = parse("Cookie: ltuid_v2=42;\ncookie_token_v2=x; stoken_v2=y; mid=z").unwrap();
        assert_eq!(c["stokenV2"], "y");
        assert_eq!(c["userId"], "42");
        assert!(parse("other=1").is_err());
        assert_eq!(
            replace("cookie_token_v2=x", "new"),
            "cookie_token_v2=x; cookie_token=new"
        );
        assert_eq!(
            replace("cookie_token=x; k=q", "new"),
            "cookie_token=new; k=q"
        );
        assert!(roles(
            &mut c,
            &json!({"data":{"list":[{"game_biz":"hkrpg_cn","game_role_id":42,"nickname":"星"}]}})
        ));
        assert_eq!(c["gameUid"], "42");
        assert_eq!(
            reward(
                &json!({"data":{"awards":[{"name":"星","cnt":2}]}}),
                &json!({"data":{"is_sign":true,"total_sign_day":1}})
            ),
            "星 ×2"
        );
    }
}
