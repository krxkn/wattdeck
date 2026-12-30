mod hw;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use hw::{HwSnapshot, TabletState};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
enum BiosAttr {
    FlipBoot,
    ChargeInBattery,
    FoolProofFnCtrl,
}

impl BiosAttr {
    fn label(self) -> &'static str {
        match self {
            BiosAttr::FlipBoot => "Flip to Boot",
            BiosAttr::ChargeInBattery => "USB Charge on Battery",
            BiosAttr::FoolProofFnCtrl => "Foolproof Fn Ctrl",
        }
    }
}

enum WorkerMsg {
    ActionDone { ok: bool, message: String },
    RulesDone { ok: bool, message: String },
    BiosAttrState(BiosAttr, Result<bool, String>),
    FirmwareResult(String),
}

struct WattDeckApp {
    snap: HwSnapshot,
    last_refresh: Instant,
    threshold_draft: u8,
    threshold_dirty: bool,
    flip_boot_cached: Option<bool>,
    charge_in_battery_cached: Option<bool>,
    foolproof_fn_cached: Option<bool>,
    bios_busy: bool,
    rules_busy: bool,
    status_msg: Option<(bool, String, Instant)>,
    firmware_output: Option<String>,
    firmware_loading: bool,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

const BG: Color32 = Color32::from_rgb(18, 19, 23);
const CARD: Color32 = Color32::from_rgb(28, 30, 36);
const CARD_BORDER: Color32 = Color32::from_rgb(46, 50, 60);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 239, 244);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 156, 170);
const ACCENT: Color32 = Color32::from_rgb(56, 189, 178); // Cool teal
const ACCENT_DIM: Color32 = Color32::from_rgb(35, 92, 92);
const ERR_COLOR: Color32 = Color32::from_rgb(235, 111, 120);

impl WattDeckApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.window_fill = CARD;
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(42, 46, 56);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(42, 46, 56);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(56, 62, 75);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        visuals.widgets.active.bg_fill = ACCENT_DIM;
        visuals.widgets.active.corner_radius = CornerRadius::same(8);
        visuals.selection.bg_fill = ACCENT_DIM;
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        cc.egui_ctx.set_visuals(visuals);

        let snap = hw::collect_snapshot();
        let threshold_draft = snap.battery.threshold_pct.unwrap_or(80);
        let flip_boot_cached = snap.flip_boot_on;
        let charge_in_battery_cached = snap.charge_in_battery_on;
        let foolproof_fn_cached = snap.foolproof_fn_on;
        let (tx, rx) = mpsc::channel();
        Self {
            snap,
            last_refresh: Instant::now(),
            threshold_draft,
            threshold_dirty: false,
            flip_boot_cached,
            charge_in_battery_cached,
            foolproof_fn_cached,
            bios_busy: false,
            rules_busy: false,
            status_msg: None,
            firmware_output: None,
            firmware_loading: false,
            tx,
            rx,
        }
    }

    fn refresh(&mut self) {
        self.snap = hw::collect_snapshot();
        if self.snap.flip_boot_on.is_some() {
            self.flip_boot_cached = self.snap.flip_boot_on;
        }
        if self.snap.charge_in_battery_on.is_some() {
            self.charge_in_battery_cached = self.snap.charge_in_battery_on;
        }
        if self.snap.foolproof_fn_on.is_some() {
            self.foolproof_fn_cached = self.snap.foolproof_fn_on;
        }
        if !self.threshold_dirty {
            if let Some(t) = self.snap.battery.threshold_pct {
                self.threshold_draft = t;
            }
        }
        self.last_refresh = Instant::now();
    }

    fn run_write<F>(&self, ctx: &egui::Context, label: String, f: F)
    where
        F: FnOnce() -> Result<(), String> + Send + 'static,
    {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let msg = match f() {
                Ok(()) => WorkerMsg::ActionDone {
                    ok: true,
                    message: label,
                },
                Err(e) => WorkerMsg::ActionDone {
                    ok: false,
                    message: e,
                },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn bios_path(&self, attr: BiosAttr) -> Option<std::path::PathBuf> {
        match attr {
            BiosAttr::FlipBoot => self.snap.flip_boot_path.clone(),
            BiosAttr::ChargeInBattery => self.snap.charge_in_battery_path.clone(),
            BiosAttr::FoolProofFnCtrl => self.snap.foolproof_fn_path.clone(),
        }
    }

    fn run_bios_read(&mut self, ctx: &egui::Context, attr: BiosAttr) {
        let Some(path) = self.bios_path(attr) else {
            return;
        };
        if self.bios_busy {
            return;
        }
        self.bios_busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = hw::read_privileged(&path).map(|s| {
                let low = s.to_lowercase();
                low == "enable" || low == "enabled" || low == "1"
            });
            let _ = tx.send(WorkerMsg::BiosAttrState(attr, res));
            ctx.request_repaint();
        });
    }

    fn run_bios_set(&mut self, ctx: &egui::Context, attr: BiosAttr, enable: bool) {
        let Some(path) = self.bios_path(attr) else {
            return;
        };
        if self.bios_busy {
            return;
        }
        self.bios_busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let value = if enable { "Enable" } else { "Disable" };
        std::thread::spawn(move || {
            let res = hw::write_sysfs(&path, value).map(|_| enable);
            let _ = tx.send(WorkerMsg::BiosAttrState(attr, res));
            ctx.request_repaint();
        });
    }

    fn run_rules_install(&mut self, ctx: &egui::Context) {
        if self.rules_busy {
            return;
        }
        self.rules_busy = true;
        let group = self.snap.admin_group.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let msg = match hw::install_udev_rules(&group) {
                Ok(()) => WorkerMsg::RulesDone {
                    ok: true,
                    message: format!("Passwordless access enabled for group '{group}'"),
                },
                Err(e) => WorkerMsg::RulesDone { ok: false, message: e },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn run_rules_remove(&mut self, ctx: &egui::Context) {
        if self.rules_busy {
            return;
        }
        self.rules_busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let msg = match hw::remove_udev_rules() {
                Ok(()) => WorkerMsg::RulesDone {
                    ok: true,
                    message: "Passwordless access rules removed".to_string(),
                },
                Err(e) => WorkerMsg::RulesDone { ok: false, message: e },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn run_fw_check(&mut self, ctx: &egui::Context) {
        if self.firmware_loading {
            return;
        }
        self.firmware_loading = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let out = hw::check_firmware_updates();
            let _ = tx.send(WorkerMsg::FirmwareResult(out));
            ctx.request_repaint();
        });
    }
}

fn card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(6.0);
    ui.label(
        RichText::new(title.to_uppercase())
            .size(11.0)
            .strong()
            .color(TEXT_MUTED),
    );
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired = Vec2::new(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let how_on = ui.ctx().animate_bool_responsive(resp.id, *on);
    let bg = if *on {
        ACCENT
    } else {
        Color32::from_rgb(62, 67, 79)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(11), bg);
    let radius = 8.0;
    let cx = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), how_on);
    ui.painter()
        .circle_filled(egui::pos2(cx, rect.center().y), radius, Color32::WHITE);
    resp
}

fn toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    value: Option<bool>,
) -> Option<bool> {
    let enabled = value.is_some();
    let mut result = None;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(14.0).color(if enabled {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                }));
                let sub = if enabled { subtitle } else { "Not supported on this laptop" };
                ui.label(RichText::new(sub).size(11.5).color(TEXT_MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut state = value.unwrap_or(false);
                if toggle_switch(ui, &mut state).changed() {
                    result = Some(state);
                }
            });
        });
    });
    result
}

fn row_divider(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    let rect = ui.available_rect_before_wrap();
    let y = rect.top();
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        Stroke::new(1.0_f32, Color32::from_rgb(38, 41, 50)),
    );
    ui.add_space(6.0);
}

fn pretty_label(s: &str) -> String {
    match s {
        "low-power" => "Quiet".to_string(),
        "balanced" => "Balanced".to_string(),
        "balanced-performance" => "Bal-Perf".to_string(),
        "performance" => "Performance".to_string(),
        "balance_power" => "Bal-Power".to_string(),
        "balance_performance" => "Bal-Perf".to_string(),
        "power" => "Power Saver".to_string(),
        "Fast" => "Rapid Charge".to_string(),
        "Long_Life" => "Long Life".to_string(),
        other => other.replace('_', " "),
    }
}

fn pill_selector(
    ui: &mut egui::Ui,
    choices: &[String],
    active: Option<&str>,
) -> Option<String> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        for choice in choices {
            let is_active = active == Some(choice.as_str());
            let btn = egui::Button::new(
                RichText::new(pretty_label(choice))
                    .size(12.5)
                    .color(if is_active {
                        Color32::from_rgb(14, 24, 24)
                    } else {
                        TEXT_PRIMARY
                    }),
            )
            .fill(if is_active {
                ACCENT
            } else {
                Color32::from_rgb(44, 48, 58)
            })
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(64.0, 26.0));
            if ui.add(btn).clicked() && !is_active {
                picked = Some(choice.clone());
            }
        }
    });
    picked
}

impl eframe::App for WattDeckApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::ActionDone { ok, message } => {
                    self.status_msg = Some((ok, message, Instant::now()));
                    self.refresh();
                }
                WorkerMsg::RulesDone { ok, message } => {
                    self.rules_busy = false;
                    self.status_msg = Some((ok, message, Instant::now()));
                    self.refresh();
                }
                WorkerMsg::BiosAttrState(attr, res) => {
                    self.bios_busy = false;
                    match res {
                        Ok(on) => {
                            match attr {
                                BiosAttr::FlipBoot => self.flip_boot_cached = Some(on),
                                BiosAttr::ChargeInBattery => {
                                    self.charge_in_battery_cached = Some(on)
                                }
                                BiosAttr::FoolProofFnCtrl => self.foolproof_fn_cached = Some(on),
                            }
                            let label = format!(
                                "{}: {}",
                                attr.label(),
                                if on { "Enabled" } else { "Disabled" }
                            );
                            self.status_msg = Some((true, label, Instant::now()));
                        }
                        Err(e) => {
                            self.status_msg = Some((false, e, Instant::now()));
                        }
                    }
                }
                WorkerMsg::FirmwareResult(out) => {
                    self.firmware_loading = false;
                    self.firmware_output = Some(out);
                }
            }
        }

        if self.last_refresh.elapsed() >= Duration::from_secs(3) {
            self.refresh();
        }
        if let Some((_, _, at)) = &self.status_msg {
            if at.elapsed() >= Duration::from_secs(4) {
                self.status_msg = None;
            }
        }
        ctx.request_repaint_after(Duration::from_secs(3));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(16, 14)))
            .show(ctx, |ui| {
                // Header
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("WattDeck")
                                .size(20.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(&self.snap.model)
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Refresh").size(12.5))
                                    .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.refresh();
                        }
                    });
                });

                ui.add_space(10.0);

                // Quick telemetry strip
                egui::Frame::new()
                    .fill(Color32::from_rgb(24, 26, 32))
                    .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 18.0;
                            if let Some(cap) = self.snap.battery.capacity {
                                let status = self.snap.battery.status.as_deref().unwrap_or("");
                                ui.label(
                                    RichText::new(format!("Battery {cap}%  {status}"))
                                        .size(12.5)
                                        .color(TEXT_PRIMARY),
                                );
                            }
                            if let Some(w) = self.snap.battery.power_watts {
                                ui.label(
                                    RichText::new(format!("{w:.1} W"))
                                        .size(12.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                            if let Some(t) = self.snap.cpu_temp_c {
                                ui.label(
                                    RichText::new(format!("CPU {t:.0}°C"))
                                        .size(12.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                            if let Some(h) = self.snap.battery.health_pct {
                                ui.label(
                                    RichText::new(format!("Health {h:.0}%"))
                                        .size(12.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                            if let Some(c) = self.snap.battery.cycle_count {
                                ui.label(
                                    RichText::new(format!("{c} cycles"))
                                        .size(12.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                        });
                    });

                egui::ScrollArea::vertical().show(ui, |ui| {
                    // Battery card
                    card(ui, "Battery & Charging", |ui| {
                        let mut any = false;
                        if let Some(path) = self.snap.battery.conservation_path.clone() {
                            any = true;
                            if let Some(next) = toggle_row(
                                ui,
                                "Conservation Mode",
                                "Cap charging around 80% to preserve battery lifespan",
                                self.snap.battery.conservation_on,
                            ) {
                                let label = if next {
                                    "Conservation Mode enabled"
                                } else {
                                    "Conservation Mode disabled"
                                }
                                .to_string();
                                self.run_write(ctx, label, move || {
                                    hw::write_sysfs(&path, if next { "1" } else { "0" })
                                });
                            }
                        }

                        if let Some(path) = self.snap.battery.threshold_path.clone() {
                            if any {
                                row_divider(ui);
                            }
                            any = true;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Charge Limit")
                                        .size(14.0)
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("Apply").clicked() {
                                            let val = self.threshold_draft;
                                            self.threshold_dirty = false;
                                            self.run_write(
                                                ctx,
                                                format!("Charge limit set to {val}%"),
                                                move || hw::write_sysfs(&path, &val.to_string()),
                                            );
                                        }
                                        let mut v = self.threshold_draft as f32;
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut v, 20.0..=100.0)
                                                    .suffix("%")
                                                    .step_by(5.0),
                                            )
                                            .changed()
                                        {
                                            self.threshold_draft = v.round() as u8;
                                            self.threshold_dirty = true;
                                        }
                                    },
                                );
                            });
                        }

                        if let Some(path) = self.snap.battery.charge_types_path.clone() {
                            if !self.snap.battery.charge_type_choices.is_empty() {
                                if any {
                                    row_divider(ui);
                                }
                                any = true;
                                ui.label(
                                    RichText::new("Charge Mode")
                                        .size(14.0)
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(4.0);
                                if let Some(choice) = pill_selector(
                                    ui,
                                    &self.snap.battery.charge_type_choices,
                                    self.snap.battery.charge_type_active.as_deref(),
                                ) {
                                    let label = format!("Charge mode: {}", pretty_label(&choice));
                                    self.run_write(ctx, label, move || {
                                        hw::write_sysfs(&path, &choice)
                                    });
                                }
                                let has_fast = self
                                    .snap
                                    .battery
                                    .charge_type_choices
                                    .iter()
                                    .any(|c| c.eq_ignore_ascii_case("fast"));
                                ui.add_space(2.0);
                                let hint = if has_fast {
                                    "Rapid Charge and Long Life are mutually exclusive on firmware."
                                } else {
                                    "Rapid Charge (Fast) is not advertised by this kernel/EC in charge_types."
                                };
                                ui.label(RichText::new(hint).size(11.0).color(TEXT_MUTED));
                            }
                        }

                        if !any {
                            ui.label(
                                RichText::new("No battery charge controls exposed on this laptop.")
                                    .size(12.5)
                                    .color(TEXT_MUTED),
                            );
                        }
                    });

                    // Performance & Thermal card
                    card(ui, "Performance & Thermal", |ui| {
                        if let Some(path) = self.snap.profile_path.clone() {
                            ui.label(
                                RichText::new("Thermal Profile")
                                    .size(14.0)
                                    .color(TEXT_PRIMARY),
                            );
                            ui.add_space(4.0);
                            if let Some(choice) = pill_selector(
                                ui,
                                &self.snap.profile_choices,
                                self.snap.profile_active.as_deref(),
                            ) {
                                let label = format!("Profile: {}", pretty_label(&choice));
                                self.run_write(ctx, label, move || hw::write_sysfs(&path, &choice));
                            }
                            row_divider(ui);
                        }

                        if let Some(next) = toggle_row(
                            ui,
                            "CPU Turbo Boost",
                            "Higher peak clocks at the cost of heat and battery",
                            self.snap.boost.enabled,
                        ) {
                            if let Some(path) = self.snap.boost.path.clone() {
                                let val = if self.snap.boost.inverted {
                                    if next { "0" } else { "1" }
                                } else if next {
                                    "1"
                                } else {
                                    "0"
                                };
                                let label = if next {
                                    "CPU Turbo Boost enabled"
                                } else {
                                    "CPU Turbo Boost disabled"
                                }
                                .to_string();
                                self.run_write(ctx, label, move || hw::write_sysfs(&path, val));
                            }
                        }

                        if !self.snap.epp_choices.is_empty() && !self.snap.epp_paths.is_empty() {
                            row_divider(ui);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Energy Performance Preference")
                                        .size(14.0)
                                        .color(TEXT_PRIMARY),
                                );
                                if let Some(ref gov) = self.snap.scaling_governor {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!("governor: {gov}"))
                                                    .size(11.0)
                                                    .color(TEXT_MUTED),
                                            );
                                        },
                                    );
                                }
                            });
                            ui.add_space(4.0);
                            if let Some(choice) = pill_selector(
                                ui,
                                &self.snap.epp_choices,
                                self.snap.epp_active.as_deref(),
                            ) {
                                let paths = self.snap.epp_paths.clone();
                                let label = format!("EPP: {}", pretty_label(&choice));
                                self.run_write(ctx, label, move || {
                                    hw::write_sysfs_batch(&paths, &choice)
                                });
                            }
                            if self.snap.epp_choices.len() == 1
                                && self.snap.epp_choices[0] == "performance"
                                && self.snap.scaling_governor.as_deref() == Some("performance")
                            {
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(
                                        "Kernel locks EPP to Performance while Thermal Profile is Performance. Switch to Balanced or Quiet to unlock all modes.",
                                    )
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                                );
                            }
                        }
                    });

                    // Hardware switches card
                    card(ui, "Hardware", |ui| {
                        if let Some(path) = self.snap.kbd_path.clone() {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Keyboard Backlight")
                                        .size(14.0)
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let choices: Vec<String> = (0..=self.snap.kbd_max)
                                            .rev()
                                            .map(|i| {
                                                if i == 0 {
                                                    "Off".to_string()
                                                } else if i == self.snap.kbd_max && i > 1 {
                                                    "High".to_string()
                                                } else if i == 1 && self.snap.kbd_max == 2 {
                                                    "Low".to_string()
                                                } else {
                                                    i.to_string()
                                                }
                                            })
                                            .collect();
                                        let active_idx = self.snap.kbd_level.unwrap_or(0);
                                        for (rev_i, label) in choices.iter().enumerate() {
                                            let lvl = self.snap.kbd_max - rev_i as u8;
                                            let active = active_idx == lvl;
                                            let btn = egui::Button::new(
                                                RichText::new(label).size(12.0).color(if active {
                                                    Color32::from_rgb(14, 24, 24)
                                                } else {
                                                    TEXT_PRIMARY
                                                }),
                                            )
                                            .fill(if active {
                                                ACCENT
                                            } else {
                                                Color32::from_rgb(44, 48, 58)
                                            })
                                            .min_size(Vec2::new(44.0, 24.0));
                                            if ui.add(btn).clicked() && !active {
                                                let p = path.clone();
                                                self.run_write(
                                                    ctx,
                                                    format!("Keyboard backlight: {label}"),
                                                    move || hw::write_sysfs(&p, &lvl.to_string()),
                                                );
                                            }
                                        }
                                    },
                                );
                            });
                            row_divider(ui);
                        }

                        if let Some(next) = toggle_row(
                            ui,
                            "Fn-Lock",
                            "Use F1–F12 keys directly without holding Fn",
                            self.snap.fn_lock_on,
                        ) {
                            if let Some(path) = self.snap.fn_lock_path.clone() {
                                let label = if next {
                                    "Fn-Lock enabled"
                                } else {
                                    "Fn-Lock disabled"
                                }
                                .to_string();
                                self.run_write(ctx, label, move || {
                                    hw::write_sysfs(&path, if next { "1" } else { "0" })
                                });
                            }
                        }

                        row_divider(ui);
                        if let Some(next) = toggle_row(
                            ui,
                            "Always-On USB Charging",
                            "Keep USB charging active while suspended or off",
                            self.snap.usb_charge_on,
                        ) {
                            if let Some(path) = self.snap.usb_charge_path.clone() {
                                let label = if next {
                                    "Always-On USB enabled"
                                } else {
                                    "Always-On USB disabled"
                                }
                                .to_string();
                                self.run_write(ctx, label, move || {
                                    hw::write_sysfs(&path, if next { "1" } else { "0" })
                                });
                            }
                        }

                        if self.snap.charge_in_battery_path.is_some() {
                            row_divider(ui);
                            let current = self
                                .charge_in_battery_cached
                                .or(self.snap.charge_in_battery_on);
                            let desc = "Allow Always-On USB charging while on battery";
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(BiosAttr::ChargeInBattery.label())
                                            .size(14.0)
                                            .color(TEXT_PRIMARY),
                                    );
                                    let sub = match current {
                                        Some(true) => format!("{desc}: Enabled"),
                                        Some(false) => format!("{desc}: Disabled"),
                                        None if self.snap.charge_in_battery_readable => {
                                            desc.to_string()
                                        }
                                        None => format!("{desc} (admin needed)"),
                                    };
                                    ui.label(RichText::new(sub).size(11.5).color(TEXT_MUTED));
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add_enabled_ui(!self.bios_busy, |ui| {
                                            if let Some(on) = current {
                                                let mut state = on;
                                                if toggle_switch(ui, &mut state).changed() {
                                                    self.run_bios_set(
                                                        ctx,
                                                        BiosAttr::ChargeInBattery,
                                                        state,
                                                    );
                                                }
                                            } else {
                                                if ui.button("Off").clicked() {
                                                    self.run_bios_set(
                                                        ctx,
                                                        BiosAttr::ChargeInBattery,
                                                        false,
                                                    );
                                                }
                                                if ui.button("On").clicked() {
                                                    self.run_bios_set(
                                                        ctx,
                                                        BiosAttr::ChargeInBattery,
                                                        true,
                                                    );
                                                }
                                                if ui.button("Read").clicked() {
                                                    self.run_bios_read(
                                                        ctx,
                                                        BiosAttr::ChargeInBattery,
                                                    );
                                                }
                                            }
                                        });
                                    },
                                );
                            });
                        }

                        row_divider(ui);
                        if let Some(next) = toggle_row(
                            ui,
                            "Camera Hardware Power",
                            "Enable or cut power to the built-in webcam",
                            self.snap.camera_on,
                        ) {
                            if let Some(path) = self.snap.camera_path.clone() {
                                let label = if next {
                                    "Camera powered on"
                                } else {
                                    "Camera powered off"
                                }
                                .to_string();
                                self.run_write(ctx, label, move || {
                                    hw::write_sysfs(&path, if next { "1" } else { "0" })
                                });
                            }
                        }

                        row_divider(ui);
                        if let Some(next) = toggle_row(
                            ui,
                            "Disable Built-in Touchpad",
                            "Disable touchpad at the kernel input level (all desktops)",
                            self.snap.touchpad_disabled,
                        ) {
                            let paths = self.snap.touchpad_inhibit_paths.clone();
                            let label = if next {
                                "Touchpad disabled"
                            } else {
                                "Touchpad enabled"
                            }
                            .to_string();
                            self.run_write(ctx, label, move || {
                                hw::write_sysfs_batch(&paths, if next { "1" } else { "0" })
                            });
                        }

                        let bios_rows: Vec<(BiosAttr, &str, bool, Option<bool>, bool)> = vec![
                            (
                                BiosAttr::FlipBoot,
                                "Auto power on when opening lid",
                                self.snap.flip_boot_path.is_some(),
                                self.flip_boot_cached.or(self.snap.flip_boot_on),
                                self.snap.flip_boot_readable,
                            ),
                            (
                                BiosAttr::FoolProofFnCtrl,
                                "Prevent accidental Fn/Ctrl combos on Lenovo keyboards",
                                self.snap.foolproof_fn_path.is_some(),
                                self.foolproof_fn_cached.or(self.snap.foolproof_fn_on),
                                self.snap.foolproof_fn_readable,
                            ),
                        ];

                        for (attr, desc, exists, current, readable) in bios_rows {
                            if !exists {
                                continue;
                            }
                            row_divider(ui);
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(attr.label()).size(14.0).color(TEXT_PRIMARY),
                                    );
                                    let sub = match current {
                                        Some(true) => format!("{desc}: Enabled"),
                                        Some(false) => format!("{desc}: Disabled"),
                                        None if readable => desc.to_string(),
                                        None => format!("{desc} (admin needed)"),
                                    };
                                    ui.label(RichText::new(sub).size(11.5).color(TEXT_MUTED));
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add_enabled_ui(!self.bios_busy, |ui| {
                                            if let Some(on) = current {
                                                let mut state = on;
                                                if toggle_switch(ui, &mut state).changed() {
                                                    self.run_bios_set(ctx, attr, state);
                                                }
                                            } else {
                                                if ui.button("Off").clicked() {
                                                    self.run_bios_set(ctx, attr, false);
                                                }
                                                if ui.button("On").clicked() {
                                                    self.run_bios_set(ctx, attr, true);
                                                }
                                                if ui.button("Read").clicked() {
                                                    self.run_bios_read(ctx, attr);
                                                }
                                            }
                                        });
                                    },
                                );
                            });
                        }

                        if self.snap.tablet_switch.is_some() {
                            row_divider(ui);
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("2-in-1 Hinge Sensor")
                                            .size(14.0)
                                            .color(TEXT_PRIMARY),
                                    );
                                    let state_text = match self.snap.tablet_state {
                                        Some(TabletState::Laptop) => "Detected — Laptop Mode",
                                        Some(TabletState::Tablet) => "Detected — Tablet Mode",
                                        Some(TabletState::PermissionDenied) => {
                                            "Detected — needs udev/input group for live state"
                                        }
                                        None => "Detected",
                                    };
                                    ui.label(
                                        RichText::new(state_text).size(11.5).color(TEXT_MUTED),
                                    );
                                });
                            });
                        }
                    });

                    // System card
                    card(ui, "System", |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Passwordless Access")
                                        .size(14.0)
                                        .color(TEXT_PRIMARY),
                                );
                                let sub = if self.snap.is_nixos {
                                    "NixOS detected — add udev rules declaratively in your Nix config"
                                        .to_string()
                                } else if self.snap.rules_installed {
                                    format!(
                                        "Enabled for group '{}' (no prompts needed)",
                                        self.snap.admin_group
                                    )
                                } else {
                                    format!(
                                        "Install udev rules for group '{}' (one-time admin prompt)",
                                        self.snap.admin_group
                                    )
                                };
                                ui.label(RichText::new(sub).size(11.5).color(TEXT_MUTED));
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let can_click = !self.rules_busy && !self.snap.is_nixos;
                                    if self.snap.rules_installed {
                                        if ui
                                            .add_enabled(can_click, egui::Button::new("Remove"))
                                            .clicked()
                                        {
                                            self.run_rules_remove(ctx);
                                        }
                                    } else {
                                        let label = if self.rules_busy {
                                            "Applying…"
                                        } else {
                                            "Enable"
                                        };
                                        if ui
                                            .add_enabled(can_click, egui::Button::new(label))
                                            .clicked()
                                        {
                                            self.run_rules_install(ctx);
                                        }
                                    }
                                },
                            );
                        });
                        row_divider(ui);

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Firmware Updates")
                                        .size(14.0)
                                        .color(TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new(if self.snap.has_fwupdmgr {
                                        "Check LVFS via fwupdmgr for BIOS and device updates"
                                    } else {
                                        "fwupdmgr is not installed on this system"
                                    })
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let label = if self.firmware_loading {
                                        "Checking…"
                                    } else {
                                        "Check"
                                    };
                                    if ui
                                        .add_enabled(
                                            self.snap.has_fwupdmgr && !self.firmware_loading,
                                            egui::Button::new(label),
                                        )
                                        .clicked()
                                    {
                                        self.run_fw_check(ctx);
                                    }
                                },
                            );
                        });
                    });

                    if let Some((ok, ref msg, _)) = self.status_msg {
                        ui.add_space(10.0);
                        egui::Frame::new()
                            .fill(if ok {
                                Color32::from_rgb(24, 52, 50)
                            } else {
                                Color32::from_rgb(56, 26, 30)
                            })
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(msg)
                                        .size(12.5)
                                        .color(if ok { ACCENT } else { ERR_COLOR }),
                                );
                            });
                    }
                    ui.add_space(8.0);
                });
            });

        if self.firmware_output.is_some() {
            let mut open = true;
            egui::Window::new("Firmware Updates")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([460.0, 260.0])
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if let Some(ref out) = self.firmware_output {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(out).monospace().size(11.5),
                                )
                                .selectable(true),
                            );
                        }
                    });
                });
            if !open {
                self.firmware_output = None;
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WattDeck")
            .with_inner_size([500.0, 680.0])
            .with_min_inner_size([420.0, 480.0])
            .with_app_id("wattdeck"),
        ..Default::default()
    };
    eframe::run_native(
        "WattDeck",
        options,
        Box::new(|cc| Ok(Box::new(WattDeckApp::new(cc)))),
    )
}
