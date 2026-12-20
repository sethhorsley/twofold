mod config;
mod daemon;
mod gui;
mod menubar;
mod progress;

use std::process::{Command, ExitCode};

const USAGE: &str = "Twofold: two-way folder mirroring (Unison under the hood)

usage:
  twofold            open the app
  twofold status     show each pair's last sync
  twofold sync       sync every connected pair now
  twofold daemon     run the background service (launchd does this)

config: ~/.config/twofold/config.toml   logs: ~/Library/Logs/Twofold/";

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        // Finder used to pass -psn_… to apps it launched
        None => return gui::run(),
        Some(a) if a.starts_with("-psn") => return gui::run(),
        Some("daemon") => daemon::run(),
        Some("sync") => {
            if !service::running() {
                eprintln!("The background service isn't running. Turn it on in the Twofold app first.");
                return ExitCode::FAILURE;
            }
            match config::write_atomic(&config::trigger_path(), &daemon::now()) {
                Ok(()) => println!("Sync requested; follow it in ~/Library/Logs/Twofold/"),
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("status") => {
            let status = config::Status::load();
            if status.pairs.is_empty() {
                println!("No status yet. Is the background service on?");
            }
            for (name, s) in status.pairs {
                if s.state == "syncing" {
                    println!("{name}: {}", s.message);
                    if !s.detail.is_empty() {
                        println!("  {}", s.detail);
                    }
                } else {
                    println!("{name}: {} ({}, {})", s.message, s.state, s.at);
                }
            }
        }
        Some("-h" | "--help" | "help") => println!("{USAGE}"),
        Some(other) => {
            eprintln!("unknown command: {other}\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// The launchd agent that keeps `twofold daemon` running.
pub mod service {
    use super::*;
    use crate::config::{home, log_dir};
    use std::path::PathBuf;

    pub const LABEL: &str = "com.sethhorsley.twofold";

    fn plist_path() -> PathBuf {
        home().join(format!("Library/LaunchAgents/{LABEL}.plist"))
    }

    fn domain() -> String {
        let uid = Command::new("id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        format!("gui/{}", uid.unwrap_or_default())
    }

    pub fn installed() -> bool {
        plist_path().exists()
    }

    pub fn running() -> bool {
        Command::new("launchctl")
            .args(["print", &format!("{}/{LABEL}", domain())])
            .output()
            .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("state = running"))
    }

    pub fn install() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let log = log_dir().join("daemon.log");
        std::fs::create_dir_all(log_dir()).map_err(|e| e.to_string())?;
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>daemon</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#,
            esc(&exe.to_string_lossy()),
            esc(&log.to_string_lossy()),
            esc(&log.to_string_lossy()),
        );
        let _ = uninstall();
        crate::config::write_atomic(&plist_path(), &plist).map_err(|e| e.to_string())?;
        launchctl(&["bootstrap", &domain(), &plist_path().to_string_lossy()])
    }

    /// Removes the plist before booting out: when the service turns itself off, bootout ends
    /// this process, so nothing after it runs.
    pub fn uninstall() -> Result<(), String> {
        match std::fs::remove_file(plist_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
        let _ = launchctl(&["bootout", &format!("{}/{LABEL}", domain())]);
        Ok(())
    }

    fn launchctl(args: &[&str]) -> Result<(), String> {
        let out = Command::new("launchctl").args(args).output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("launchctl {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()))
        }
    }
}
