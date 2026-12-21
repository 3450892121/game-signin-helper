use crate::{
    s,
    storage::{hhmm, Store},
    R, V,
};
use serde_json::json;
use std::{io::ErrorKind, time::Duration};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
    RegKey,
};
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "electron.app.游戏社区签到助手";
const GLOBAL: &str = "签到助手-全局";
fn launch() -> R<String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\" --hidden", exe.display()))
}
fn isolated(st: &Store) -> bool {
    st.isolated || cfg!(test)
}
pub fn get(st: &Store) -> R<V> {
    if isolated(st) {
        return Ok(json!({"ok":true,"enabled":st.settings()?["autoStart"],"note":"隔离模式"}));
    }
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN)
        .map_err(|e| e.to_string())?;
    let enabled = match key.get_value::<String, _>(NAME) {
        Ok(cmd) => cmd.eq_ignore_ascii_case(&launch()?),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e.to_string()),
    };
    Ok(json!({"ok":true,"enabled":enabled}))
}
pub fn autostart(st: &Store, enabled: bool, explicit: bool) -> R<()> {
    if isolated(st) || (cfg!(debug_assertions) && !explicit) {
        return Ok(());
    }
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN, KEY_SET_VALUE)
        .map_err(|e| e.to_string())?;
    if enabled {
        key.set_value(NAME, &launch()?).map_err(|e| e.to_string())
    } else {
        match key.delete_value(NAME) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}
fn decode(b: &[u8]) -> String {
    if let Ok(t) = std::str::from_utf8(b) {
        t.trim_start_matches('\u{feff}').to_owned()
    } else {
        encoding_rs::GBK.decode(b).0.into_owned()
    }
}
fn parse(bytes: &[u8]) -> Vec<V> {
    let re = regex::Regex::new(r#"^"([^"]+)","([^"]*)","([^"]*)""#).unwrap();
    decode(bytes)
        .lines()
        .filter_map(|line| {
            let m = re.captures(line.trim())?;
            let name = m[1].trim_start_matches('\\');
            (name.starts_with("签到助手-") && !name.contains(['\\', '/', '*', '?']))
                .then(|| json!({"name":name,"time":&m[2],"status":&m[3]}))
        })
        .collect()
}
async fn execute(st: &Store, args: &[String]) -> R<String> {
    if isolated(st) {
        return Err("隔离模式禁止调用系统任务".into());
    }
    let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or("找不到系统目录")?)
        .join("System32/schtasks.exe");
    let out = tokio::process::Command::new(exe)
        .args(args)
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .output();
    let result = timeout_command(out).await?;
    let text = if result.stderr.is_empty() {
        decode(&result.stdout)
    } else {
        decode(&result.stderr)
    };
    if result.status.success() {
        Ok(text)
    } else {
        Err(text.trim().chars().take(300).collect())
    }
}
async fn timeout_command(
    f: impl std::future::Future<Output = std::io::Result<std::process::Output>>,
) -> R<std::process::Output> {
    tokio::time::timeout(Duration::from_secs(15), f)
        .await
        .map_err(|_| "系统任务调用超时")?
        .map_err(|e| e.to_string())
}
async fn tasks(st: &Store) -> R<Vec<V>> {
    if isolated(st) {
        return Ok(vec![]);
    }
    let list = execute(st, &["/Query", "/FO", "CSV", "/NH"].map(String::from)).await?;
    Ok(parse(list.as_bytes()))
}
pub async fn status(st: &Store) -> R<V> {
    let mut list = tasks(st).await?;
    let c = st.settings()?;
    for t in &mut list {
        t["synced"] = json!(c["useSystemTask"] == true && t["name"] == GLOBAL)
    }
    Ok(json!({"ok":true,"tasks":list}))
}
pub async fn sync(st: &Store, c: &V, dry: bool) -> R<V> {
    let dry = dry || isolated(st);
    let mut commands = vec![];
    let mut results = vec![];
    let mut failed = vec![];
    let active = c["useSystemTask"] == true;
    let mut plans = vec![];
    if !dry {
        for t in tasks(st).await? {
            let name = s(&t["name"]);
            if !active || name != GLOBAL {
                plans.push((
                    "delete",
                    name.to_string(),
                    ["/Delete", "/TN", name, "/F"].map(String::from).to_vec(),
                ))
            }
        }
    }
    if active {
        let time = hhmm(s(&c["defaultTime"])).ok_or("全局时间错误")?;
        plans.push((
            "upsert",
            GLOBAL.to_string(),
            [
                "/Create",
                "/F",
                "/TN",
                GLOBAL,
                "/TR",
                &launch()?,
                "/SC",
                "DAILY",
                "/ST",
                &time,
            ]
            .map(String::from)
            .to_vec(),
        ))
    }
    for (action, name, args) in plans {
        commands.push(format!(
            "schtasks {}",
            args.iter()
                .map(|a| if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                })
                .collect::<Vec<_>>()
                .join(" ")
        ));
        if dry {
            continue;
        }
        let res = execute(st, &args).await;
        let ok = res.is_ok();
        let detail = res.unwrap_or_else(|e| e);
        if !ok {
            failed.push(format!("{name} {detail}"))
        }
        let mut row = json!({"action":action,"name":name,"ok":ok,"code":if ok{0}else{1},"detail":detail.trim().chars().take(300).collect::<String>()});
        if action == "upsert" {
            row["time"] = c["defaultTime"].clone()
        }
        results.push(row)
    }
    let detail = if dry {
        format!("计划执行 {} 条命令", commands.len())
    } else if failed.is_empty() {
        format!("已同步 {} 条任务", results.len())
    } else {
        format!("失败 {} 条：{}", failed.len(), failed.join("；"))
    };
    Ok(
        json!({"ok":failed.is_empty(),"dryRun":dry,"commands":commands,"results":results,"detail":detail}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gbk_and_scope() {
        let csv="\"\\签到助手-全局\",\"明天\",\"就绪\"\r\n\"\\其他任务\",\"\",\"\"\r\n\"\\其他\\签到助手-鸣潮\",\"\",\"\"";
        assert_eq!(
            parse(&encoding_rs::GBK.encode(csv).0),
            vec![json!({"name":GLOBAL,"time":"明天","status":"就绪"})]
        )
    }
    #[tokio::test]
    async fn dry_only() {
        let dir = tempfile::tempdir().unwrap();
        let st = Store::new(dir.path().into(), true).unwrap();
        let r = sync(
            &st,
            &json!({"useSystemTask":true,"defaultTime":"6:00"}),
            false,
        )
        .await
        .unwrap();
        assert_eq!(r["dryRun"], true);
        assert!(s(&r["commands"][0]).contains("--hidden"));
        assert_eq!(r["results"], json!([]));
    }
}
