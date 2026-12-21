use super::*;
use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyInit};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::Rng;
use std::collections::BTreeMap;
const APP: &str = "10551";
const VER: &str = "1.2.2";
const BBS: &str = "https://bbs-api.tajiduo.com";
const UA: &str = "HTAssistant/106 CFNetwork/3860.200.71 Darwin/25.1.0";
const ORIGIN: &str = "https://webstatic.tajiduo.com";
// 原插件协议常量，与用户的登录凭据无关。
const LH: &str = "5fd254cc0c8740d7a57376415ce40ede";
fn uuid() -> String {
    let mut a = rand::random::<[u8; 16]>();
    a[6] = (a[6] & 15) | 64;
    a[8] = (a[8] & 63) | 128;
    let t = hex::encode_upper(a);
    format!(
        "{}-{}-{}-{}-{}",
        &t[..8],
        &t[8..12],
        &t[12..16],
        &t[16..20],
        &t[20..]
    )
}
pub fn generate() -> V {
    json!({"deviceid":random().to_uppercase(),"openudid":uuid(),"vendorid":uuid()})
}
fn ds(t: i64, n: &str) -> String {
    format!("{t},{n},{}", md5(&format!("{t}{n}{VER}pUds3dfMkl")))
}
fn sign_params(p: &V) -> String {
    let sorted: BTreeMap<_, _> = p.as_object().unwrap().iter().collect();
    let mut x = String::new();
    for v in sorted.values() {
        x.push_str(&val(v))
    }
    x.push_str(LH);
    md5(&x)
}
fn encrypt(x: &str) -> String {
    let mut buf = vec![0; x.len() + 16];
    buf[..x.len()].copy_from_slice(x.as_bytes());
    let cipher = ecb::Encryptor::<aes::Aes128>::new(b"a57376415ce40ede".into());
    STANDARD.encode(
        cipher
            .encrypt_padded_mut::<Pkcs7>(&mut buf, x.len())
            .unwrap(),
    )
}
fn params(fp: &V, ms: bool) -> V {
    let d = &fp["deviceid"];
    let now = chrono::Utc::now();
    let timestamp = if ms {
        now.timestamp_millis()
    } else {
        now.timestamp()
    };
    json!({
        "adid":d,"adm":"","appId":APP,"bid":"com.pwrd.htassistant","channelId":"2",
        "deviceId":d,"iOSAppOnMac":"0","mac":d,"openudid":fp["openudid"],
        "osType":"1","sdkVersion":"4.131.0","t":timestamp.to_string(),
        "vendorid":fp["vendorid"],"version":VER
    })
}
async fn laohu(h: &Client, path: &str, mut p: V) -> R<V> {
    p["sign"] = json!(sign_params(&p));
    request(
        h.post(format!("https://user.laohu.com{path}"))
            .header(
                "User-Agent",
                "HTAssistant/1.2.2 (iPhone; iOS 26.1; Scale/3.00)",
            )
            .form(&p),
    )
    .await
}
fn msg(j: &V) -> String {
    format!(
        "{}(code={})",
        first(j, &["message", "msg", "errMsg", "error"]),
        j["code"]
    )
}
fn native(r: RequestBuilder, c: &V, auth: &str) -> RequestBuilder {
    let nonce: String = rand::thread_rng()
        .sample_iter(rand::distributions::Alphanumeric)
        .take(8)
        .map(char::from)
        .collect();
    r.header("Accept", "application/json, text/plain, */*")
        .header("User-Agent", UA)
        .header("Authorization", auth)
        .header("appversion", VER)
        .header("platform", "ios")
        .header(
            "uid",
            if val(&c["uid"]).is_empty() {
                "0".into()
            } else {
                val(&c["uid"])
            },
        )
        .header("deviceid", s(&c["deviceid"]))
        .header("ds", ds(chrono::Utc::now().timestamp(), &nonce))
}
fn h5(r: RequestBuilder, c: &V) -> RequestBuilder {
    let ua="Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
    r.header("Accept", "application/json, text/plain, */*")
        .header("Authorization", s(&c["token"]))
        .header("Origin", ORIGIN)
        .header("Referer", format!("{ORIGIN}/"))
        .header("User-Agent", ua)
}
pub async fn send_sms(h: &Client, m: &str, fp: &V) -> R<V> {
    let mut p = params(fp, false);
    extend(&mut p, &json!({"areaCodeId":"1","cellphone":m,"type":"18"}));
    let j = laohu(h, "/m/newApi/sendPhoneCaptchaWithOutLogin", p).await?;
    let ok = j["code"] == 0;
    Ok(
        json!({"ok":ok,"needCaptcha":false,"msg":if !ok{msg(&j)}else if s(&j["message"]).is_empty(){"验证码已发送".into()}else{val(&j["message"])}}),
    )
}
fn credentials(fp: &V, d: &V, m: &str, source: &str) -> R<V> {
    let mut c = fp.clone();
    let token = first(d, &["token", "accessToken"]);
    if token.trim().is_empty() {
        return Err("token 为空".into());
    }
    let uid = val(&d["uid"]);
    extend(
        &mut c,
        &json!({"token":token,"refreshToken":s(&d["refreshToken"]),"phone":m,"uid":if uid.is_empty(){"0"}else{&uid},"source":source,"loginAt":iso()}),
    );
    if source == "paste" && !s(&d["deviceid"]).is_empty() {
        c["deviceid"] = d["deviceid"].clone()
    }
    Ok(c)
}
pub fn paste(raw: &str, fp: &V) -> R<V> {
    let j = if raw.trim().starts_with('{') {
        serde_json::from_str(raw).map_err(|_| "登录信息格式错误")?
    } else {
        json!({"token":raw.trim()})
    };
    credentials(fp, &j, "", "paste")
}
/// 粘贴 token 入库前只读校验（不签到、不刷新 refreshToken），无效/过期则直接拒绝保存。
pub async fn paste_verify(h: &Client, raw: &str, fp: &V) -> R<V> {
    let mut c = paste(raw, fp)?;
    let (status, j) = fetch(native(
        h.get(format!("{BBS}/apihub/api/getUserTasks?gid=1")),
        &c,
        s(&c["token"]),
    ))
    .await?;
    if expired(status, &j) {
        return Err(
            "凭据无效或已过期（code=402），未保存账号（请核对 token 或改用「手机短信验证码」登录）"
                .into(),
        );
    }
    if !ok(&j) {
        return Err(format!("凭据校验未通过：{}（未保存账号）", msg(&j)));
    }
    if let Some(uid) = ["task_list1", "task_list2"]
        .iter()
        .flat_map(|k| arr(&j["data"][*k]))
        .map(|t| val(&t["uid"]))
        .find(|x| !x.is_empty() && x != "0")
    {
        c["account_uid"] = json!(uid);
        if val(&c["uid"]).is_empty() || val(&c["uid"]) == "0" {
            c["uid"] = json!(uid);
        }
    }
    Ok(c)
}
pub async fn sms(h: &Client, m: &str, code: &str, fp: &V) -> R<V> {
    let mut p = params(fp, true);
    extend(
        &mut p,
        &json!({
            "areaCodeId":"1","captcha":encrypt(code),"cellphone":encrypt(m),
            "deviceModel":"iPhone","deviceName":"iPhone","deviceSys":"26.1",
            "deviceType":"iPhone17,2","idfa":"00000000-0000-0000-0000-000000000000","type":"18"
        }),
    );
    let j = laohu(h, "/openApi/sms/new/login", p).await?;
    let d = &j["result"];
    if j["code"] != 0 || s(&d["token"]).is_empty() {
        return Err(format!("登录失败：{}", msg(&j)));
    }
    let b = request(
        native(h.post(format!("{BBS}/usercenter/api/login")), fp, "").form(&[
            ("token", s(&d["token"])),
            ("userIdentity", &val(&d["userId"])),
            ("appId", APP),
        ]),
    )
    .await?;
    if b["ok"] != true || s(&b["data"]["accessToken"]).is_empty() {
        return Err(format!("社区登录失败：{}", msg(&b)));
    }
    credentials(fp, &b["data"], m, "sms")
}
fn ok(j: &V) -> bool {
    j["ok"] == true && j["code"] == 0
}
fn expired(status: u16, j: &V) -> bool {
    matches!(status, 401 | 402) || matches!(j["code"].as_i64(), Some(401 | 402))
}
fn reward(j: &V, days: usize) -> String {
    if !ok(j) || days == 0 {
        return String::new();
    }
    let d = &j["data"];
    let list = [d, &d["items"], &d["rewards"], &d["list"]]
        .into_iter()
        .find(|l| l.is_array())
        .unwrap_or(&V::Null);
    let item = &list[days - 1];
    award(
        first(item, &["name", "itemName", "title"]).trim(),
        &first(item, &["num", "count", "quantity"]),
    )
}
struct Session<'a> {
    h: &'a Client,
    c: V,
    update: &'a mut V,
    refreshed: bool,
    lines: Vec<String>,
}
impl Session<'_> {
    // 一次签到最多续期一次，首次请求始终使用现有凭据。
    async fn call(&mut self, make: impl Fn(&V) -> RequestBuilder) -> R<V> {
        let (status, j) = fetch(make(&self.c)).await?;
        if !expired(status, &j) {
            return Ok(j);
        }
        if self.refreshed || s(&self.c["refreshToken"]).is_empty() {
            let code = if j["code"].is_i64() {
                val(&j["code"])
            } else {
                status.to_string()
            };
            return Err(format!("登录凭据已失效，请重新登录（code={code}）"));
        }
        self.refreshed = true;
        let r = native(
            self.h.post(format!("{BBS}/usercenter/api/refreshToken")),
            &self.c,
            s(&self.c["refreshToken"]),
        )
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body("");
        let (status, b) = fetch(r).await?;
        let d = &b["data"];
        if !ok(&b) || s(&d["accessToken"]).is_empty() || s(&d["refreshToken"]).is_empty() {
            return Err(if expired(status, &b) {
                "登录凭据已失效，请重新登录（续期返回 code=402）".into()
            } else {
                format!("续期失败：{}", msg(&b))
            });
        }
        let uid = if d["uid"].is_null() {
            val(&self.c["uid"])
        } else {
            val(&d["uid"])
        };
        extend(
            self.update,
            &json!({"uid":uid,"token":d["accessToken"],"refreshToken":d["refreshToken"]}),
        );
        extend(&mut self.c, self.update);
        self.lines.push("登录态失效，已续期并重试一次".into());
        let (st2, j2) = fetch(make(&self.c)).await?;
        if expired(st2, &j2) {
            return Err("登录凭据已失效，请重新登录".into());
        }
        Ok(j2)
    }
    async fn community(&mut self) -> R<String> {
        let h = self.h;
        let j = self
            .call(|c| {
                native(
                    h.post(format!("{BBS}/apihub/api/signin")),
                    c,
                    s(&c["token"]),
                )
                .form(&[("communityId", "2")])
            })
            .await?;
        if ok(&j) && !j["data"].is_null() {
            let mut gifts = vec![];
            for (k, label) in [("goldCoin", "金币"), ("exp", "经验")] {
                let v = &j["data"][k];
                if !v.is_null() && v != 0 {
                    gifts.push(format!("+{}{label}", val(v)))
                }
            }
            return Ok(format!("✅ 社区签到成功 {}", gifts.join(" / ")));
        }
        let m = msg(&j);
        if j["code"] == 5001 || ["已签", "已经签到", "重复"].iter().any(|t| m.contains(t)) {
            Ok("ℹ️ 社区今日已签到".into())
        } else {
            Err(m)
        }
    }
    async fn cards(&mut self) -> R<Vec<V>> {
        let h = self.h;
        let mut uid = first(&self.c, &["account_uid", "uid"]);
        if uid.is_empty() || uid == "0" {
            let j = self
                .call(|c| {
                    native(
                        h.get(format!("{BBS}/apihub/api/getUserTasks?gid=1")),
                        c,
                        s(&c["token"]),
                    )
                })
                .await?;
            if !ok(&j) {
                return Err(msg(&j));
            }
            uid = ["task_list1", "task_list2"]
                .iter()
                .flat_map(|k| arr(&j["data"][*k]))
                .map(|t| val(&t["uid"]))
                .find(|x| !x.is_empty())
                .ok_or("无法获取账号 uid")?;
            self.update["account_uid"] = json!(uid)
        }
        let j = self
            .call(|c| {
                native(
                    h.get(format!("{BBS}/apihub/api/getGameRecordCard"))
                        .query(&[("uid", &uid)]),
                    c,
                    s(&c["token"]),
                )
            })
            .await?;
        if !ok(&j) {
            return Err(msg(&j));
        }
        if arr(&j["data"]).is_empty() {
            return Err("未找到绑定游戏，请在塔吉多绑定角色".into());
        }
        Ok(arr(&j["data"]).to_vec())
    }
    async fn role(&mut self, g: &str, r: &str) -> R<(String, String)> {
        let h = self.h;
        let state = || {
            h.get(format!("{BBS}/apihub/awapi/signin/state"))
                .query(&[("gameId", g)])
        };
        let mut st = self.call(|c| h5(state(), c)).await?;
        let already = ok(&st) && st["data"]["todaySign"] == true;
        if !already {
            let j = self
                .call(|c| {
                    h5(h.post(format!("{BBS}/apihub/awapi/sign")), c)
                        .form(&[("gameId", g), ("roleId", r)])
                })
                .await?;
            if j["code"] == 5052 {
                return Ok(("ℹ️ 今日已签到".into(), String::new()));
            }
            if !ok(&j) {
                return Err(msg(&j));
            }
            st = request(state().header("Authorization", s(&self.c["token"])))
                .await
                .unwrap_or_default();
        }
        let days = val(&st["data"]["days"]).parse().unwrap_or(0);
        let gift = if days > 0 {
            reward(
                &request(h5(
                    h.get(format!("{BBS}/apihub/awapi/sign/rewards"))
                        .query(&[("gameId", g), ("roleId", r)]),
                    &self.c,
                ))
                .await
                .unwrap_or_default(),
                days,
            )
        } else {
            String::new()
        };
        let mut text = if already {
            "ℹ️ 今日已签到"
        } else {
            "✅ 签到成功"
        }
        .to_string();
        if days > 0 {
            text.push_str(&format!("（本月累计 {days} 天）"))
        }
        Ok((text, gift))
    }
}
pub async fn sign(h: &Client, c: &V, u: &mut V) -> R<V> {
    if s(&c["token"]).is_empty() {
        return Err("缺少 token，请重新登录".into());
    }
    let mut x = Session {
        h,
        c: c.clone(),
        update: u,
        refreshed: false,
        lines: vec![],
    };
    let b = x.community().await;
    let mut fail = b.is_err();
    let community = b.unwrap_or_else(|e| format!("❌ 社区签到失败：{e}"));
    let mut main = None;
    let mut gift = String::new();
    let mut name = String::new();
    match x.cards().await {
        Err(e) => {
            fail = true;
            main = Some(e)
        }
        Ok(cards) => {
            for card in cards {
                let gid = val(&card["gameId"]);
                let game = first(&card, &["gameName", "gameId"]);
                let role = &card["bindRoleInfo"];
                let rid = val(&role["roleId"]);
                if rid.is_empty() {
                    x.lines.push(format!("• {game}：未绑定角色，跳过"));
                    continue;
                }
                let (text, reward) = x.role(&gid, &rid).await.unwrap_or_else(|e| {
                    fail = true;
                    (format!("❌ 签到失败：{e}"), String::new())
                });
                x.lines
                    .push(format!("• {game}（{}）：{text}", s(&role["roleName"])));
                if main.is_none() {
                    main = Some(text);
                    gift = reward;
                    name = val(&role["roleName"])
                }
            }
        }
    }
    fail |= main.is_none();
    let main = main.unwrap_or("未绑定角色".into());
    let warn =
        fail && !community.contains("失败") && (main.contains("成功") || main.contains("已签"));
    x.lines.push(format!("游戏签到：{main}"));
    x.lines.push(format!("社区签到：{community}"));
    let auth_expired = fail
        && (community.contains("凭据已失效")
            || main.contains("凭据已失效")
            || community.contains("code=402")
            || main.contains("code=402")
            || community.contains("code=401")
            || main.contains("code=401"));
    let (status, title) = if auth_expired {
        ("auth-expired", "❌ 登录凭据已失效，请重新登录")
    } else if fail {
        ("failed", "⚠️ 异环签到部分失败")
    } else {
        ("success", "✅ 异环签到完成")
    };
    let mut result = outcome(status, title, x.lines, &gift);
    if warn {
        result["level"] = json!("warn")
    }
    result["roleName"] = json!(name);
    result["userId"] = x.c["uid"].clone();
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vectors() {
        assert_eq!(
            ds(123, "abcdef12"),
            "123,abcdef12,962161cd53aa465b37d0ae6e99c1f43b"
        );
        assert_eq!(
            sign_params(&json!({"z":"b","a":"a"})),
            "4b10aea6da8882be9b0026b8593881fc"
        );
        assert_eq!(encrypt("1234"), "MsojN9nfjZRfVMQdGXpJrw==")
    }
    #[test]
    fn auth_and_rewards() {
        let fp = generate();
        let c = paste(r#"{"accessToken":"demo","uid":7}"#, &fp).unwrap();
        assert_eq!(c["token"], "demo");
        assert_eq!(c["deviceid"], fp["deviceid"]);
        assert_eq!(c["uid"], "7");
        for n in [401, 402] {
            assert!(expired(n, &V::Null));
            assert!(expired(200, &json!({"code":n})))
        }
        for n in [200, 403, 500, 5001, 5052] {
            assert!(!expired(n, &json!({"code":n})))
        }
        assert_eq!(
            reward(
                &json!({"ok":true,"code":0,"data":{"items":[{"title":"果","quantity":3}]}}),
                1
            ),
            "果 ×3"
        );
    }
}
