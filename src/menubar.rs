//! Menu bar icon for the background service: the icon shows the overall sync state, the menu
//! lists each pair and offers Sync Now / Open Twofold / Open Logs / Turn Off.
use crate::config::{self, Status};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer};
use std::cell::RefCell;
use std::process::Command;

pub struct Ivars {
    item: Retained<NSStatusItem>,
    tick: Box<dyn Fn()>,
    symbol: RefCell<&'static str>,
    info: RefCell<Vec<Retained<NSMenuItem>>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and MenuBar doesn't implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TwofoldMenuBar"]
    #[ivars = Ivars]
    struct MenuBar;

    impl MenuBar {
        #[unsafe(method(tick:))]
        fn tick(&self, _timer: &NSTimer) {
            (self.ivars().tick)();
            self.refresh();
        }

        #[unsafe(method(syncNow:))]
        fn sync_now(&self, _sender: Option<&AnyObject>) {
            let _ = config::write_atomic(&config::trigger_path(), &crate::daemon::now());
        }

        #[unsafe(method(openApp:))]
        fn open_app(&self, _sender: Option<&AnyObject>) {
            open_settings();
        }

        #[unsafe(method(openLogs:))]
        fn open_logs(&self, _sender: Option<&AnyObject>) {
            let _ = Command::new("open").arg(config::log_dir()).spawn();
        }

        #[unsafe(method(turnOff:))]
        fn turn_off(&self, _sender: Option<&AnyObject>) {
            crate::daemon::stop_service();
        }
    }

    unsafe impl NSObjectProtocol for MenuBar {}

    unsafe impl NSApplicationDelegate for MenuBar {
        // Opening Twofold.app while this service runs lands here, since both are the same bundle.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            open_settings();
            false
        }
    }
);

impl MenuBar {
    fn refresh(&self) {
        let status = crate::daemon::status_snapshot();
        let (symbol, headline) = summary(&status);
        let percent = status.pairs.values().filter_map(|s| s.percent).min();
        let headline = match percent {
            Some(p) => format!("{headline} {p}%"),
            None => headline.to_string(),
        };
        let mtm = self.mtm();
        let iv = self.ivars();

        if *iv.symbol.borrow() != symbol {
            if let Some(button) = iv.item.button(mtm) {
                let desc = NSString::from_str("Twofold");
                match NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), Some(&desc)) {
                    Some(img) => {
                        img.setTemplate(true);
                        button.setImage(Some(&img));
                    }
                    None => button.setTitle(&NSString::from_str("⇄")), // symbol missing on this macOS
                }
            }
            *iv.symbol.borrow_mut() = symbol;
        }
        if let Some(button) = iv.item.button(mtm) {
            if iv.symbol.borrow().len() > 0 && button.image().is_some() {
                // percentage next to the icon while copying
                button.setTitle(&NSString::from_str(&percent.map(|p| format!(" {p}%")).unwrap_or_default()));
            }
            button.setToolTip(Some(&NSString::from_str(&format!("Twofold: {headline}"))));
        }

        // info lines: the headline, then per pair its status and (while syncing) what it's doing
        let mut lines = vec![format!("Twofold: {headline}")];
        for (name, s) in &status.pairs {
            let time = s.at.get(11..16).unwrap_or(&s.at);
            lines.push(if s.state == "syncing" { format!("{name}: {}", s.message) } else { format!("{name}: {} · {time}", s.message) });
            if !s.detail.is_empty() {
                lines.push(format!("    {}", shorten(&s.detail, 60)));
            }
        }
        // Same number of lines: retitle them in place, which also updates an open menu.
        // Otherwise build a new menu.
        let mut info = iv.info.borrow_mut();
        if info.len() == lines.len() {
            for (item, line) in info.iter().zip(&lines) {
                item.setTitle(&NSString::from_str(line));
            }
            return;
        }
        let menu = NSMenu::new(mtm);
        info.clear();
        for line in &lines {
            let item = self.menu_item(line, None);
            menu.addItem(&item);
            info.push(item);
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&self.menu_item("Sync Now", Some(sel!(syncNow:))));
        menu.addItem(&self.menu_item("Open Twofold…", Some(sel!(openApp:))));
        menu.addItem(&self.menu_item("Open Logs", Some(sel!(openLogs:))));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&self.menu_item("Turn Off Background Sync", Some(sel!(turnOff:))));
        iv.item.setMenu(Some(&menu));
    }

    /// An item without an action is shown disabled (an info line).
    fn menu_item(&self, title: &str, action: Option<Sel>) -> Retained<NSMenuItem> {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(title),
                action,
                &NSString::from_str(""),
            )
        };
        if action.is_some() {
            unsafe { item.setTarget(Some(self)) };
        }
        item
    }
}

/// The SF Symbol and one-line summary for the menu bar, from every pair's state.
pub fn summary(status: &Status) -> (&'static str, &'static str) {
    let any = |state: &str| status.pairs.values().any(|s| s.state == state);
    if any("syncing") {
        ("arrow.triangle.2.circlepath", "Syncing…")
    } else if any("error") {
        ("exclamationmark.triangle", "Needs attention")
    } else if any("conflict") {
        ("exclamationmark.triangle", "Some files were skipped")
    } else if any("ok") {
        ("checkmark.circle", "In sync")
    } else if status.pairs.is_empty() {
        ("arrow.left.arrow.right.circle", "No pairs set up")
    } else {
        ("arrow.left.arrow.right.circle", "Waiting for folders")
    }
}

/// "Movies/2024/a-very-long-name.mov" -> "Movies/2024/a-ve…ng-name.mov" (keeps both ends).
fn shorten(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let half = (max - 1) / 2;
    format!("{}…{}", chars[..half].iter().collect::<String>(), chars[chars.len() - half..].iter().collect::<String>())
}

/// Bring up the settings window: focus it if it's open, else start it as its own app instance
/// (not our child, so it survives this service restarting).
fn open_settings() {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe_str = exe.to_string_lossy().into_owned();
    // the settings window is this binary run with no arguments
    if let Ok(out) = Command::new("pgrep").args(["-fx", &exe_str]).output() {
        if let Some(pid) = String::from_utf8_lossy(&out.stdout).lines().next() {
            let script = format!("tell application \"System Events\" to set frontmost of (first process whose unix id is {pid}) to true");
            let _ = Command::new("osascript").args(["-e", &script]).spawn();
            return;
        }
    }
    match exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app")) {
        Some(bundle) => drop(Command::new("open").arg("-n").arg(bundle).spawn()),
        None => drop(Command::new(&exe).spawn()), // dev build outside a bundle
    }
}

/// Runs the menu bar on the main thread until the process exits; `tick` runs every second.
pub fn run(tick: Box<dyn Fn()>) -> ! {
    let mtm = MainThreadMarker::new().expect("the menu bar must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    let bar = MenuBar::alloc(mtm).set_ivars(Ivars { item, tick, symbol: RefCell::new(""), info: RefCell::new(vec![]) });
    let bar: Retained<MenuBar> = unsafe { msg_send![super(bar), init] };
    bar.refresh();
    app.setDelegate(Some(ProtocolObject::from_ref(&*bar)));
    // common modes: keep ticking while the menu is open, so its progress lines stay live
    let timer = unsafe { NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(1.0, &bar, sel!(tick:), None, true) };
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    app.run();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::summary;
    use crate::config::{PairStatus, Status};

    fn status(states: &[&str]) -> Status {
        let mut s = Status::default();
        for (i, st) in states.iter().enumerate() {
            s.pairs.insert(format!("p{i}"), PairStatus { state: st.to_string(), ..Default::default() });
        }
        s
    }

    #[test]
    fn shortens_long_paths_in_the_middle() {
        assert_eq!(super::shorten("short", 60), "short");
        let s = super::shorten("Movies/2024/holiday/a-very-long-file-name-here.mov", 21);
        assert_eq!(s, "Movies/202…e-here.mov");
    }

    #[test]
    fn worst_state_wins() {
        assert_eq!(summary(&status(&[])).1, "No pairs set up");
        assert_eq!(summary(&status(&["waiting"])).1, "Waiting for folders");
        assert_eq!(summary(&status(&["waiting", "ok"])).1, "In sync");
        assert_eq!(summary(&status(&["ok", "conflict"])).1, "Some files were skipped");
        assert_eq!(summary(&status(&["conflict", "error"])).1, "Needs attention");
        assert_eq!(summary(&status(&["error", "syncing"])).1, "Syncing…");
    }
}
