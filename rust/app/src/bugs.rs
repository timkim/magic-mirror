//! Bug reports: one Markdown file per report (what happened, what was expected, the steps, the
//! app's state and the recent log, plus a picture of the view), in a folder that keeps them
//! between runs, and an index listing them all as a checklist. Written from the Log window's
//! Report a bug, or by the assistant's report_bug tool, so a report carries the app's own record
//! of what happened rather than someone's account of it.

use serde_json::Value;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Where reports go: %APPDATA%\Magic Mirror\bugs on Windows, else ~/.local/share/magic-mirror/bugs.
pub fn dir() -> PathBuf {
    if let Ok(a) = std::env::var("APPDATA") {
        return PathBuf::from(a).join("Magic Mirror").join("bugs");
    }
    let base = std::env::var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local").join("share"));
    base.join("magic-mirror").join("bugs")
}

#[derive(Default, Clone)]
pub struct Report {
    pub title: String,
    pub happened: String,
    pub expected: String,
    pub steps: Vec<String>,
    /// Anything else: for the assistant, its reading of the state and log (marked as such).
    pub notes: String,
    /// Who filed it: "user" (Log window) or "assistant".
    pub by: String,
}

/// UTC date and time from the system clock, as (YYYY-MM-DD, HHMMSS).
fn now() -> (String, String) {
    let s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (format!("{y:04}-{m:02}-{d:02}"), format!("{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60))
}

fn slug(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).take(8).collect::<Vec<_>>().join("-");
    if s.is_empty() {
        "bug".into()
    } else {
        s
    }
}

/// Write a report with the app `state` and `log` lines (and `png`, a picture of the view), and
/// add it to the index. Returns the report's path.
pub fn write(r: &Report, state: &Value, log: &[&str], png: Option<Vec<u8>>) -> Result<PathBuf, String> {
    let dir = dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    let (date, time) = now();
    let stem = format!("{date}_{time}_{}", slug(&r.title));
    let version = state["version"].as_str().unwrap_or(env!("CARGO_PKG_VERSION"));
    let mut md = format!("# {}\n\n", if r.title.trim().is_empty() { "Untitled bug" } else { r.title.trim() });
    md += &format!("- Filed: {date} {}:{}:{} UTC by {}\n", &time[..2], &time[2..4], &time[4..], if r.by.is_empty() { "user" } else { &r.by });
    md += &format!("- Version: {version}\n- GPU: {}\n- File: {}\n- Status: open\n\n", state["gpu"].as_str().unwrap_or("?"), state["file"].as_str().unwrap_or("(none)"));
    md += &format!("## What happened\n\n{}\n\n", if r.happened.trim().is_empty() { "(not given)" } else { r.happened.trim() });
    md += &format!("## Expected\n\n{}\n\n", if r.expected.trim().is_empty() { "(not given)" } else { r.expected.trim() });
    md += "## Steps\n\n";
    if r.steps.iter().all(|s| s.trim().is_empty()) {
        md += "(not given)\n\n";
    } else {
        for (i, s) in r.steps.iter().filter(|s| !s.trim().is_empty()).enumerate() {
            md += &format!("{}. {}\n", i + 1, s.trim());
        }
        md += "\n";
    }
    if !r.notes.trim().is_empty() {
        md += &format!("## Notes\n\n{}\n\n", r.notes.trim());
    }
    if let Some(png) = png {
        let p = dir.join(format!("{stem}.png"));
        if std::fs::write(&p, png).is_ok() {
            md += &format!("## View\n\n![The view when filed]({stem}.png)\n\n");
        }
    }
    md += &format!("## App state\n\n```json\n{}\n```\n\n", serde_json::to_string_pretty(state).unwrap_or_default());
    md += &format!("## Log (last {} lines)\n\n```\n{}\n```\n", log.len(), log.join("\n"));
    let path = dir.join(format!("{stem}.md"));
    std::fs::write(&path, md).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
    // The index: one checklist line per report, newest last; tick it off when fixed.
    let index = dir.join("index.md");
    let mut text = std::fs::read_to_string(&index).unwrap_or_else(|_| "# Magic Mirror bug reports\n\nTick a report off when it's fixed.\n\n".into());
    text += &format!("- [ ] {date} v{version} {}: [{}]({stem}.md)\n", if r.by == "assistant" { "(assistant)" } else { "(user)" }, r.title.trim().replace(['[', ']'], ""));
    std::fs::write(&index, text).map_err(|e| format!("Couldn't update {}: {e}", index.display()))?;
    Ok(path)
}

/// The index of reports (empty text when there are none yet).
pub fn index() -> String {
    std::fs::read_to_string(dir().join("index.md")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs_and_dates() {
        assert_eq!(super::slug("Camera keys don't follow!"), "camera-keys-don-t-follow");
        let (d, t) = super::now();
        assert_eq!(d.len(), 10);
        assert_eq!(t.len(), 6);
    }
}
