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
    actions_in_flight: usize,
    bios_busy: bool,
    rules_busy: bool,
    status_msg: Option<(bool, String, Instant)>,
    firmware_output: Option<String>,
    firmware_loading: bool,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

const BG: Color32 = Color32::from_rgb(16, 17, 22);
const HEADER_STRIP: Color32 = Color32::from_rgb(23, 25, 31);
const CARD: Color32 = Color32::from_rgb(26, 28, 35);
const CARD_BORDER: Color32 = Color32::from_rgb(44, 48, 59);
const DIVIDER: Color32 = Color32::from_rgb(37, 40, 50);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(237, 240, 245);
const TEXT_MUTED: Color32 = Color32::from_rgb(146, 154, 169);
const ACCENT: Color32 = Color32::from_rgb(56, 189, 178);
const ACCENT_DARK_TEXT: Color32 = Color32::from_rgb(12, 24, 24);
const ACCENT_DIM: Color32 = Color32::from_rgb(30, 82, 82);
const WARN_COLOR: Color32 = Color32::from_rgb(240, 184, 96);
const ERR_COLOR: Color32 = Color32::from_rgb(238, 112, 122);
const PILL_IDLE: Color32 = Color32::from_rgb(41, 45, 56);
const PILL_BORDER: Color32 = Color32::from_rgb(56, 62, 75);

impl WattDeckApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.window_fill = CARD;
        visuals.window_stroke = Stroke::new(1.0_f32, CARD_BORDER);
        visuals.window_corner_radius = CornerRadius::same(12);
        visuals.widgets.inactive.bg_fill = PILL_IDLE;
        visuals.widgets.inactive.weak_bg_fill = PILL_IDLE;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, PILL_BORDER);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(54, 60, 74);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(74, 82, 100));
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        visuals.widgets.active.bg_fill = ACCENT_DIM;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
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
            actions_in_flight: 0,
            bios_busy: false,
            rules_busy: false,
            status_msg: None,
            firmware_output: None,
            firmware_loading: false,
            tx,
            rx,
        }
    }

    fn is_busy(&self) -> bool {
        self.actions_in_flight > 0 || self.bios_busy || self.rules_busy
    }

    fn subtitle_text(&self) -> String {
        let vendor = self.snap.vendor.trim();
        let model = self.snap.model.trim();
        if vendor.is_empty() || model.to_lowercase().contains(&vendor.to_lowercase()) {
            model.to_string()
        } else {
            format!("{vendor} · {model}")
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

    fn set_status(&mut self, ok: bool, message: String) {
        self.status_msg = Some((ok, message, Instant::now()));
    }

    fn run_write<F>(&mut self, ctx: &egui::Context, label: String, f: F)
    where
        F: FnOnce() -> Result<(), String> + Send + 'static,
    {
        if self.is_busy() {
            return;
        }
        self.actions_in_flight += 1;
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
        if self.is_busy() {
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
        if self.is_busy() {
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
        if self.is_busy() {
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
        if self.is_busy() {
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

    fn render_bios_row(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        attr: BiosAttr,
        desc: &str,
        current: Option<bool>,
        readable: bool,
    ) {
        let busy = self.is_busy();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(attr.label()).size(14.0).color(TEXT_PRIMARY));
                let sub = match current {
                    Some(true) => format!("{desc}: Enabled"),
                    Some(false) => format!("{desc}: Disabled"),
                    None if readable => desc.to_string(),
                    None => format!("{desc} (admin needed)"),
                };
                ui.label(RichText::new(sub).size(11.5).color(TEXT_MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if let Some(on) = current {
                        let mut state = on;
                        if toggle_switch(ui, &mut state).changed() {
                            self.run_bios_set(ctx, attr, state);
                        }
                    } else {
                        // right_to_left order renders visually left-to-right as: Read | On | Off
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
            });
        });
    }
}

fn card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(10.0);
    ui.label(
        RichText::new(title.to_uppercase())
            .size(11.0)
            .strong()
            .color(TEXT_MUTED),
    );
    ui.add_space(5.0);
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired = Vec2::new(42.0, 23.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if resp.clicked() && ui.is_enabled() {
        *on = !*on;
        resp.mark_changed();
    }
    let how_on = ui.ctx().animate_bool_responsive(resp.id, *on);
    let enabled = ui.is_enabled();
    let bg = if *on {
        if enabled { ACCENT } else { ACCENT_DIM }
    } else if resp.hovered() && enabled {
        Color32::from_rgb(76, 82, 98)
    } else {
        Color32::from_rgb(58, 63, 75)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(12), bg);
    let cx = egui::lerp((rect.left() + 11.5)..=(rect.right() - 11.5), how_on);
    let knob = if enabled {
        Color32::WHITE
    } else {
        Color32::from_rgb(190, 195, 205)
    };
    ui.painter()
        .circle_filled(egui::pos2(cx, rect.center().y), 8.5, knob);
    resp
}

fn toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    value: Option<bool>,
    busy: bool,
) -> Option<bool> {
    let enabled = value.is_some() && !busy;
    let mut result = None;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(14.0)
                        .color(if value.is_some() { TEXT_PRIMARY } else { TEXT_MUTED }),
                );
                ui.label(RichText::new(subtitle).size(11.5).color(TEXT_MUTED));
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
    ui.add_space(7.0);
    let rect = ui.available_rect_before_wrap();
    let y = rect.top();
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        Stroke::new(1.0_f32, DIVIDER),
    );
    ui.add_space(7.0);
}

fn maybe_divider(ui: &mut egui::Ui, any: &mut bool) {
    if *any {
        row_divider(ui);
    }
    *any = true;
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
    busy: bool,
) -> Option<String> {
    let mut picked = None;
    ui.add_enabled_ui(!busy, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for choice in choices {
                let is_active = active == Some(choice.as_str());
                let mut text = RichText::new(pretty_label(choice)).size(12.5);
                if is_active {
                    text = text.strong().color(ACCENT_DARK_TEXT);
                } else {
                    text = text.color(TEXT_PRIMARY);
                }
                let btn = egui::Button::new(text)
                    .fill(if is_active { ACCENT } else { PILL_IDLE })
                    .stroke(if is_active {
                        Stroke::new(1.0_f32, ACCENT)
                    } else {
                        Stroke::new(1.0_f32, PILL_BORDER)
                    })
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(66.0, 27.0));
                if ui.add(btn).clicked() && !is_active {
                    picked = Some(choice.clone());
                }
            }
        });
    });
    picked
}

fn kbd_label(level: u8, max: u8) -> String {
    if level == 0 {
        "Off".to_string()
    } else if max == 1 {
        "On".to_string()
    } else if level == max {
        "High".to_string()
    } else if level == 1 && max == 2 {
        "Low".to_string()
    } else {
        level.to_string()
    }
}

fn sep_dot(ui: &mut egui::Ui) {
    ui.label(RichText::new("·").size(12.5).color(Color32::from_rgb(80, 88, 104)));
}

impl eframe::App for WattDeckApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::ActionDone { ok, message } => {
                    self.actions_in_flight = self.actions_in_flight.saturating_sub(1);
                    self.set_status(ok, message);
                    self.refresh();
                }
                WorkerMsg::RulesDone { ok, message } => {
                    self.rules_busy = false;
                    self.set_status(ok, message);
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
                            self.set_status(true, label);
                        }
                        Err(e) => {
                            self.set_status(false, e);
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

        let mut next_repaint = Duration::from_secs(3);
        if let Some((ok, _, at)) = &self.status_msg {
            let ttl = if *ok {
                Duration::from_millis(3500)
            } else {
                Duration::from_secs(7)
            };
            let elapsed = at.elapsed();
            if elapsed >= ttl {
                self.status_msg = None;
            } else {
                next_repaint = next_repaint.min(ttl - elapsed);
            }
        }
        ctx.request_repaint_after(next_repaint);

        let busy = self.is_busy();

        // Pinned footer toast so feedback is always visible regardless of scroll position
        if self.status_msg.is_some() {
            let mut dismiss = false;
            egui::TopBottomPanel::bottom("status_bar")
                .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(16, 8)))
                .show_separator_line(false)
                .show(ctx, |ui| {
                    if let Some((ok, ref msg, _)) = self.status_msg {
                        egui::Frame::new()
                            .fill(if ok {
                                Color32::from_rgb(20, 48, 46)
                            } else {
                                Color32::from_rgb(54, 24, 29)
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if ok {
                                    Color32::from_rgb(44, 118, 112)
                                } else {
                                    Color32::from_rgb(138, 56, 64)
                                },
                            ))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(msg)
                                                .size(12.5)
                                                .color(if ok { ACCENT } else { ERR_COLOR }),
                                        )
                                        .wrap(),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("×")
                                                            .size(13.0)
                                                            .color(TEXT_MUTED),
                                                    )
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::NONE)
                                                    .min_size(Vec2::new(20.0, 20.0)),
                                                )
                                                .clicked()
                                            {
                                                dismiss = true;
                                            }
                                        },
                                    );
                                });
                            });
                    }
                });
            if dismiss {
                self.status_msg = None;
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(16, 14)))
            .show(ctx, |ui| {
                // Header
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("WattDeck")
                                    .size(21.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.add_space(2.0);
                            egui::Frame::new()
                                .fill(Color32::from_rgb(30, 42, 46))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(48, 86, 86)))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "v{} · Alpha",
                                            env!("CARGO_PKG_VERSION")
                                        ))
                                        .size(10.5)
                                        .color(ACCENT),
                                    );
                                });
                        });
                        ui.label(
                            RichText::new(self.subtitle_text())
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Refresh").size(12.5))
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(68.0, 28.0)),
                            )
                            .clicked()
                        {
                            self.refresh();
                        }
                    });
                });

                // Quick telemetry strip
                if self.snap.battery.present || self.snap.cpu_temp_c.is_some() {
                    ui.add_space(10.0);
                    egui::Frame::new()
                        .fill(HEADER_STRIP)
                        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let mut first = true;
                                if let Some(cap) = self.snap.battery.capacity {
                                    first = false;
                                    let status = self.snap.battery.status.as_deref().unwrap_or("");
                                    let bat_color = if cap <= 20
                                        && status.eq_ignore_ascii_case("discharging")
                                    {
                                        ERR_COLOR
                                    } else if status.eq_ignore_ascii_case("charging") {
                                        ACCENT
                                    } else {
                                        TEXT_PRIMARY
                                    };
                                    let label = if status.is_empty() {
                                        format!("Battery {cap}%")
                                    } else {
                                        format!("Battery {cap}%  {status}")
                                    };
                                    ui.label(
                                        RichText::new(label).size(12.5).strong().color(bat_color),
                                    );
                                }
                                if let Some(w) = self.snap.battery.power_watts {
                                    if !first {
                                        sep_dot(ui);
                                    }
                                    first = false;
                                    ui.label(
                                        RichText::new(format!("{w:.1} W"))
                                            .size(12.5)
                                            .color(TEXT_MUTED),
                                    );
                                }
                                if let Some(t) = self.snap.cpu_temp_c {
                                    if !first {
                                        sep_dot(ui);
                                    }
                                    first = false;
                                    let temp_color = if t >= 85.0 {
                                        ERR_COLOR
                                    } else if t >= 72.0 {
                                        WARN_COLOR
                                    } else {
                                        TEXT_MUTED
                                    };
                                    ui.label(
                                        RichText::new(format!("CPU {t:.0}°C"))
                                            .size(12.5)
                                            .color(temp_color),
                                    );
                                }
                                if let Some(h) = self.snap.battery.health_pct {
                                    if !first {
                                        sep_dot(ui);
                                    }
                                    first = false;
                                    ui.label(
                                        RichText::new(format!("Health {h:.0}%"))
                                            .size(12.5)
                                            .color(TEXT_MUTED),
                                    );
                                }
                                if let Some(c) = self.snap.battery.cycle_count {
                                    if !first {
                                        sep_dot(ui);
                                    }
                                    ui.label(
                                        RichText::new(format!("{c} cycles"))
                                            .size(12.5)
                                            .color(TEXT_MUTED),
                                    );
                                }
                            });
                        });
                }

                ui.add_space(2.0);

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Battery card (only rendered when at least one control is exposed)
                        let has_battery_controls = self.snap.battery.conservation_path.is_some()
                            || self.snap.battery.threshold_path.is_some()
                            || (self.snap.battery.charge_types_path.is_some()
                                && !self.snap.battery.charge_type_choices.is_empty());

                        if has_battery_controls {
                            card(ui, "Battery & Charging", |ui| {
                                let mut any = false;
                                if let Some(path) = self.snap.battery.conservation_path.clone() {
                                    maybe_divider(ui, &mut any);
                                    if let Some(next) = toggle_row(
                                        ui,
                                        "Conservation Mode",
                                        "Cap charging around 80% to preserve battery lifespan",
                                        self.snap.battery.conservation_on,
                                        busy,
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
                                    maybe_divider(ui, &mut any);
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new("Charge Limit")
                                                    .size(14.0)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            if let Some(cur) = self.snap.battery.threshold_pct {
                                                ui.label(
                                                    RichText::new(format!("Current: {cur}%"))
                                                        .size(11.5)
                                                        .color(TEXT_MUTED),
                                                );
                                            }
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add_enabled(
                                                        self.threshold_dirty && !busy,
                                                        egui::Button::new("Apply"),
                                                    )
                                                    .clicked()
                                                {
                                                    let val = self.threshold_draft;
                                                    self.threshold_dirty = false;
                                                    self.run_write(
                                                        ctx,
                                                        format!("Charge limit set to {val}%"),
                                                        move || {
                                                            hw::write_sysfs(&path, &val.to_string())
                                                        },
                                                    );
                                                }
                                                let mut v = self.threshold_draft as f32;
                                                if ui
                                                    .add_enabled(
                                                        !busy,
                                                        egui::Slider::new(&mut v, 20.0..=100.0)
                                                            .suffix("%")
                                                            .step_by(5.0),
                                                    )
                                                    .changed()
                                                {
                                                    self.threshold_draft = v.round() as u8;
                                                    self.threshold_dirty =
                                                        Some(self.threshold_draft)
                                                            != self.snap.battery.threshold_pct;
                                                }
                                            },
                                        );
                                    });
                                }

                                if let Some(path) = self.snap.battery.charge_types_path.clone() {
                                    if !self.snap.battery.charge_type_choices.is_empty() {
                                        maybe_divider(ui, &mut any);
                                        ui.label(
                                            RichText::new("Charge Mode")
                                                .size(14.0)
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(5.0);
                                        if let Some(choice) = pill_selector(
                                            ui,
                                            &self.snap.battery.charge_type_choices,
                                            self.snap.battery.charge_type_active.as_deref(),
                                            busy,
                                        ) {
                                            let label =
                                                format!("Charge mode: {}", pretty_label(&choice));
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
                                        let has_cons =
                                            self.snap.battery.conservation_path.is_some();
                                        let hint = match (has_fast, has_cons) {
                                            (true, true) => "Long Life mirrors Conservation Mode; Rapid Charge and Long Life are mutually exclusive.",
                                            (true, false) => "Rapid Charge and Long Life are mutually exclusive on firmware.",
                                            (false, true) => "Long Life mirrors Conservation Mode. Rapid Charge (Fast) requires Linux 6.19+ and EC support.",
                                            (false, false) => "Rapid Charge (Fast) requires Linux 6.19+ and EC support.",
                                        };
                                        ui.add_space(4.0);
                                        ui.label(RichText::new(hint).size(11.0).color(TEXT_MUTED));
                                    }
                                }
                            });
                        }

                        // Performance & Thermal card
                        let has_perf_controls = (self.snap.profile_path.is_some()
                            && !self.snap.profile_choices.is_empty())
                            || self.snap.boost.enabled.is_some()
                            || (!self.snap.epp_choices.is_empty()
                                && !self.snap.epp_paths.is_empty());

                        if has_perf_controls {
                            card(ui, "Performance & Thermal", |ui| {
                                let mut any = false;
                                if let Some(path) = self.snap.profile_path.clone() {
                                    if !self.snap.profile_choices.is_empty() {
                                        maybe_divider(ui, &mut any);
                                        ui.label(
                                            RichText::new("Thermal Profile")
                                                .size(14.0)
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(5.0);
                                        if let Some(choice) = pill_selector(
                                            ui,
                                            &self.snap.profile_choices,
                                            self.snap.profile_active.as_deref(),
                                            busy,
                                        ) {
                                            let label =
                                                format!("Profile: {}", pretty_label(&choice));
                                            self.run_write(ctx, label, move || {
                                                hw::write_sysfs(&path, &choice)
                                            });
                                        }
                                    }
                                }

                                if self.snap.boost.enabled.is_some() {
                                    maybe_divider(ui, &mut any);
                                    if let Some(next) = toggle_row(
                                        ui,
                                        "CPU Turbo Boost",
                                        "Higher peak clocks at the cost of heat and battery",
                                        self.snap.boost.enabled,
                                        busy,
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
                                            self.run_write(ctx, label, move || {
                                                hw::write_sysfs(&path, val)
                                            });
                                        }
                                    }
                                }

                                if !self.snap.epp_choices.is_empty()
                                    && !self.snap.epp_paths.is_empty()
                                {
                                    maybe_divider(ui, &mut any);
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
                                    ui.add_space(5.0);
                                    if let Some(choice) = pill_selector(
                                        ui,
                                        &self.snap.epp_choices,
                                        self.snap.epp_active.as_deref(),
                                        busy,
                                    ) {
                                        let paths = self.snap.epp_paths.clone();
                                        let label = format!("EPP: {}", pretty_label(&choice));
                                        self.run_write(ctx, label, move || {
                                            hw::write_sysfs_batch(&paths, &choice)
                                        });
                                    }
                                    if self.snap.epp_choices.len() == 1
                                        && self.snap.epp_choices[0] == "performance"
                                        && self.snap.scaling_governor.as_deref()
                                            == Some("performance")
                                    {
                                        ui.add_space(4.0);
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
                        }

                        // Hardware switches card (missing controls are hidden automatically)
                        let has_hw_controls = self.snap.kbd_path.is_some()
                            || self.snap.fn_lock_on.is_some()
                            || self.snap.usb_charge_on.is_some()
                            || self.snap.charge_in_battery_path.is_some()
                            || self.snap.camera_on.is_some()
                            || self.snap.touchpad_disabled.is_some()
                            || self.snap.flip_boot_path.is_some()
                            || self.snap.foolproof_fn_path.is_some()
                            || self.snap.tablet_switch.is_some();

                        if has_hw_controls {
                            card(ui, "Hardware", |ui| {
                                let mut any = false;
                                if let Some(path) = self.snap.kbd_path.clone() {
                                    maybe_divider(ui, &mut any);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("Keyboard Backlight")
                                                .size(14.0)
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add_enabled_ui(!busy, |ui| {
                                                    let active_idx =
                                                        self.snap.kbd_level.unwrap_or(0);
                                                    for lvl in (0..=self.snap.kbd_max).rev() {
                                                        let label =
                                                            kbd_label(lvl, self.snap.kbd_max);
                                                        let active = active_idx == lvl;
                                                        let mut txt =
                                                            RichText::new(&label).size(12.0);
                                                        if active {
                                                            txt = txt
                                                                .strong()
                                                                .color(ACCENT_DARK_TEXT);
                                                        } else {
                                                            txt = txt.color(TEXT_PRIMARY);
                                                        }
                                                        let btn = egui::Button::new(txt)
                                                            .fill(if active {
                                                                ACCENT
                                                            } else {
                                                                PILL_IDLE
                                                            })
                                                            .stroke(if active {
                                                                Stroke::new(1.0_f32, ACCENT)
                                                            } else {
                                                                Stroke::new(1.0_f32, PILL_BORDER)
                                                            })
                                                            .min_size(Vec2::new(46.0, 25.0));
                                                        if ui.add(btn).clicked() && !active {
                                                            let p = path.clone();
                                                            self.run_write(
                                                                ctx,
                                                                format!(
                                                                    "Keyboard backlight: {label}"
                                                                ),
                                                                move || {
                                                                    hw::write_sysfs(
                                                                        &p,
                                                                        &lvl.to_string(),
                                                                    )
                                                                },
                                                            );
                                                        }
                                                    }
                                                });
                                            },
                                        );
                                    });
                                }

                                if self.snap.fn_lock_on.is_some() {
                                    maybe_divider(ui, &mut any);
                                    if let Some(next) = toggle_row(
                                        ui,
                                        "Fn-Lock",
                                        "Use F1–F12 keys directly without holding Fn",
                                        self.snap.fn_lock_on,
                                        busy,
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
                                }

                                if self.snap.usb_charge_on.is_some() {
                                    maybe_divider(ui, &mut any);
                                    if let Some(next) = toggle_row(
                                        ui,
                                        "Always-On USB Charging",
                                        "Keep USB charging active while suspended or off",
                                        self.snap.usb_charge_on,
                                        busy,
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
                                }

                                if self.snap.charge_in_battery_path.is_some() {
                                    maybe_divider(ui, &mut any);
                                    let current = self
                                        .charge_in_battery_cached
                                        .or(self.snap.charge_in_battery_on);
                                    let readable = self.snap.charge_in_battery_readable;
                                    self.render_bios_row(
                                        ui,
                                        ctx,
                                        BiosAttr::ChargeInBattery,
                                        "Allow Always-On USB charging while on battery",
                                        current,
                                        readable,
                                    );
                                }

                                if self.snap.camera_on.is_some() {
                                    maybe_divider(ui, &mut any);
                                    if let Some(next) = toggle_row(
                                        ui,
                                        "Camera Hardware Power",
                                        "Enable or cut power to the built-in webcam",
                                        self.snap.camera_on,
                                        busy,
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
                                }

                                if self.snap.touchpad_disabled.is_some() {
                                    maybe_divider(ui, &mut any);
                                    if let Some(next) = toggle_row(
                                        ui,
                                        "Disable Built-in Touchpad",
                                        "Disable touchpad at the kernel input level (all desktops)",
                                        self.snap.touchpad_disabled,
                                        busy,
                                    ) {
                                        let paths = self.snap.touchpad_inhibit_paths.clone();
                                        let label = if next {
                                            "Touchpad disabled"
                                        } else {
                                            "Touchpad enabled"
                                        }
                                        .to_string();
                                        self.run_write(ctx, label, move || {
                                            hw::write_sysfs_batch(
                                                &paths,
                                                if next { "1" } else { "0" },
                                            )
                                        });
                                    }
                                }

                                if self.snap.flip_boot_path.is_some() {
                                    maybe_divider(ui, &mut any);
                                    let current =
                                        self.flip_boot_cached.or(self.snap.flip_boot_on);
                                    let readable = self.snap.flip_boot_readable;
                                    self.render_bios_row(
                                        ui,
                                        ctx,
                                        BiosAttr::FlipBoot,
                                        "Auto power on when opening lid",
                                        current,
                                        readable,
                                    );
                                }

                                if self.snap.foolproof_fn_path.is_some() {
                                    maybe_divider(ui, &mut any);
                                    let current =
                                        self.foolproof_fn_cached.or(self.snap.foolproof_fn_on);
                                    let readable = self.snap.foolproof_fn_readable;
                                    self.render_bios_row(
                                        ui,
                                        ctx,
                                        BiosAttr::FoolProofFnCtrl,
                                        "Prevent accidental Fn/Ctrl combos on Lenovo keyboards",
                                        current,
                                        readable,
                                    );
                                }

                                if self.snap.tablet_switch.is_some() {
                                    maybe_divider(ui, &mut any);
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new("2-in-1 Hinge Sensor")
                                                    .size(14.0)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            let state_text = match self.snap.tablet_state {
                                                Some(TabletState::Laptop) => {
                                                    "Detected — Laptop Mode"
                                                }
                                                Some(TabletState::Tablet) => {
                                                    "Detected — Tablet Mode"
                                                }
                                                Some(TabletState::PermissionDenied) => {
                                                    "Detected — enable Passwordless Access for live state"
                                                }
                                                None => "Detected",
                                            };
                                            ui.label(
                                                RichText::new(state_text)
                                                    .size(11.5)
                                                    .color(TEXT_MUTED),
                                            );
                                        });
                                    });
                                }
                            });
                        }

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
                                        "Declarative system detected — add udev rules in your system config"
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
                                        let can_click = !busy && !self.snap.is_nixos;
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

                        ui.add_space(10.0);
                    });
            });

        if self.firmware_output.is_some() {
            let mut open = true;
            let mut copied = false;
            let mut close_clicked = false;
            egui::Window::new("Firmware Updates")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([480.0, 290.0])
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            if let Some(ref out) = self.firmware_output {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(out).monospace().size(11.5),
                                    )
                                    .selectable(true),
                                );
                            }
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Close").clicked() {
                                close_clicked = true;
                            }
                            if ui.button("Copy").clicked() {
                                if let Some(ref out) = self.firmware_output {
                                    ctx.copy_text(out.clone());
                                    copied = true;
                                }
                            }
                        });
                    });
                });
            if copied {
                self.set_status(true, "Copied firmware output".to_string());
            }
            if !open || close_clicked {
                self.firmware_output = None;
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WattDeck")
            .with_inner_size([520.0, 740.0])
            .with_min_inner_size([430.0, 500.0])
            .with_app_id("wattdeck"),
        ..Default::default()
    };
    eframe::run_native(
        "WattDeck",
        options,
        Box::new(|cc| Ok(Box::new(WattDeckApp::new(cc)))),
    )
}
