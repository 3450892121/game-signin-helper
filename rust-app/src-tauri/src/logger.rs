use crate::{arr, iso, redact::redact, s, storage, R, V};
use chrono::{Local, NaiveDate};
use serde_json::json;
use std::{collections::VecDeque, fs, io::Write, path::PathBuf, sync::Mutex};
pub fn today() -> String {
    Local::now().format("%F").to_string()
}
pub struct Logger {
    dir: PathBuf,
    ring: Mutex<VecDeque<V>>,
}
impl Logger {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            ring: Mutex::new(VecDeque::new()),
        }
    }
    fn rotate(&self) {
        let file = self.dir.join("signin.log");
        if fs::metadata(&file).is_ok_and(|m| m.len() > 2 * 1024 * 1024) {
            let day = today();
            let mut dest = self.dir.join(format!("signin-{day}.log"));
            let mut n = 1;
            while dest.exists() {
                dest = self.dir.join(format!("signin-{day}-{n}.log"));
                n += 1
            }
            let _ = fs::rename(file, dest);
        }
    }
    pub fn retain(&self, days: i64) {
        let cutoff = Local::now() - chrono::Duration::days(days.max(1));
        let pat=regex::Regex::new(r"^(?:([0-9]{4}-[0-9]{2}-[0-9]{2})\.json|signin-([0-9]{4}-[0-9]{2}-[0-9]{2})(?:-[0-9]+)?\.log)$").unwrap();
        if let Ok(files) = fs::read_dir(&self.dir) {
            for item in files.flatten() {
                let name = item.file_name();
                let name = name.to_string_lossy();
                let date = pat.captures(&name).and_then(|m| {
                    NaiveDate::parse_from_str(m.get(1).or(m.get(2))?.as_str(), "%F").ok()
                });
                let old_tmp = name.ends_with(".tmp")
                    && item
                        .metadata()
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t < std::time::SystemTime::from(cutoff));
                if date.is_some_and(|d| d < cutoff.date_naive()) || old_tmp {
                    let _ = fs::remove_file(item.path());
                }
            }
        }
        self.rotate()
    }
    pub fn log(&self, text: &str) -> V {
        let msg = redact(text);
        let v = json!({"msg":msg,"time":iso()});
        let mut ring = self.ring.lock().unwrap();
        if ring.len() == 500 {
            ring.pop_front();
        }
        ring.push_back(v.clone());
        self.rotate();
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("signin.log"))
        {
            let _ = writeln!(f, "[{}] {msg}", Local::now().format("%Y/%m/%d %T"));
        }
        v
    }
    pub fn recent(&self, n: usize) -> Vec<V> {
        let ring = self.ring.lock().unwrap();
        ring.iter()
            .skip(ring.len().saturating_sub(n))
            .cloned()
            .collect()
    }
    pub fn results(&self, date: &str) -> R<V> {
        if date.len() != 10 || NaiveDate::parse_from_str(date, "%F").is_err() {
            return Err("日期格式不正确".into());
        }
        let v = storage::read(&self.dir.join(format!("{date}.json")), json!({}))?;
        if !v.is_object() {
            return Err("签到记录损坏，原文件已保留".into());
        }
        Ok(v)
    }
    pub fn record(&self, day: &str, g: &str, row: V) -> R<()> {
        let mut v = self.results(day)?;
        if v.get(g).is_none() {
            v[g] = json!([])
        }
        v[g].as_array_mut().ok_or("签到记录格式错误")?.push(row);
        storage::write(&self.dir.join(format!("{day}.json")), &v)
    }
    #[cfg(test)]
    pub fn month_results(&self, year: i32, month: u32) -> R<V> {
        self.month_results_for(year, month, &std::collections::HashMap::new())
    }
    pub fn month_results_for(
        &self,
        year: i32,
        month: u32,
        active_by_game: &std::collections::HashMap<String, Vec<String>>,
    ) -> R<V> {
        if !(1970..=2100).contains(&year) || !(1..=12).contains(&month) {
            return Err("参数错误".into());
        }
        let today_str = today();
        let mut games = json!({});
        for d in 1..=31 {
            let Some(day) = NaiveDate::from_ymd_opt(year, month, d) else {
                break;
            };
            let date = day.to_string();
            if let Ok(V::Object(map)) = self.results(&date) {
                for (g, l) in map {
                    if !arr(&l).is_empty() {
                        let active = if date == today_str {
                            active_by_game
                                .get(&g)
                                .filter(|ids| !ids.is_empty())
                                .map(Vec::as_slice)
                        } else {
                            None
                        };
                        let mut summary = summarize_day_for(arr(&l), active);
                        summary["hasData"] = json!(true);
                        games[g][&date] = summary
                    }
                }
            }
        }
        Ok(json!({"ok":true,"year":year,"month":month,"games":games}))
    }
}
/// 按每个账号当天「最新一条结果」汇总日历状态（保留磁盘全部历史明细不删）：
/// - 当传入 active_ids（用于「今天」且存在当前启用账号）时，仅统计这些仍存活的启用账号，
///   已删除/已停用的测试账号历史失败记录保留在明细中，不再把今日日历格拖红；
/// - 某活跃账号早上成功、下午最新签到失败 → 日历格诚实变红；修好后最新签到成功 → 日历格变绿。
pub fn summarize_day_for(list: &[V], active_ids: Option<&[String]>) -> V {
    let mut rewards = vec![];
    let ids: Vec<String> = if let Some(active) = active_ids.filter(|x| !x.is_empty()) {
        active.to_vec()
    } else {
        let mut seen = vec![];
        for a in list.iter().filter(|x| x.is_object()) {
            let id = s(&a["accountId"]).to_owned();
            if !seen.contains(&id) {
                seen.push(id);
            }
        }
        seen
    };
    let mut ok = 0;
    for id in &ids {
        let recs: Vec<&V> = list
            .iter()
            .filter(|r| r.is_object() && s(&r["accountId"]) == id.as_str())
            .collect();
        let Some(last) = recs.last() else {
            continue;
        };
        if last["ok"] == true {
            ok += 1;
            let gift = s(&last["reward"]);
            if !gift.is_empty() && !rewards.contains(&gift) {
                rewards.push(gift);
            } else {
                for r in recs.iter().rev() {
                    if r["ok"] == true {
                        let g = s(&r["reward"]);
                        if !g.is_empty() && !rewards.contains(&g) {
                            rewards.push(g);
                            break;
                        }
                    }
                }
            }
        }
    }
    let total = ids.len();
    json!({"status":if total>0&&ok==total{"ok"}else{"fail"},"ok":ok,"total":total,"fail":total-ok,"rewards":rewards})
}
#[cfg(test)]
pub fn summarize_day(list: &[V]) -> V {
    summarize_day_for(list, None)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar() {
        let dir = tempfile::tempdir().unwrap();
        let l = Logger::new(dir.path().into());
        for (id, ok) in [("x", false), ("x", true), ("y", false), ("x", true)] {
            l.record(
                "2024-02-29",
                "kuro",
                json!({"accountId":id,"ok":ok,"reward":"星"}),
            )
            .unwrap()
        }
        assert_eq!(
            l.month_results(2024, 2).unwrap()["games"]["kuro"]["2024-02-29"],
            json!({"hasData":true,"status":"fail","total":2,"ok":1,"fail":1,"rewards":["星"]})
        );
        // 最新一次失败不能被早先成功掩盖（诚实变红）
        assert_eq!(
            summarize_day(&[
                json!({"accountId":"a","ok":true,"reward":"星"}),
                json!({"accountId":"a","ok":false,"reward":""})
            ])["status"],
            "fail"
        );
        // 再次修好并最新成功 -> 立刻变绿；且已删除的旧测试账号 y 不拖红今日状态
        let active = vec!["x".to_string()];
        let recs = [
            json!({"accountId":"x","ok":false,"reward":""}),
            json!({"accountId":"y","ok":false,"reward":""}),
            json!({"accountId":"x","ok":true,"reward":"星"}),
        ];
        assert_eq!(summarize_day_for(&recs, Some(&active))["status"], "ok");
        assert_eq!(summarize_day(&[])["status"], "fail");
        assert!(l.results("../outside").is_err());
    }
    #[test]
    fn rotation_and_retention() {
        let dir = tempfile::tempdir().unwrap();
        let l = Logger::new(dir.path().into());
        let path = dir.path().join("signin.log");
        fs::File::create(&path).unwrap().set_len(2097153).unwrap();
        for i in 0..501 {
            l.log(&format!("line {i} ?token=abc"));
        }
        assert_eq!(l.recent(999).len(), 500);
        assert!(!fs::read_to_string(&path).unwrap().contains("abc"));
        assert!(dir.path().join(format!("signin-{}.log", today())).exists());
        let old = dir.path().join("2000-01-01.json");
        fs::write(&old, "{}").unwrap();
        l.retain(365);
        assert!(!old.exists());
    }
}
