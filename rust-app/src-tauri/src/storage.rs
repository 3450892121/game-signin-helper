use crate::{dpapi, games, s, val, R, V};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SECRETS: [(&str, &str); 2] = [("email", "pass"), ("qqbot", "appSecret")];
pub const MASK: &str = "********";
pub fn id() -> String {
    hex::encode(rand::random::<[u8; 6]>())
}
pub fn read(path: &Path, empty: V) -> R<V> {
    match fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|_| {
            format!(
                "{} 格式损坏，已保留原文件",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(empty),
        Err(e) => Err(e.to_string()),
    }
}
pub fn write(path: &Path, v: &V) -> R<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(v.to_string().as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(tmp, path)
    })()
    .map_err(|e| format!("写入失败：{e}"))
}
pub fn hhmm(x: &str) -> Option<String> {
    let (a, b) = x.trim().split_once(':')?;
    if a.len() > 2 || b.len() != 2 || !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (a.parse::<u8>().ok()?, b.parse::<u8>().ok()?);
    (h < 24 && m < 60).then(|| format!("{h:02}:{m:02}"))
}
pub fn effective_time_for(a: &V, c: &V) -> String {
    let global = hhmm(s(&c["defaultTime"]));
    let t = [&a["time"], &c["games"][s(&a["game"])]["time"]]
        .iter()
        .find_map(|x| hhmm(s(x)));
    match (t, global) {
        (Some(t), Some(g)) => t.min(g),
        (t, g) => t.or(g).unwrap_or_default(),
    }
}
fn defaults() -> V {
    json!({
        "defaultTime":"06:00","games":{},"autoStart":true,
        "useSystemTask":false,"closeBehavior":"tray",
        "notify":{
            "email":{"smtpHost":"","smtpPort":"","user":"","pass":"","to":""},
            "qqbot":{"appId":"","appSecret":"","openid":""}
        }
    })
}
fn merge(dst: &mut V, src: &V) {
    if let (Some(a), Some(b)) = (dst.as_object_mut(), src.as_object()) {
        a.extend(b.clone())
    }
}
fn clamp(row: &mut V, limit: &str) -> bool {
    if hhmm(s(&row["time"])).is_some_and(|t| t.as_str() > limit) {
        row["time"] = json!(limit);
        true
    } else {
        false
    }
}
pub struct Store {
    pub dir: PathBuf,
    pub isolated: bool,
    lock: Mutex<()>,
}
impl Store {
    pub fn new(dir: PathBuf, isolated: bool) -> R<Self> {
        fs::create_dir_all(dir.join("logs")).map_err(|e| e.to_string())?;
        Ok(Self {
            dir,
            isolated,
            lock: Mutex::new(()),
        })
    }
    fn raw_settings(&self) -> R<V> {
        let raw = read(&self.dir.join("settings.json"), json!({}))?;
        if !raw.is_object() {
            return Err("设置文件不是对象".into());
        }
        let mut c = defaults();
        merge(&mut c, &raw);
        let dt = hhmm(s(&c["defaultTime"])).unwrap_or("06:00".into());
        c["defaultTime"] = json!(dt);
        c["games"] = json!({});
        for g in games::IDS {
            let mut row = json!({"enabled":true,"time":games::profile(g).3});
            merge(&mut row, &raw["games"][g]);
            clamp(&mut row, &dt);
            c["games"][g] = row;
        }
        c["notify"] = defaults()["notify"].take();
        for (k, _) in SECRETS {
            merge(&mut c["notify"][k], &raw["notify"][k])
        }
        Ok(c)
    }
    pub fn settings(&self) -> R<V> {
        let mut c = self.raw_settings()?;
        for (k, f) in SECRETS {
            let v = &mut c["notify"][k][f];
            if v["__enc"] == true {
                *v = json!(dpapi::open(v, &self.dir, self.isolated).unwrap_or_default())
            }
        }
        Ok(c)
    }
    pub fn masked(&self) -> R<V> {
        let mut c = self.raw_settings()?;
        let mut configured = json!({});
        for (k, f) in SECRETS {
            let v = &mut c["notify"][k][f];
            let has = v["__enc"] == true || !s(v).is_empty();
            if has {
                *v = json!(MASK)
            }
            configured[k] = json!(has);
        }
        Ok(
            json!({"ok":true,"settings":c,"notifyConfigured":configured,"encryption":self.encryption()?}),
        )
    }
    pub fn encryption(&self) -> R<V> {
        let plain = self
            .raw_accounts()?
            .iter()
            .any(|a| a["credentials"]["plain"] == true);
        let available = dpapi::seal("probe").is_ok();
        Ok(
            json!({"available":available,"mode":if available{"encrypted"}else{"plain"},"hasPlainFlag":plain}),
        )
    }
    pub fn save_settings(&self, p: &V) -> R<V> {
        if !p.is_object() {
            return Err("参数错误".into());
        }
        let _guard = self.lock.lock().unwrap();
        let mut c = self.raw_settings()?;
        if let Some(x) = p.get("defaultTime") {
            c["defaultTime"] = json!(hhmm(s(x)).ok_or("默认签到时间格式不正确（应为 HH:mm）")?)
        }
        let dt = s(&c["defaultTime"]).to_owned();
        let mut late: Vec<String> = vec![];
        for g in games::IDS {
            let x = &p["games"][g];
            let row = &mut c["games"][g];
            if x["enabled"].is_boolean() {
                row["enabled"] = x["enabled"].clone()
            }
            if let Some(t) = x.get("time") {
                row["time"] = if t == "" {
                    json!("")
                } else {
                    json!(hhmm(s(t)).ok_or("游戏时间格式不正确（应为 HH:mm）")?)
                }
            }
            if let Some(gt) = hhmm(s(&row["time"])) {
                if gt.as_str() > dt.as_str() {
                    late.push(format!("{} {}", games::profile(g).0, gt));
                }
            }
        }
        let list = self.raw_accounts()?;
        for a in &list {
            if let Some(at) = hhmm(s(&a["time"])) {
                if at.as_str() > dt.as_str() {
                    let name = if !s(&a["nickname"]).is_empty() {
                        s(&a["nickname"])
                    } else {
                        s(&a["id"])
                    };
                    late.push(format!("{name} {at}"));
                }
            }
        }
        if !late.is_empty() {
            return Err(format!(
                "全局时间（{dt}）不能早于以下自定义时间，未修改任何配置：{}",
                late.join("、")
            ));
        }
        for k in ["autoStart", "useSystemTask"] {
            if p[k].is_boolean() {
                c[k] = p[k].clone()
            }
        }
        if let Some(x) = p.get("closeBehavior") {
            if x != "tray" && x != "exit" {
                return Err("关闭行为只能选托盘常驻或直接退出".into());
            }
            c["closeBehavior"] = x.clone()
        }
        for (k, f) in SECRETS {
            let inc = &p["notify"][k];
            let row = &mut c["notify"][k];
            if !inc[f].is_null() && inc[f] != MASK {
                row[f] = json!(val(&inc[f]).trim())
            }
            if !s(&row[f]).is_empty() {
                row[f] = dpapi::seal(s(&row[f]))?
            }
            let fields: &[&str] = match k {
                "email" => &["smtpHost", "smtpPort", "user", "to"],
                "qqbot" => &["appId"],
                _ => &[],
            };
            for &field in fields {
                if let Some(v) = inc.get(field) {
                    row[field] = json!(val(v).trim())
                }
            }
        }
        write(&self.dir.join("settings.json"), &c)?;
        Ok(c)
    }
    pub fn bind(&self, cfg: &V, openid: &str) -> R<()> {
        let _g = self.lock.lock().unwrap();
        let q = &self.settings()?["notify"]["qqbot"];
        if q["appId"] != cfg["appId"] || q["appSecret"] != cfg["appSecret"] {
            return Err("配置已变更，请重新绑定".into());
        }
        let mut c = self.raw_settings()?;
        c["notify"]["qqbot"]["openid"] = json!(openid);
        write(&self.dir.join("settings.json"), &c)
    }
    fn raw_accounts(&self) -> R<Vec<V>> {
        let raw = read(&self.dir.join("accounts.json"), json!([]))?;
        let list = raw.as_array().ok_or("账号文件格式错误")?;
        if list.iter().any(|a| !a.is_object()) {
            return Err("账号记录损坏".into());
        }
        Ok(list.clone())
    }
    pub fn accounts(&self) -> R<Vec<V>> {
        Ok(self.decode_accounts(self.raw_accounts()?))
    }
    fn decode_accounts(&self, mut list: Vec<V>) -> Vec<V> {
        for a in &mut list {
            let cred = &mut a["credentials"];
            if cred["__enc"] == true {
                if let Some(v) = dpapi::open(cred, &self.dir, self.isolated)
                    .and_then(|x| serde_json::from_str::<V>(&x).ok())
                    .filter(V::is_object)
                {
                    *cred = v
                } else {
                    *cred = V::Null;
                    a["_decryptFailed"] = json!(true)
                }
            } else if let Some(o) = cred.as_object_mut() {
                o.remove("plain");
            }
        }
        list
    }
    // 同一把锁保护读、改、写。未改动的历史密文原样保留，避免只改时间就重加密。
    pub fn edit<T>(&self, f: impl FnOnce(&mut Vec<V>) -> R<T>) -> R<T> {
        let _g = self.lock.lock().unwrap();
        let raw = self.raw_accounts()?;
        let old = self.decode_accounts(raw.clone());
        let mut list = old.clone();
        let out = f(&mut list)?;
        for a in &mut list {
            let idx = old.iter().position(|x| x["id"] == a["id"]);
            if a["_decryptFailed"] == true {
                let i = idx.ok_or("无法保留旧密文")?;
                a["credentials"] = raw[i]["credentials"].clone();
                a.as_object_mut().unwrap().remove("_decryptFailed");
            } else if a["credentials"].is_object() {
                if let Some(i) = idx.filter(|&i| {
                    raw[i]["credentials"]["__enc"] == true
                        && old[i]["credentials"] == a["credentials"]
                }) {
                    a["credentials"] = raw[i]["credentials"].clone();
                } else {
                    a["credentials"] = dpapi::seal(&a["credentials"].to_string())?
                }
            }
        }
        if list != raw {
            write(&self.dir.join("accounts.json"), &json!(list))?;
        }
        Ok(out)
    }
    pub fn fingerprint(&self) -> R<V> {
        let _g = self.lock.lock().unwrap();
        let fp = |c: &V| {
            ["deviceid", "openudid", "vendorid"]
                .iter()
                .all(|&k| !s(&c[k]).is_empty())
        };
        for a in self.accounts()? {
            let c = &a["credentials"];
            if a["game"] == "tajiduo" && fp(c) {
                return Ok(
                    json!({"deviceid":c["deviceid"],"openudid":c["openudid"],"vendorid":c["vendorid"]}),
                );
            }
        }
        let path = self.dir.join("fingerprints.json");
        let mut all = read(&path, json!({}))?;
        if !all.is_object() {
            return Err("指纹文件格式错误".into());
        }
        if !fp(&all["tajiduo"]) {
            all["tajiduo"] = games::tajiduo::generate();
            write(&path, &all)?
        }
        Ok(all["tajiduo"].clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let st = Store::new(d.path().into(), true).unwrap();
        (d, st)
    }
    #[test]
    fn masks_and_clamps() {
        let (_d, st) = fixture();
        st.save_settings(&json!({"defaultTime":"08:00"})).unwrap();
        st.edit(|a| {
            a.push(json!({"id":"a","game":"kuro","time":"08:00","credentials":{"x":"sample"}}));
            Ok(())
        })
        .unwrap();
        // 全局时间早于已有账号/游戏自定义时间时必须直接拒绝，绝不静默覆盖原时间
        assert!(st
            .save_settings(&json!({"defaultTime":"05:30","games":{"kuro":{"time":"06:30"}}}))
            .is_err());
        assert_eq!(st.accounts().unwrap()[0]["time"], "08:00");
        assert_eq!(st.settings().unwrap()["defaultTime"], "08:00");
        // 先调早账号时间后，才允许保存更早的全局时间与通知配置
        st.edit(|a| {
            a[0]["time"] = json!("05:30");
            Ok(())
        })
        .unwrap();
        st.save_settings(
            &json!({"defaultTime":"06:00","games":{"kuro":{"time":"05:50"}},"notify":{"email":{"pass":"demo"}}}),
        )
        .unwrap();
        assert_eq!(st.accounts().unwrap()[0]["time"], "05:30");
        assert_eq!(st.settings().unwrap()["games"]["kuro"]["time"], "05:50");
        assert_eq!(
            st.masked().unwrap()["settings"]["notify"]["email"]["pass"],
            MASK
        );
        for p in [json!(MASK), V::Null] {
            st.save_settings(&json!({"notify":{"email":{"pass":p}}}))
                .unwrap();
            assert_eq!(st.settings().unwrap()["notify"]["email"]["pass"], "demo")
        }
        assert!(!fs::read_to_string(st.dir.join("settings.json"))
            .unwrap()
            .contains("\"demo\""));
        st.save_settings(&json!({"notify":{"email":{"pass":""}}}))
            .unwrap();
        assert_eq!(st.settings().unwrap()["notify"]["email"]["pass"], "");
        assert!(st.save_settings(&json!({"defaultTime":"24:00"})).is_err());
    }
    #[test]
    fn preserve_unreadable() {
        let (_d, st) = fixture();
        let path = st.dir.join("accounts.json");
        write(
            &path,
            &json!([{"id":"x","credentials":{"__enc":true,"v":"broken"}}]),
        )
        .unwrap();
        st.edit(|a| {
            assert_eq!(a[0]["_decryptFailed"], true);
            a[0]["enabled"] = json!(false);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            read(&path, V::Null).unwrap()[0]["credentials"]["v"],
            "broken"
        );
        fs::write(&path, "{").unwrap();
        assert!(st.edit(|_| Ok(())).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "{");
    }
    #[test]
    fn all_notification_fields() {
        let (_d, st) = fixture();
        for (key, field) in SECRETS {
            let set = |value: V| {
                let mut patch = json!({});
                patch["notify"][key][field] = value;
                st.save_settings(&patch).unwrap()
            };
            let c = set(json!("example"));
            assert_eq!(c["notify"][key][field]["__enc"], true);
            let masked = st.masked().unwrap();
            assert_eq!(masked["notifyConfigured"][key], true);
            assert_eq!(masked["settings"]["notify"][key][field], MASK);
            for keep in [V::Null, json!(MASK)] {
                assert_eq!(set(keep)["notify"][key][field], c["notify"][key][field]);
            }
            set(json!(" updated "));
            assert_eq!(st.settings().unwrap()["notify"][key][field], "updated");
            set(json!(""));
            assert_eq!(st.masked().unwrap()["notifyConfigured"][key], false);
        }
    }
    #[test]
    fn unchanged_ciphertext_and_atomic_replace() {
        let (_d, st) = fixture();
        let path = st.dir.join("accounts.json");
        let enc = dpapi::seal(r#"{"token":"sample"}"#).unwrap();
        write(&path, &json!([{"id":"x","credentials":enc}])).unwrap();
        st.edit(|l| {
            l[0]["enabled"] = json!(false);
            Ok(())
        })
        .unwrap();
        assert_eq!(read(&path, V::Null).unwrap()[0]["credentials"], enc);
        assert!(!path.with_extension("json.tmp").exists());
        assert!(st
            .edit::<()>(|l| {
                l.clear();
                Err("模拟失败".into())
            })
            .is_err());
        assert_eq!(st.accounts().unwrap().len(), 1);
    }
    #[test]
    fn reuse() {
        let (_d, st) = fixture();
        let a = st.fingerprint().unwrap();
        assert_eq!(st.fingerprint().unwrap(), a);
        st.edit(|l|{l.push(json!({"game":"tajiduo","credentials":{"deviceid":"d","openudid":"o","vendorid":"v"}}));Ok(())}).unwrap();
        assert_eq!(st.fingerprint().unwrap()["deviceid"], "d");
    }
}
