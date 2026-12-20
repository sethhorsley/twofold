//! The background service (`twofold daemon`, run by launchd). One thread per enabled pair:
//! wait until both folders exist, sync, then watch both with FSEvents and sync again after a
//! quiet period. Reloads itself when the config file or its own binary changes.
use crate::config::{self, Config, Pair, PairStatus, Status, DEFAULT_IGNORES};
use crate::progress::Progress;
use notify::{RecursiveMode, Watcher};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const POLL: Duration = Duration::from_secs(5);

/// Syncs hold a read lock; a reload takes the write lock, so it waits for running syncs to
/// finish and stops new ones from starting before it replaces the process.
static GATE: RwLock<()> = RwLock::new(());
static STATUS: Mutex<Status> = Mutex::new(Status { pairs: std::collections::BTreeMap::new() });

pub fn run() -> ! {
    let exe = std::env::current_exe().expect("current_exe");
    let watched = [config::config_path(), exe.clone()];
    let stamps = |paths: &[PathBuf]| paths.iter().map(|p| mtime(p)).collect::<Vec<_>>();
    let started = stamps(&watched);

    let menu_bar = match Config::load().and_then(|c| c.validate().map(|_| c)) {
        Ok(cfg) => {
            let debounce = Duration::from_secs(cfg.debounce_secs.max(1));
            let pairs: Vec<Pair> = cfg.pairs.into_iter().filter(|p| p.enabled).collect();
            eprintln!("{} twofold daemon: {} pair(s)", now(), pairs.len());
            STATUS.lock().unwrap().save(); // clears pairs left over from an older config
            for p in pairs {
                set_status(&p.name, "waiting", "Waiting for both folders");
                let notify = cfg.notify;
                thread::spawn(move || pair_loop(p, notify, debounce));
            }
            cfg.menu_bar
        }
        Err(e) => {
            eprintln!("{} twofold daemon: config error, waiting for a fix: {e}", now());
            set_status("config", "error", &e);
            true
        }
    };

    let reload = move || {
        if stamps(&watched) != started {
            let _quiesce = GATE.write().unwrap();
            eprintln!("{} twofold daemon: config or binary changed, reloading", now());
            let err = Command::new(&exe).arg("daemon").exec();
            eprintln!("twofold daemon: reload failed: {err}");
            std::process::exit(1);
        }
    };
    if menu_bar {
        crate::menubar::run(Box::new(reload));
    }
    loop {
        thread::sleep(POLL);
        reload();
    }
}

pub fn status_snapshot() -> Status {
    STATUS.lock().unwrap().clone()
}

/// Turn off background sync from inside the service: wait for running syncs, then remove the
/// launchd agent (which ends this process).
pub fn stop_service() {
    thread::spawn(|| {
        let _quiesce = GATE.write().unwrap();
        if let Err(e) = crate::service::uninstall() {
            eprintln!("twofold daemon: can't turn off: {e}");
        }
    });
}

fn pair_loop(p: Pair, notify: bool, debounce: Duration) {
    loop {
        while !both(&p) {
            thread::sleep(POLL);
        }

        // watch before the first sync, so changes made while it runs aren't missed
        let (tx, rx) = mpsc::channel();
        let mut watcher = match notify::recommended_watcher(tx) {
            Ok(w) => w,
            Err(e) => return set_status(&p.name, "error", &format!("Can't watch folders: {e}")),
        };
        if let Err(e) = [&p.a, &p.b].iter().try_for_each(|r| watcher.watch(Path::new(r), RecursiveMode::Recursive)) {
            set_status(&p.name, "error", &format!("Can't watch folders: {e}"));
            thread::sleep(Duration::from_secs(60));
            continue;
        }

        let mut last_trigger = mtime(&config::trigger_path());
        sync(&p, "folders connected", notify);
        let mut dirty_since = changed_during_sync(&rx);
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Ok(ev)) if ev.paths.iter().any(|p| relevant(p)) => dirty_since = Some(Instant::now()),
                Err(RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
            if !both(&p) {
                set_status(&p.name, "waiting", "Waiting for both folders");
                break;
            }
            let trigger = mtime(&config::trigger_path());
            let manual = trigger != last_trigger;
            last_trigger = trigger;
            // dirty_since moves forward on every event, so a long copy finishes before we sync.
            // ponytail: a folder that never goes quiet never syncs; add a max-wait if that bites
            if manual || dirty_since.is_some_and(|t| t.elapsed() >= debounce) {
                sync(&p, if manual { "sync requested" } else { "files changed" }, notify);
                dirty_since = changed_during_sync(&rx);
            }
        }
    }
}

/// Events that arrived while a sync ran are either our own copying or new changes; we can't
/// tell them apart, so any relevant one schedules another sync (a no-op if they were ours).
/// ponytail: one extra rescan after each sync that changed something; skip paths named in
/// unison's log if rescans get slow
fn changed_during_sync(rx: &mpsc::Receiver<notify::Result<notify::Event>>) -> Option<Instant> {
    let mut changed = false;
    while let Ok(ev) = rx.try_recv() {
        changed |= ev.is_ok_and(|ev| ev.paths.iter().any(|p| relevant(p)));
    }
    changed.then(Instant::now)
}

fn both(p: &Pair) -> bool {
    Path::new(&p.a).is_dir() && Path::new(&p.b).is_dir()
}

/// False for macOS bookkeeping files and Unison's own temp files, which change on their own.
pub fn relevant(path: &Path) -> bool {
    !path.components().any(|c| {
        let c = c.as_os_str().to_string_lossy();
        c.starts_with("._")
            || c.starts_with(".unison.")
            || matches!(
                c.as_ref(),
                ".DS_Store" | ".Spotlight-V100" | ".fseventsd" | ".Trashes" | ".TemporaryItems" | ".DocumentRevisions-V100"
            )
    })
}

fn sync(p: &Pair, why: &str, notify: bool) {
    let _gate = GATE.read().unwrap();
    let log = config::log_path(&p.name);
    let _ = std::fs::create_dir_all(config::log_dir());
    append(&log, &format!("=== {} sync start ({why})\n", now()));
    set_status(&p.name, "syncing", &format!("Syncing ({why})"));
    if notify {
        notify_user(&p.name, &format!("Syncing ({why})…"));
    }

    let mut cmd = Command::new(unison_bin());
    cmd.arg(&p.a)
        .arg(&p.b)
        .args(["-batch", "-auto", "-times", "-rsrc", "false", "-ui", "text", "-logfile"])
        .arg(&log)
        .env("UNISON", config::support_dir().join("unison"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for pattern in DEFAULT_IGNORES.iter().map(|s| s.to_string()).chain(p.ignore.iter().cloned()) {
        cmd.arg("-ignore").arg(pattern);
    }
    let code = match cmd.spawn() {
        Ok(mut child) => {
            // keep the Mac awake for as long as this unison runs
            let _ = Command::new("caffeinate").args(["-i", "-w", &child.id().to_string()]).spawn();
            let live = Arc::new(Mutex::new(Progress::new()));
            let readers = read_output(&mut child, &live, log.clone());
            let mut shown = Progress::default();
            let code = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break status.code(),
                    Ok(None) => {}
                    Err(_) => break None,
                }
                let now_progress = live.lock().unwrap().clone();
                if now_progress != shown {
                    set_progress(&p.name, &now_progress);
                    shown = now_progress;
                }
                thread::sleep(Duration::from_millis(500));
            };
            readers.into_iter().for_each(|r| drop(r.join()));
            code
        }
        Err(e) => {
            append(&log, &format!("can't start unison ({}): {e}\n", unison_bin().display()));
            None
        }
    };
    let (state, msg) = match code {
        Some(0) => ("ok", "In sync"),
        Some(1) => ("conflict", "Synced, but some conflicting files were skipped (see log)"),
        _ => ("error", "Sync failed (see log)"),
    };
    append(&log, &format!("=== {} {msg}\n", now()));
    set_status(&p.name, state, msg);
    if notify {
        notify_user(&p.name, msg);
    }
}

/// The unison shipped inside Twofold.app (next to this binary), else one on PATH (dev builds).
pub fn unison_bin() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("unison")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("unison"))
}

fn set_status(name: &str, state: &str, message: &str) {
    let mut s = STATUS.lock().unwrap();
    s.pairs.insert(name.into(), PairStatus { state: state.into(), message: message.into(), at: now(), ..Default::default() });
    s.save();
}

fn set_progress(name: &str, progress: &Progress) {
    let mut s = STATUS.lock().unwrap();
    let entry = s.pairs.entry(name.into()).or_default();
    entry.state = "syncing".into();
    entry.message = progress.summary.clone();
    entry.percent = progress.percent;
    entry.detail = progress.detail.clone();
    s.save();
}

/// Feed unison's stdout (split on \r too: the progress line is rewritten in place) and stderr
/// into `live`. stderr lines also go to the log, except the per-item lines unison's own
/// logfile already has.
fn read_output(child: &mut std::process::Child, live: &Arc<Mutex<Progress>>, log: PathBuf) -> Vec<thread::JoinHandle<()>> {
    let mut handles = vec![];
    if let Some(mut out) = child.stdout.take() {
        let live = live.clone();
        handles.push(thread::spawn(move || {
            let (mut buf, mut seg) = ([0u8; 8192], Vec::new());
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for &b in &buf[..n] {
                    if b == b'\r' || b == b'\n' {
                        live.lock().unwrap().stdout_segment(&String::from_utf8_lossy(&seg));
                        seg.clear();
                    } else {
                        seg.push(b);
                    }
                }
            }
        }));
    }
    if let Some(err) = child.stderr.take() {
        let live = live.clone();
        handles.push(thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                live.lock().unwrap().stderr_line(&line);
                if !line.starts_with("[BGN]") && !line.starts_with("[END]") {
                    append(&log, &format!("{line}\n"));
                }
            }
        }));
    }
    handles
}

fn notify_user(pair: &str, body: &str) {
    // text goes in as argv, so quotes in folder names can't break the script
    let _ = Command::new("osascript")
        .args(["-e", "on run argv", "-e"])
        .arg("display notification (item 2 of argv) with title \"Twofold\" subtitle (item 1 of argv)")
        .args(["-e", "end run", pair, body])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn append(path: &Path, line: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    File::open(path).and_then(|f| f.metadata()).and_then(|m| m.modified()).ok()
}

pub fn now() -> String {
    chrono::Local::now().format("%F %T").to_string()
}

#[cfg(test)]
mod tests {
    use super::relevant;
    use std::path::Path;

    #[test]
    fn ignores_bookkeeping_files() {
        assert!(relevant(Path::new("/Volumes/BK/Movies/a.mov")));
        assert!(relevant(Path::new("/Volumes/BK/.config/x"))); // other dotfiles still count
        assert!(!relevant(Path::new("/Volumes/BK/Movies/.DS_Store")));
        assert!(!relevant(Path::new("/Volumes/BK/.Spotlight-V100/Store-V2/x")));
        assert!(!relevant(Path::new("/Volumes/BK/Movies/._a.mov")));
        assert!(!relevant(Path::new("/Volumes/BK/Movies/.unison.a.mov.123.unison.tmp")));
    }
}
