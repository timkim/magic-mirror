//! Is there a newer Magic Mirror? One request to GitHub's releases API in the background at
//! startup; the status bar offers the download when a newer version is out. Nothing is
//! downloaded or installed without the person choosing to.

use serde_json::Value;
use std::sync::{Arc, Mutex};

pub const RELEASES: &str = "https://github.com/timkim/magic-mirror/releases/latest";

/// A newer release: version and its page.
#[derive(Clone)]
pub struct Newer {
    pub version: String,
    pub url: String,
}

fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let mut p = v.trim().trim_start_matches('v').split(['.', '-']).map(|x| x.parse::<u64>().ok());
    Some((p.next()??, p.next().flatten().unwrap_or(0), p.next().flatten().unwrap_or(0)))
}

/// True when `latest` is a higher version than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    matches!((parse(latest), parse(current)), (Some(a), Some(b)) if a > b)
}

pub fn check() -> Arc<Mutex<Option<Newer>>> {
    let out = Arc::new(Mutex::new(None));
    let o = out.clone();
    std::thread::spawn(move || {
        let r = ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .get("https://api.github.com/repos/timkim/magic-mirror/releases/latest")
            .set("User-Agent", concat!("magic-mirror/", env!("CARGO_PKG_VERSION")))
            .set("Accept", "application/vnd.github+json")
            .call();
        let Ok(r) = r else { return };
        let Ok(v) = r.into_json::<Value>() else { return };
        let tag = v["tag_name"].as_str().unwrap_or("");
        if is_newer(tag, env!("CARGO_PKG_VERSION")) {
            *o.lock().unwrap() = Some(Newer { version: tag.trim_start_matches('v').into(), url: v["html_url"].as_str().unwrap_or(RELEASES).into() });
        }
    });
    out
}

/// Open a web page in the default browser.
pub fn open_url(url: &str) {
    #[cfg(windows)]
    let _ = magic_prism::coordinator::quiet_command("explorer").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = magic_prism::coordinator::quiet_command("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = magic_prism::coordinator::quiet_command("xdg-open").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::is_newer("v0.3.0", "0.2.0"));
        assert!(super::is_newer("v0.2.1", "0.2.0"));
        assert!(super::is_newer("1.0", "0.9.9"));
        assert!(!super::is_newer("v0.2.0", "0.2.0"));
        assert!(!super::is_newer("v0.1.9", "0.2.0"));
        assert!(!super::is_newer("nightly", "0.2.0"));
    }
}
