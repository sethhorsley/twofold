//! Turns Unison's text-UI output into a progress summary while a sync runs.
//!
//! stderr carries the phases ("Looking for changes", "Reconciling changes", "Propagating
//! updates") and one "[BGN] Copying <path> from …" line per item. stdout carries a spinner with
//! the path being scanned ("/ Movies/a.mov") and, while copying, a progress line rewritten in
//! place with \r: " 42%  12/303  (500 MiB of 1.17 GiB)   275 MiB/s    00:00:03 ETA".

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// One line for the status: "Scanning…", "Comparing…", "42% · 500 MiB of 1.17 GiB · 3 min left"
    pub summary: String,
    pub percent: Option<u8>,
    /// What it's doing right now: "Movies/a.mov" while scanning, "Copying Movies/a.mov" after.
    pub detail: String,
}

impl Progress {
    pub fn new() -> Self {
        Progress { summary: "Starting…".into(), percent: None, detail: String::new() }
    }

    pub fn stderr_line(&mut self, line: &str) {
        let line = line.trim();
        match line {
            "Looking for changes" => self.phase("Scanning for changes…"),
            "Reconciling changes" => self.phase("Comparing changes…"),
            "Propagating updates" => self.phase("Copying…"),
            _ => {
                if let Some(rest) = line.strip_prefix("[BGN] ") {
                    // "Copying a/b.txt from /root/A to /root/B" -> "Copying a/b.txt"
                    self.detail = rest.split(" from /").next().unwrap_or(rest).to_string();
                }
            }
        }
    }

    pub fn stdout_segment(&mut self, seg: &str) {
        let seg = seg.trim_end();
        if let Some(copying) = parse_progress_line(seg) {
            self.summary = copying.0;
            self.percent = Some(copying.1);
        } else if let Some(path) = ["/ ", "| ", "\\ ", "- "].iter().find_map(|p| seg.strip_prefix(p)) {
            if self.percent.is_none() {
                self.detail = path.trim().to_string();
            }
        }
    }

    fn phase(&mut self, summary: &str) {
        self.summary = summary.into();
        self.percent = None;
        self.detail.clear();
    }
}

/// " 42%  12/303  (500 MiB of 1.17 GiB)   275 MiB/s    00:00:03 ETA"
///   -> ("42% · 500 MiB of 1.17 GiB · under a minute left", 42)
fn parse_progress_line(seg: &str) -> Option<(String, u8)> {
    let seg = seg.trim();
    if !seg.ends_with("ETA") {
        return None;
    }
    let percent: u8 = seg.split('%').next()?.trim().parse().ok()?;
    let mut parts = vec![format!("{percent}%")];
    if let (Some(a), Some(b)) = (seg.find('('), seg.find(')')) {
        parts.push(seg[a + 1..b].to_string());
    }
    let eta = seg.split_whitespace().rev().nth(1)?; // "00:00:03"
    if percent < 100 {
        parts.push(time_left(eta)?);
    }
    Some((parts.join(" · "), percent))
}

fn time_left(hms: &str) -> Option<String> {
    let n: Vec<u64> = hms.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let secs = match n[..] {
        [h, m, s] => h * 3600 + m * 60 + s,
        [m, s] => m * 60 + s,
        _ => return None,
    };
    Some(match secs {
        0..60 => "under a minute left".into(),
        60..3600 => format!("{} min left", secs.div_ceil(60)),
        _ => format!("{} h {} min left", secs / 3600, (secs % 3600) / 60),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_real_unison_run() {
        let mut p = Progress::new();
        p.stderr_line("Unison 2.54.0 (ocaml 5.5.0): Contacting server...");
        p.stderr_line("Looking for changes");
        assert_eq!(p.summary, "Scanning for changes…");
        p.stdout_segment("/ Movies/big2.bin");
        assert_eq!(p.detail, "Movies/big2.bin");
        p.stderr_line("Reconciling changes");
        assert_eq!((p.summary.as_str(), p.detail.as_str()), ("Comparing changes…", ""));
        p.stdout_segment("file     ---->            big1.bin  ");
        p.stderr_line("Propagating updates");
        p.stderr_line("[BGN] Copying Movies/big 1.bin from /Volumes/BK to /Volumes/BK1 - manual");
        assert_eq!(p.detail, "Copying Movies/big 1.bin");
        p.stdout_segment("  4%  0/303  (52.5 MiB of 1.17 GiB)    40 MiB/s    00:03:10 ETA");
        assert_eq!(p.summary, "4% · 52.5 MiB of 1.17 GiB · 4 min left");
        assert_eq!(p.percent, Some(4));
        p.stdout_segment(" 99%  300/303  (1.17 GiB of 1.17 GiB)   275 MiB/s    02:00:30 ETA");
        assert_eq!(p.summary, "99% · 1.17 GiB of 1.17 GiB · 2 h 0 min left");
        p.stdout_segment("100%  303/303  (1.17 GiB of 1.17 GiB)  00:00:00 ETA");
        assert_eq!((p.summary.as_str(), p.percent), ("100% · 1.17 GiB of 1.17 GiB", Some(100)));
        p.stderr_line("[BGN] Deleting old.txt from /Volumes/BK1 - manual");
        assert_eq!(p.detail, "Deleting old.txt");
    }

    #[test]
    fn short_eta() {
        assert_eq!(time_left("00:59").as_deref(), Some("under a minute left"));
        assert_eq!(time_left("01:01").as_deref(), Some("2 min left"));
        assert_eq!(time_left("junk"), None);
    }
}
