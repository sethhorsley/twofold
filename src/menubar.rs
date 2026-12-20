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
use objc2_foundation::{NSObject, NSObjectProtocol, NSString, NSTimer};
use std::cell::RefCell;
use std::process::Command;

pub struct Ivars {
    item: Retained<NSStatusItem>,
    tick: Box<dyn Fn()>,
    shown: RefCell<String>,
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
        let key = format!("{symbol}{headline}{status:?}");
        if *self.ivars().shown.borrow() == key {
            return;
        }
        let mtm = self.mtm();
        if let Some(button) = self.ivars().item.button(mtm) {
            let desc = NSString::from_str(&format!("Twofold: {headline}"));
            match NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), Some(&desc)) {
                Some(img) => {
                    img.setTemplate(true);
                    button.setImage(Some(&img));
                }
                None => button.setTitle(&NSString::from_str("⇄")), // symbol missing on this macOS
            }
            button.setToolTip(Some(&desc));
        }

        let menu = NSMenu::new(mtm);
        menu.addItem(&self.menu_item(&format!("Twofold: {headline}"), None));
        for (name, s) in &status.pairs {
            let time = s.at.get(11..16).unwrap_or(&s.at);
            menu.addItem(&self.menu_item(&format!("{name}: {} · {time}", s.message), None));
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&self.menu_item("Sync Now", Some(sel!(syncNow:))));
        menu.addItem(&self.menu_item("Open Twofold…", Some(sel!(openApp:))));
        menu.addItem(&self.menu_item("Open Logs", Some(sel!(openLogs:))));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&self.menu_item("Turn Off Background Sync", Some(sel!(turnOff:))));
        self.ivars().item.setMenu(Some(&menu));
        *self.ivars().shown.borrow_mut() = key;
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

/// Runs the menu bar on the main thread until the process exits; `tick` runs every 2 seconds.
pub fn run(tick: Box<dyn Fn()>) -> ! {
    let mtm = MainThreadMarker::new().expect("the menu bar must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    let bar = MenuBar::alloc(mtm).set_ivars(Ivars { item, tick, shown: RefCell::new(String::new()) });
    let bar: Retained<MenuBar> = unsafe { msg_send![super(bar), init] };
    bar.refresh();
    app.setDelegate(Some(ProtocolObject::from_ref(&*bar)));
    unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(2.0, &bar, sel!(tick:), None, true);
    }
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
    fn worst_state_wins() {
        assert_eq!(summary(&status(&[])).1, "No pairs set up");
        assert_eq!(summary(&status(&["waiting"])).1, "Waiting for folders");
        assert_eq!(summary(&status(&["waiting", "ok"])).1, "In sync");
        assert_eq!(summary(&status(&["ok", "conflict"])).1, "Some files were skipped");
        assert_eq!(summary(&status(&["conflict", "error"])).1, "Needs attention");
        assert_eq!(summary(&status(&["error", "syncing"])).1, "Syncing…");
    }
}
