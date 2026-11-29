//! The app log: what happened (files opened and saved, exports, messages, errors, and with
//! Verbose on also frame changes, camera moves, key edits and assistant tool calls). Kept in
//! memory for the Log window and the assistant's get_app_log tool, and written to
//! magic-mirror.log in the system temp folder so it can be attached to a bug report.

use std::collections::VecDeque;
use std::io::Write;
use std::time::Instant;

const KEEP: usize = 3000;

pub struct Log {
    lines: VecDeque<String>,
    pub verbose: bool,
    start: Instant,
    file: Option<std::fs::File>,
    pub path: std::path::PathBuf,
}

impl Default for Log {
    fn default() -> Self {
        let path = std::env::temp_dir().join("magic-mirror.log");
        let file = std::fs::File::create(&path).ok();
        let mut log = Log { lines: VecDeque::new(), verbose: false, start: Instant::now(), file, path };
        log.add("app", format!("Magic Mirror {} started", env!("CARGO_PKG_VERSION")));
        log
    }
}

impl Log {
    /// Add a line: `kind` is a short tag (file, export, note, error, camera, frame, key, tool).
    pub fn add(&mut self, kind: &str, text: impl AsRef<str>) {
        let line = format!("{:>9.3}s  {:<7} {}", self.start.elapsed().as_secs_f64(), kind, text.as_ref());
        if let Some(f) = &mut self.file {
            let _ = writeln!(f, "{line}");
        }
        self.lines.push_back(line);
        while self.lines.len() > KEEP {
            self.lines.pop_front();
        }
    }

    /// Only with Verbose on.
    pub fn detail(&mut self, kind: &str, text: impl AsRef<str>) {
        if self.verbose {
            self.add(kind, text);
        }
    }

    /// The last `n` lines.
    pub fn tail(&self, n: usize) -> Vec<&str> {
        let skip = self.lines.len().saturating_sub(n);
        self.lines.iter().skip(skip).map(|s| s.as_str()).collect()
    }
}
