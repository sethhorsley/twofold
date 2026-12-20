//! The settings window: edit pairs, turn the background service on/off, see each pair's status.
use crate::config::{self, Config, Pair, Status};
use crate::service;
use eframe::egui::{self, Color32, RichText};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

pub fn run() -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([760.0, 520.0]).with_min_inner_size([560.0, 360.0]),
        ..Default::default()
    };
    match eframe::run_native("Twofold", options, Box::new(|_| Ok(Box::new(App::new())))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("twofold: {e}");
            ExitCode::FAILURE
        }
    }
}

struct App {
    cfg: Config,
    saved: Config,
    message: Option<(bool, String)>, // (is_error, text)
    status: Status,
    running: bool,
    refreshed: Instant,
}

impl App {
    fn new() -> Self {
        let (cfg, message) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some((true, format!("Couldn't read the config, showing defaults: {e}")))),
        };
        App { saved: cfg.clone(), cfg, message, status: Status::load(), running: service::running(), refreshed: Instant::now() }
    }

    fn say(&mut self, result: Result<String, String>) {
        self.message = Some(match result {
            Ok(m) => (false, m),
            Err(e) => (true, e),
        });
    }

    fn save(&mut self) {
        let r = self.cfg.save().map(|_| {
            self.saved = self.cfg.clone();
            if self.running {
                "Saved. The background service picks it up within a few seconds.".to_string()
            } else {
                "Saved. Turn on background sync to start syncing.".to_string()
            }
        });
        self.say(r);
    }

    fn toggle_service(&mut self) {
        let r = if self.running {
            service::uninstall().map(|_| "Background sync is off.".to_string())
        } else if self.cfg != self.saved {
            Err("Save your changes first.".into())
        } else {
            service::install().map(|_| "Background sync is on, and starts again when you log in.".to_string())
        };
        self.say(r);
        self.running = service::running();
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Twofold");
            ui.label(RichText::new("two-way folder sync").weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(if self.running { "Turn off" } else { "Turn on" }).clicked() {
                    self.toggle_service();
                }
                let (dot, text) = if self.running {
                    (Color32::from_rgb(80, 180, 90), "Background sync on")
                } else {
                    (Color32::GRAY, "Background sync off")
                };
                ui.label(text);
                ui.label(RichText::new("●").color(dot));
            });
        });
    }

    fn pairs(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        let mut log = None;
        for (i, pair) in self.cfg.pairs.iter_mut().enumerate() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut pair.name).hint_text("Name").desired_width(180.0));
                    ui.checkbox(&mut pair.enabled, "Enabled");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                        if ui.small_button("Log").clicked() {
                            log = Some(pair.name.clone());
                        }
                        status_label(ui, self.status.pairs.get(&pair.name));
                    });
                });
                folder_row(ui, "A", &mut pair.a);
                folder_row(ui, "B", &mut pair.b);
                if let Some(s) = self.status.pairs.get(&pair.name).filter(|s| s.state == "syncing") {
                    if let Some(pct) = s.percent {
                        ui.add(egui::ProgressBar::new(pct as f32 / 100.0).text(&s.message));
                    }
                    if !s.detail.is_empty() {
                        ui.label(RichText::new(&s.detail).weak().small());
                    }
                }
            });
            ui.add_space(6.0);
        }
        if let Some(i) = remove {
            self.cfg.pairs.remove(i);
        }
        if let Some(name) = log {
            let path = config::log_path(&name);
            if path.exists() {
                let _ = Command::new("open").arg(path).spawn();
            } else {
                self.say(Err("No log yet: this pair hasn't synced.".into()));
            }
        }
        if ui.button("+ Add pair").clicked() {
            self.cfg.pairs.push(Pair::new());
        }
        if let Some(s) = self.status.pairs.get("config") {
            ui.colored_label(Color32::from_rgb(220, 90, 70), format!("Background service: {}", s.message));
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.cfg.notify, "Notifications");
            ui.checkbox(&mut self.cfg.menu_bar, "Menu bar icon");
            ui.label("Wait after changes:");
            ui.add(egui::DragValue::new(&mut self.cfg.debounce_secs).range(1..=3600).suffix(" s"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dirty = self.cfg != self.saved;
                if ui.add_enabled(dirty, egui::Button::new("Save")).clicked() {
                    self.save();
                }
                if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                    self.cfg = self.saved.clone();
                    self.message = None;
                }
                if ui.add_enabled(self.running, egui::Button::new("Sync now")).clicked() {
                    let r = config::write_atomic(&config::trigger_path(), &crate::daemon::now())
                        .map(|_| "Syncing every connected pair…".to_string())
                        .map_err(|e| e.to_string());
                    self.say(r);
                }
                if ui.button("Open config").clicked() {
                    let path = config::config_path();
                    if !path.exists() {
                        let _ = Config::default().save();
                    }
                    let _ = Command::new("open").arg("-t").arg(path).spawn();
                }
            });
        });
        if let Some((is_error, text)) = &self.message {
            let color = if *is_error { Color32::from_rgb(220, 90, 70) } else { ui.visuals().weak_text_color() };
            ui.colored_label(color, text);
        }
        ui.add_space(4.0);
    }
}

fn folder_row(ui: &mut egui::Ui, side: &str, path: &mut String) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(side).strong().monospace());
        let choose = ui.button("Choose…");
        ui.add(
            egui::TextEdit::singleline(path)
                .hint_text("/Volumes/Drive/folder")
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY),
        );
        if choose.clicked() {
            let mut dialog = rfd::FileDialog::new();
            if !path.is_empty() {
                dialog = dialog.set_directory(&*path);
            }
            if let Some(p) = dialog.pick_folder() {
                *path = p.to_string_lossy().into_owned();
            }
        }
    });
}

fn status_label(ui: &mut egui::Ui, status: Option<&config::PairStatus>) {
    let Some(s) = status else {
        ui.label(RichText::new("not synced yet").weak());
        return;
    };
    let color = match s.state.as_str() {
        "ok" => Color32::from_rgb(80, 180, 90),
        "syncing" => Color32::from_rgb(80, 140, 230),
        "conflict" => Color32::from_rgb(230, 160, 40),
        "error" => Color32::from_rgb(220, 90, 70),
        _ => ui.visuals().weak_text_color(),
    };
    let time = s.at.get(11..16).unwrap_or(&s.at);
    ui.colored_label(color, format!("{} · {time}", s.message)).on_hover_text(&s.at);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let syncing = self.status.pairs.values().any(|s| s.state == "syncing");
        let every = Duration::from_secs(if syncing { 1 } else { 2 });
        if self.refreshed.elapsed() >= every {
            self.status = Status::load();
            self.running = service::running();
            self.refreshed = Instant::now();
        }
        ui.ctx().request_repaint_after(every);

        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(6.0);
            self.header(ui);
            ui.add_space(6.0);
        });
        egui::Panel::bottom("footer").show(ui, |ui| self.footer(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.cfg.pairs.is_empty() {
                    ui.label("No pairs yet. Add one, choose its two folders, Save, then turn on background sync.");
                    ui.add_space(8.0);
                }
                self.pairs(ui);
            });
        });
    }
}
