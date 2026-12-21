use super::*;
const BASE: &str = "https://api.kurobbs.com";
const SERVER: &str = "76402e5b20be2c39f095a152090afddc";
const IOS:&str="Mozilla/5.0 (iPhone; CPU iPhone OS 17_3 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) KuroGameBox/2.2.0";
fn local_ip() -> String {
    (|| -> std::io::Result<String> {
        let sock = std::net::UdpSocket::bind("0.0.0.0:0")?;
        sock.connect("192.0.2.1:80")?;
        Ok(sock.local_addr()?.ip().to_string())
    })()
    .unwrap_or_else(|_| "127.0.0.1".into())
}
fn android(h: &Client, path: &str, ip: &str) -> RequestBuilder {
    h.post(format!("{BASE}{path}"))
        .header("osversion", "Android")
        .header("countrycode", "CN")
        .header("ip", ip)
        .header("model", "2211133C")
        .header("source", "android")
        .header("lang", "zh-Hans")
        .header("version", "1.0.9")
        .header("versioncode", "1090")
        .header("user-agent", "okhttp/3.10.0")
        .header("accept", "*/*")
        .header("content-type", "application/x-www-form-urlencoded")
}
fn login(h: &Client, path: &str, d: &str, id: &str) -> RequestBuilder {
    android(h, path, "192.168.1.101")
        .header("devcode", d)
        .header("distinct_id", id)
        .header("accept-encoding", "gzip")
}
fn sms_response(j: &V) -> V {
    let captcha = j["data"]["geeTest"].as_bool().unwrap_or_else(|| {
        j["data"]["geeTest"].is_object()
            || j["data"]["geeTest"] == 1
            || !s(&j["data"]["geeTest"]).is_empty()
    });
    let ok = j["code"] == 200 && !captcha;
    let mut msg = val(&j["msg"]);
    if msg.is_empty() {
        msg = if ok {
            "验证码已发送"
        } else if captcha {
            "需要极验人机验证，请改用网页登录"
        } else {
            "发送失败"
        }
        .into()
    }
    if j["code"] != 200 {
        msg.push_str(&format!("(code={})", j["code"]))
    }
    json!({"ok":ok,"needCaptcha":captcha,"msg":msg})
}
pub async fn send_sms(h: &Client, m: &str) -> R<V> {
    let j = request(
        login(h, "/user/getSmsCode", &random(), &random())
            .form(&[("mobile", m), ("geeTestData", "")]),
    )
    .await?;
    Ok(sms_response(&j))
}
pub async fn sms(h: &Client, m: &str, code: &str) -> R<V> {
    let d = random();
    let id = random();
    let j = request(login(h, "/user/sdkLogin", &d, &id).form(&[
        ("code", code),
        ("devCode", &d),
        ("gameList", ""),
        ("mobile", m),
    ]))
    .await?;
    if j["code"] != 200 || s(&j["data"]["token"]).is_empty() {
        return Err(format!("登录失败(code={}) {}", j["code"], s(&j["msg"])));
    }
    let mut cred = json!({"mobile":m,"token":j["data"]["token"],"devcode":d,"distinct_id":id,"loginAt":iso(),"source":"sms"});
    // 登录成功后顺手补齐稳定身份 userId/userName，确保与网页登录/粘贴登录跨方式识别为同一账号。
    if let Ok(mine) = request(user(h, &cred, &local_ip(), false)).await {
        if mine["code"] == 200 {
            let uid = val(&mine["data"]["mine"]["userId"]);
            if !uid.is_empty() {
                cred["userId"] = json!(uid);
            }
            let uname = val(&mine["data"]["mine"]["userName"]);
            if !uname.is_empty() {
                cred["userName"] = json!(uname);
            }
        }
    }
    Ok(cred)
}
fn credentials(t: &str, distinct: &str, source: &str) -> R<V> {
    if t.trim().is_empty() {
        return Err("token 为空".into());
    }
    Ok(
        json!({"mobile":"","token":t.trim(),"devcode":random(),"distinct_id":if distinct.trim().is_empty(){random()}else{distinct.trim().into()},"loginAt":iso(),"source":source}),
    )
}
pub fn paste(t: &str) -> R<V> {
    if t.trim().starts_with('{') {
        let j: V = serde_json::from_str(t).map_err(|_| "登录信息格式错误")?;
        credentials(s(&j["token"]), s(&j["distinct_id"]), "paste")
    } else {
        credentials(t, "", "paste")
    }
}
/// 粘贴 token 入库前必须联网校验：依次尝试网页(h5)与客户端(android)端头，
/// 自动识别 token 所属端并补齐稳定身份 userId/userName；两端均无效则拒绝入库。
pub async fn paste_verify(h: &Client, raw: &str) -> R<V> {
    let base = paste(raw)?;
    let ip = local_ip();
    for source in ["web", "sms"] {
        let mut c = base.clone();
        c["source"] = json!(source);
        if let Ok(j) = request(user(h, &c, &ip, false)).await {
            let uid = val(&j["data"]["mine"]["userId"]);
            if j["code"] == 200 && !uid.is_empty() {
                c["userId"] = json!(uid);
                let uname = val(&j["data"]["mine"]["userName"]);
                if !uname.is_empty() {
                    c["userName"] = json!(uname);
                }
                return Ok(c);
            }
        }
    }
    Err("token 无效或已过期，未保存账号（请重新获取，或改用「一键网页登录」）".into())
}
fn user(h: &Client, c: &V, ip: &str, roles: bool) -> RequestBuilder {
    let path = if roles {
        "/user/role/findRoleList"
    } else {
        "/user/mineV2"
    };
    let id = s(&c["distinct_id"]);
    let dev = if id.is_empty() { s(&c["devcode"]) } else { id };
    let web = c["source"] == "web";
    let r=if web{
        let ua="Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
        h.post(format!("{BASE}{path}"))
          .header("source","h5")
          .header("devCode",dev)
          .header("distinct_id",dev)
          .header("version","3.0.0")
          .header("content-type","application/x-www-form-urlencoded;charset=utf-8")
          .header("user-agent",ua)
          .header("accept","*/*")
    }else{
        android(h,path,ip).header("deviceid",id).header("ds","")
    }.header("token",s(&c["token"]));
    if roles {
        r.body("gameId=3")
    } else if web {
        r.form(&[("mobile", ""), ("devCode", dev), ("distinct_id", dev)])
    } else {
        r.body("")
    }
}
pub async fn login_by_web_token(h: &Client, t: &str, d: &str) -> R<V> {
    let mut c = credentials(t, d, "web")?;
    let j = request(user(h, &c, "", false)).await?;
    if j["code"] == 220 || j["code"] == 401 {
        return Err("登录态已失效，请重新登录".into());
    }
    let id = val(&j["data"]["mine"]["userId"]);
    if !id.is_empty() {
        c["userId"] = json!(id);
    }
    let uname = val(&j["data"]["mine"]["userName"]);
    if !uname.is_empty() {
        c["userName"] = json!(uname);
    }
    Ok(c)
}
fn reward(j: &V, day: &str) -> String {
    if j["code"] != 200 {
        return String::new();
    }
    arr(&j["data"])
        .iter()
        .find(|v| s(&v["sigInDate"]).starts_with(day))
        .map(|v| award(s(&v["goodsName"]), &val(&v["goodsNum"])))
        .unwrap_or_default()
}
#[allow(clippy::too_many_arguments)]
fn sign_req(
    h: &Client,
    c: &V,
    ip: &str,
    path: &str,
    rid: &str,
    uid: &str,
    month: &str,
    use_h5: bool,
) -> RequestBuilder {
    let token = s(&c["token"]);
    let id = s(&c["distinct_id"]);
    let dev = if id.is_empty() { s(&c["devcode"]) } else { id };
    let base = h
        .post(format!("{BASE}/encourage/signIn/{path}"))
        .header("Accept", "application/json, text/plain, */*")
        .header("Sec-Fetch-Site", "same-site")
        .header("Sec-Fetch-Mode", "cors")
        .header("token", token)
        .header(
            "content-type",
            "application/x-www-form-urlencoded; charset=utf-8",
        );
    let req = if use_h5 {
        let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
        base.header("source", "h5")
            .header("version", "3.0.0")
            .header("Origin", "https://www.kurobbs.com")
            .header("Referer", "https://www.kurobbs.com/")
            .header("User-Agent", ua)
            .header("devCode", dev)
            .header("distinct_id", dev)
    } else {
        base.header("source", "ios")
            .header("Origin", "https://web-static.kurobbs.com")
            .header("User-Agent", IOS)
            .header("devCode", format!("{ip}, {IOS}"))
    };
    req.form(&[
        ("gameId", "3"),
        ("serverId", SERVER),
        ("roleId", rid),
        ("userId", uid),
        ("reqMonth", month),
    ])
}
pub async fn sign(h: &Client, c: &V, u: &mut V) -> R<V> {
    let token = s(&c["token"]);
    if token.is_empty() {
        return Err("缺少 token，请重新登录".into());
    }
    let ip = local_ip();
    let mut uid = val(&c["userId"]);
    let mut rid = val(&c["roleId"]);
    let mut name = val(&c["roleName"]);
    let mut expired = false;
    let mut missing = false;
    let mut lines = vec![];
    if uid.is_empty() {
        match request(user(h, c, &ip, false)).await {
            Ok(j) => {
                uid = val(&j["data"]["mine"]["userId"]);
                if !uid.is_empty() {
                    u["userId"] = json!(uid)
                } else {
                    expired = j["code"] == 220;
                    lines.push(format!("用户信息查询返回 {}", j["code"]))
                }
            }
            Err(e) => lines.push(e),
        }
    }
    if rid.is_empty() {
        match request(user(h, c, &ip, true)).await {
            Ok(j) => {
                let role = &j["data"][0];
                rid = val(&role["roleId"]);
                if !rid.is_empty() {
                    name = val(&role["roleName"]);
                    u["roleId"] = json!(rid);
                    u["roleName"] = json!(name)
                } else {
                    expired |= j["code"] == 220;
                    missing = j["code"] == 200;
                    lines.push(format!("角色查询返回 {}", j["code"]))
                }
            }
            Err(e) => lines.push(e),
        }
    }
    if uid.is_empty() || rid.is_empty() {
        let (status, title) = if missing {
            ("failed", "❌ 未找到鸣潮角色，请确认已创建角色")
        } else if expired {
            ("auth-expired", "❌ 登录已过期，请重新登录")
        } else {
            ("failed", "❌ 获取用户信息失败，请检查网络后重试")
        };
        return Ok(outcome(status, title, lines, ""));
    }
    let month = chrono::Local::now().format("%m").to_string();
    let mut use_h5 = c["source"] == "web";
    let mut j = request(sign_req(h, c, &ip, "v2", &rid, &uid, &month, use_h5)).await?;
    // 端头自动回退：如粘贴或跨端 token 首次报 220，换另一端请求头再试一次。
    if j["code"] == 220 {
        let alt = request(sign_req(h, c, &ip, "v2", &rid, &uid, &month, !use_h5)).await;
        if let Ok(alt_j) = alt {
            if alt_j["code"] != 220 {
                use_h5 = !use_h5;
                j = alt_j;
            }
        }
    }
    let err = format!("❌ 签到失败(code={})：{}", j["code"], s(&j["msg"]));
    let (status, title) = match j["code"].as_i64() {
        Some(200) => ("success", "✅ 签到成功"),
        Some(1511) => ("already", "ℹ️ 今天已签到过"),
        Some(1513) => ("failed", "❌ 用户信息异常"),
        Some(220) => ("auth-expired", "❌ 登录已过期，需要重新获取 token"),
        _ => ("failed", err.as_str()),
    };
    let gift = if matches!(status, "success" | "already") {
        reward(
            &request(sign_req(
                h,
                c,
                &ip,
                "queryRecordV2",
                &rid,
                &uid,
                &month,
                use_h5,
            ))
            .await
            .unwrap_or_default(),
            &chrono::Utc::now().format("%F").to_string(),
        )
    } else {
        String::new()
    };
    lines.push(title.into());
    let mut r = outcome(status, title, lines, &gift);
    r["roleName"] = json!(name);
    r["userId"] = json!(uid);
    if !s(&c["mobile"]).is_empty() {
        r["accountName"] = json!(mask_mobile(s(&c["mobile"])))
    }
    Ok(r)
}
#[test]
fn split_headers_and_captcha() {
    let h = Client::new();
    let mut c = paste(r#"{"token":"sample","distinct_id":"d"}"#).unwrap();
    assert_eq!(
        user(&h, &c, "", false).build().unwrap().headers()["source"],
        "android"
    );
    c["source"] = json!("web");
    let req = user(&h, &c, "", false).build().unwrap();
    assert_eq!(req.headers()["source"], "h5");
    assert_eq!(req.headers()["devCode"], "d");
    assert_eq!(req.headers()["distinct_id"], "d");
    assert_eq!(
        req.body().unwrap().as_bytes().unwrap(),
        b"mobile=&devCode=d&distinct_id=d"
    );
    let s_h5 = sign_req(&h, &c, "127.0.0.1", "v2", "r1", "u1", "12", true)
        .build()
        .unwrap();
    assert_eq!(s_h5.headers()["source"], "h5");
    assert_eq!(s_h5.headers()["devCode"], "d");
    let s_ios = sign_req(&h, &c, "127.0.0.1", "v2", "r1", "u1", "12", false)
        .build()
        .unwrap();
    assert_eq!(s_ios.headers()["source"], "ios");
    assert_eq!(
        sms_response(&json!({"code":200,"data":{"geeTest":true}}))["needCaptcha"],
        true
    );
    assert_eq!(
        reward(
            &json!({"code":200,"data":[{"sigInDate":"day","goodsName":"星","goodsNum":3}]}),
            "day"
        ),
        "星 ×3"
    );
}
