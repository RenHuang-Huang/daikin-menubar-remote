//! The control panel.

use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Button, Color32, CornerRadius, Frame, Key, Label, Layout, Margin, RichText, Sense, Stroke, TextEdit,
    Ui, Vec2,
};
use reqwest::Client;

use crate::daikin::{self, Account, Cloud, Info, Route, Status, Target};
use crate::i18n::Lang;
use crate::platform;
use crate::store::{self, Settings, Unit};

const BG: Color32 = Color32::from_rgb(0x0f, 0x16, 0x20);
const BAR: Color32 = Color32::from_rgb(0x14, 0x1d, 0x29);
const CARD: Color32 = Color32::from_rgb(0x18, 0x22, 0x2f);
const LINE: Color32 = Color32::from_rgb(0x26, 0x34, 0x45);
const TEXT: Color32 = Color32::from_rgb(0xe8, 0xee, 0xf5);
const DIM: Color32 = Color32::from_rgb(0x84, 0x97, 0xab);
const ACCENT: Color32 = Color32::from_rgb(0x3a, 0xa0, 0xff);
const ON: Color32 = Color32::from_rgb(0x2f, 0xd3, 0x9a);
const WARN: Color32 = Color32::from_rgb(0xff, 0x7a, 0x59);
const ON_ACCENT: Color32 = Color32::from_rgb(0x04, 0x18, 0x2b);
const ON_GREEN: Color32 = Color32::from_rgb(0x06, 0x28, 0x1c);

/// [API value, translation key or literal label]
const MODES: [(&str, &str); 5] = [("0", "m_auto"), ("3", "m_cool"), ("2", "m_dry"), ("4", "m_heat"), ("6", "m_fan")];
const FAN: [(&str, &str); 7] =
    [("A", "f_auto"), ("B", "f_quiet"), ("3", "1"), ("4", "2"), ("5", "3"), ("6", "4"), ("7", "5")];
const SWING: [(&str, &str); 4] = [("0", "s_off"), ("1", "s_vertical"), ("2", "s_horizontal"), ("3", "s_both")];
const TEMP_MIN: f64 = 16.0;
const TEMP_MAX: f64 = 32.0;
const REFRESH_EVERY: Duration = Duration::from_secs(10);
const SIGN_OUT_WINDOW: Duration = Duration::from_secs(4);

/// Results coming back from background work.
enum Event {
    Status { host: String, result: Result<Status, String> },
    Applied { host: String, result: Result<Status, String> },
    Added { host: String, result: Result<Status, String> },
    Found(Vec<daikin::Device>),
    SignedIn { account: Account, result: Result<(), String> },
    Raw(Result<String, String>),
}

/// What the person did in this frame; handled once drawing is done.
enum Action {
    Select(String),
    Scan,
    Remove,
    Add,
    CloudLink,
    ConnectionLine,
    SignIn,
    Apply(Vec<(&'static str, String)>),
    Temp(f64),
    Lang(Lang),
    Pin,
    Drag,
    Diagnostics,
    Copy,
    SendRaw,
}

struct Message {
    text: String,
    error: bool,
}

pub struct App {
    rt: tokio::runtime::Runtime,
    client: Client,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    settings: Settings,
    lang: Lang,
    status: Option<Status>,
    busy: bool,
    refreshing: bool,
    last_refresh: Option<Instant>,
    force_cloud: bool,
    msg: Option<Message>,
    ip: String,
    scanning: bool,
    cloud_form: bool,
    cloud_id: String,
    cloud_pw: String,
    signing_in: bool,
    sign_out_armed: Option<Instant>,
    diag: bool,
    raw: String,
    was_focused: bool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tray: Option<crate::tray::Tray>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        style(ctx);
        let mut settings = store::load();
        if !settings.units.iter().any(|u| u.host == settings.current) {
            settings.current = settings.units.first().map(|u| u.host.clone()).unwrap_or_default();
        }
        platform::PINNED.store(settings.pinned, Ordering::Relaxed);
        let lang = Lang::detect(settings.lang.as_deref());
        let (tx, rx) = mpsc::channel();
        App {
            rt: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("failed to start the network runtime"),
            client: daikin::client(),
            tx,
            rx,
            settings,
            lang,
            status: None,
            busy: false,
            refreshing: false,
            last_refresh: None,
            force_cloud: false,
            msg: None,
            ip: String::new(),
            scanning: false,
            cloud_form: false,
            cloud_id: String::new(),
            cloud_pw: String::new(),
            signing_in: false,
            sign_out_armed: None,
            diag: false,
            raw: String::new(),
            was_focused: true,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tray: crate::tray::Tray::create(ctx, lang),
        }
    }

    // ---------- state helpers ----------

    fn unit(&self) -> Option<&Unit> {
        self.settings.units.iter().find(|u| u.host == self.settings.current)
    }

    fn unit_mut(&mut self) -> Option<&mut Unit> {
        let current = self.settings.current.clone();
        self.settings.units.iter_mut().find(|u| u.host == current)
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.msg = Some(Message { text: text.into(), error });
    }

    fn save(&self) {
        store::save(&self.settings);
    }

    fn via_cloud(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.via == "cloud")
    }

    /// Runs `work` on the network runtime and wakes the UI when it is done.
    fn spawn<F>(&self, ctx: &egui::Context, work: F)
    where
        F: Future<Output = Event> + Send + 'static,
    {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let _ = tx.send(work.await);
            ctx.request_repaint();
        });
    }

    // ---------- talking to the unit ----------

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.busy || self.refreshing {
            return;
        }
        let Some(unit) = self.unit().cloned() else { return };
        self.refreshing = true;
        self.last_refresh = Some(Instant::now());
        let (client, force) = (self.client.clone(), self.force_cloud);
        self.spawn(ctx, async move {
            let (target, _) = resolve(&unit, force).await;
            let result = daikin::status(&client, &target).await;
            Event::Status { host: unit.host, result }
        });
    }

    /// Local network only: through the cloud the unit does not apply changes.
    fn apply(&mut self, ctx: &egui::Context, changes: Vec<(&'static str, String)>) {
        if self.busy || self.via_cloud() {
            return;
        }
        let (Some(unit), Some(status)) = (self.unit().cloned(), self.status.as_mut()) else { return };
        for (k, v) in &changes {
            status.control.insert((*k).into(), v.clone()); // show it at once
        }
        self.busy = true;
        let client = self.client.clone();
        let changes: Info = changes.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        self.spawn(ctx, async move {
            let (target, _) = resolve(&unit, false).await;
            let result = daikin::set_control(&client, &target, "local", &changes).await;
            Event::Applied { host: unit.host, result }
        });
    }

    fn select(&mut self, ctx: &egui::Context, host: String) {
        self.settings.current = host;
        self.status = None;
        self.force_cloud = false;
        self.cloud_form = false;
        self.cloud_pw.clear();
        self.sign_out_armed = None;
        self.save();
        self.refreshing = false;
        self.refresh(ctx);
    }

    fn add_unit(&mut self, unit: Unit) {
        match self.settings.units.iter_mut().find(|u| u.host == unit.host) {
            Some(existing) => existing.name = unit.name,
            None => self.settings.units.push(unit),
        }
    }

    fn handle(&mut self, ctx: &egui::Context, event: Event) {
        let lang = self.lang;
        match event {
            Event::Status { host, result } => {
                self.refreshing = false;
                if host != self.settings.current {
                    return;
                }
                match result {
                    Ok(st) => {
                        // A unit added through the cloud learns its name from the unit.
                        let name = st.basic.get("name").cloned().unwrap_or_default();
                        if let Some(unit) = self.unit_mut() {
                            if unit.cloud_only() && !name.is_empty() && unit.name != name {
                                unit.name = name;
                                self.save();
                            }
                        }
                        self.status = Some(st);
                        if self.msg.as_ref().is_some_and(|m| m.error) {
                            self.msg = None;
                        }
                    }
                    Err(e) => {
                        let shown = if host.starts_with("cloud:") { "☁".to_string() } else { host };
                        self.say(lang.tf("cannot_reach", &[("host", &shown), ("err", &lang.error(&e))]), true);
                        if e == "no_cloud_pw" {
                            self.open_cloud_form();
                        }
                    }
                }
            }
            Event::Applied { host, result } => {
                self.busy = false;
                if host != self.settings.current {
                    return;
                }
                match result {
                    Ok(st) => {
                        self.status = Some(st);
                        self.msg = None;
                    }
                    Err(e) => {
                        self.say(lang.tf("set_failed", &[("err", &lang.error(&e))]), true);
                        self.refresh(ctx);
                    }
                }
            }
            Event::Added { host, result } => match result {
                Ok(st) => {
                    let name = st.basic.get("name").cloned().filter(|n| !n.is_empty()).unwrap_or(host.clone());
                    self.add_unit(Unit { host: host.clone(), name, cloud: None });
                    self.ip.clear();
                    self.msg = None;
                    self.select(ctx, host);
                }
                Err(_) => self.say(lang.tf("add_failed", &[("host", &host)]), true),
            },
            Event::Found(found) => {
                self.scanning = false;
                let n = found.len();
                for d in found {
                    self.add_unit(Unit { host: d.host, name: d.name, cloud: None });
                }
                if n > 0 {
                    self.say(lang.tf("found_n", &[("n", &n.to_string())]), false);
                } else {
                    self.say(lang.t("found_none"), true);
                }
                self.save();
                if self.unit().is_none() {
                    if let Some(first) = self.settings.units.first().map(|u| u.host.clone()) {
                        self.select(ctx, first);
                    }
                }
            }
            Event::SignedIn { account, result } => {
                self.signing_in = false;
                match result {
                    Ok(()) => {
                        if self.unit().is_none() {
                            // Signed in before any unit was added: add the account's unit.
                            let host = format!("cloud:{}", account.id);
                            self.add_unit(Unit { host: host.clone(), name: account.id.clone(), cloud: None });
                            self.settings.current = host;
                        }
                        if let Some(unit) = self.unit_mut() {
                            unit.cloud = Some(account);
                        }
                        self.save();
                        self.cloud_form = false;
                        self.cloud_pw.clear();
                        self.say(lang.t("cloud_done"), false);
                        self.status = None;
                        self.refreshing = false;
                        self.refresh(ctx);
                    }
                    Err(e) => self.say(lang.tf("setup_failed", &[("err", &lang.error(&e))]), true),
                }
            }
            Event::Raw(result) => {
                if let Err(e) = result {
                    self.say(lang.error(&e), true);
                }
            }
        }
    }

    fn open_cloud_form(&mut self) {
        if let Some(id) = self.status.as_ref().and_then(|s| s.account.as_ref()).map(|a| a.id.clone()) {
            self.cloud_id = id;
        } else if let Some(id) = self.unit().and_then(|u| u.cloud.as_ref()).map(|a| a.id.clone()) {
            self.cloud_id = id;
        }
        self.cloud_form = true;
    }

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        let lang = self.lang;
        match action {
            Action::Select(host) => self.select(ctx, host),
            Action::Scan => {
                if self.scanning {
                    return;
                }
                self.scanning = true;
                self.say(lang.t("scanning"), false);
                let client = self.client.clone();
                self.spawn(ctx, async move { Event::Found(daikin::discover(&client).await) });
            }
            Action::Remove => {
                if let Some(account) = self.unit().and_then(|u| u.cloud.clone()) {
                    self.rt.spawn_blocking(move || store::forget_password(&account.id));
                }
                let current = self.settings.current.clone();
                self.settings.units.retain(|u| u.host != current);
                let next = self.settings.units.first().map(|u| u.host.clone()).unwrap_or_default();
                self.select(ctx, next);
            }
            Action::Add => {
                let host = self.ip.trim().to_string();
                if host.is_empty() {
                    return;
                }
                self.say(lang.t("connecting"), false);
                let client = self.client.clone();
                self.spawn(ctx, async move {
                    let target = Target { host: host.clone(), cloud: None, force_cloud: false, cloud_lost: false };
                    Event::Added { result: daikin::status(&client, &target).await, host }
                });
            }
            Action::CloudLink => {
                if self.unit().is_some_and(|u| u.cloud.is_some()) {
                    self.sign_out(ctx);
                } else if self.cloud_form {
                    self.cloud_form = false;
                } else {
                    self.open_cloud_form();
                }
            }
            Action::ConnectionLine => {
                if self.unit().is_some_and(|u| u.cloud.is_some()) {
                    self.force_cloud = !self.force_cloud;
                    self.status = None;
                    self.refreshing = false;
                    self.refresh(ctx);
                } else {
                    self.open_cloud_form();
                }
            }
            Action::SignIn => {
                let (id, pw) = (self.cloud_id.trim().to_string(), self.cloud_pw.clone());
                if id.is_empty() || pw.is_empty() || self.signing_in {
                    return;
                }
                // One account can hold several units, numbered from port 30050. The first
                // one is used unless the unit itself reported another.
                let port = self
                    .status
                    .as_ref()
                    .and_then(|s| s.account.as_ref())
                    .map(|a| a.port.clone())
                    .unwrap_or_else(|| "30050".into());
                let account = Account { id: id.clone(), port: port.clone() };
                self.signing_in = true;
                self.say(lang.t("verifying"), false);
                let client = self.client.clone();
                self.spawn(ctx, async move {
                    let cloud = Cloud { id: id.clone(), pw: pw.clone(), port };
                    let result = match daikin::verify_cloud(&client, &cloud).await {
                        Ok(()) => tokio::task::spawn_blocking(move || store::set_password(&id, &pw))
                            .await
                            .unwrap_or_else(|e| Err(format!("keyring:{e}"))),
                        Err(e) => Err(e),
                    };
                    Event::SignedIn { account, result }
                });
            }
            Action::Apply(changes) => self.apply(ctx, changes),
            Action::Temp(t) => self.apply(ctx, vec![("stemp", format!("{t}"))]),
            Action::Lang(l) => {
                self.lang = l;
                self.settings.lang = Some(l.code().into());
                self.save();
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                if let Some(tray) = &self.tray {
                    tray.set_language(l);
                }
            }
            Action::Pin => {
                let pinned = !platform::PINNED.load(Ordering::Relaxed);
                self.set_pinned(pinned, true);
            }
            Action::Drag => {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                if !platform::PINNED.load(Ordering::Relaxed) {
                    self.set_pinned(true, true); // a panel put somewhere on purpose stays there
                }
            }
            Action::Diagnostics => self.diag = !self.diag,
            Action::Copy => {
                ctx.copy_text(self.log_text());
                self.say(lang.t("copied"), false);
            }
            Action::SendRaw => {
                let request = self.raw.trim().to_string();
                let Some(unit) = self.unit().cloned() else { return };
                if request.is_empty() {
                    return;
                }
                let (client, via, force) = (self.client.clone(), self.via_cloud(), self.force_cloud);
                self.spawn(ctx, async move {
                    let (target, _) = resolve(&unit, force).await;
                    let route = match (via, &target.cloud) {
                        (true, Some(cloud)) => Route::Cloud(cloud),
                        (true, None) => return Event::Raw(Err("no_cloud".into())),
                        (false, _) => Route::Local(&target.host),
                    };
                    Event::Raw(daikin::raw(&client, route, &request).await)
                });
            }
        }
    }

    fn set_pinned(&mut self, pinned: bool, announce: bool) {
        platform::PINNED.store(pinned, Ordering::Relaxed);
        self.settings.pinned = pinned;
        self.save();
        if announce {
            self.say(self.lang.t(if pinned { "pinned_on" } else { "pinned_off" }), false);
        }
    }

    /// Signing out takes two taps, a few seconds apart at most.
    fn sign_out(&mut self, ctx: &egui::Context) {
        if !self.sign_out_armed.is_some_and(|t| t.elapsed() < SIGN_OUT_WINDOW) {
            self.sign_out_armed = Some(Instant::now());
            return;
        }
        self.sign_out_armed = None;
        let Some(unit) = self.unit().cloned() else { return };
        if let Some(account) = unit.cloud.clone() {
            self.rt.spawn_blocking(move || store::forget_password(&account.id));
        }
        if unit.cloud_only() {
            self.settings.units.retain(|u| u.host != unit.host); // nothing left to reach it by
        } else if let Some(u) = self.unit_mut() {
            u.cloud = None;
        }
        let next = if unit.cloud_only() {
            self.settings.units.first().map(|u| u.host.clone()).unwrap_or_default()
        } else {
            unit.host
        };
        self.select(ctx, next);
        self.say(self.lang.t("signed_out"), false);
    }

    fn log_text(&self) -> String {
        let unit = self.unit();
        let mut lines = vec![format!(
            "via={} cloud={} cloudOnly={} lang={} v{}",
            self.status.as_ref().map(|s| s.via).unwrap_or("-"),
            if unit.is_some_and(|u| u.cloud.is_some()) { "signed-in" } else { "no" },
            unit.is_some_and(|u| u.cloud_only()),
            self.lang.code(),
            env!("CARGO_PKG_VERSION"),
        )];
        let log = daikin::debug_log();
        if log.is_empty() {
            lines.push("(no requests yet)".into());
        } else {
            lines.extend(log.lines().rev().map(String::from)); // newest first
        }
        lines.join("\n")
    }
}

/// The unit's LAN address plus its cloud credentials, with the password from the
/// keychain. Also says whether the cloud is set up but the password is missing.
async fn resolve(unit: &Unit, force_cloud: bool) -> (Target, bool) {
    let cloud = match unit.cloud.clone() {
        Some(account) => tokio::task::spawn_blocking(move || {
            store::password(&account.id).map(|pw| Cloud { id: account.id, pw, port: account.port })
        })
        .await
        .ok()
        .flatten(),
        None => None,
    };
    let lost = unit.cloud.is_some() && cloud.is_none();
    (Target { host: unit.host.clone(), cloud, force_cloud, cloud_lost: lost }, lost)
}

impl eframe::App for App {
    /// Runs before each frame, and also while the panel is hidden.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.rx.try_recv() {
            self.handle(ctx, event);
        }

        // Closing the window only hides it; the app keeps running in the tray.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            platform::hide();
        }

        // Clicking elsewhere hides the panel, unless it is pinned. Showing it refreshes.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if self.was_focused && !focused && !platform::PINNED.load(Ordering::Relaxed) {
            platform::hide();
        }
        if !self.was_focused && focused {
            self.refresh(ctx);
        }
        self.was_focused = focused;

        if platform::visible() && self.last_refresh.is_none_or(|t| t.elapsed() >= REFRESH_EVERY) {
            self.refresh(ctx);
        }
        if self.sign_out_armed.is_some_and(|t| t.elapsed() >= SIGN_OUT_WINDOW) {
            self.sign_out_armed = None;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();
        egui::CentralPanel::default().frame(Frame::new().fill(BG)).show(ui, |ui| {
            self.top_bar(ui, &mut actions);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().inner_margin(Margin { left: 16, right: 16, top: 12, bottom: 16 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                    self.body(ui, &mut actions);
                });
            });
        });
        for action in actions {
            self.act(&ctx, action);
        }
    }
}

// ---------- drawing ----------

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = BG;
        v.extreme_bg_color = CARD; // text fields
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT.linear_multiply(0.5);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(10);
            w.weak_bg_fill = CARD;
            w.bg_fill = CARD;
            w.bg_stroke = Stroke::new(1.0, LINE);
            w.fg_stroke = Stroke::new(1.0, TEXT);
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        style.spacing.button_padding = Vec2::new(12.0, 8.0);
        style.spacing.interact_size.y = 36.0;
        for (text_style, font) in style.text_styles.iter_mut() {
            font.size = match text_style {
                egui::TextStyle::Small => 12.0,
                egui::TextStyle::Monospace => 11.5,
                egui::TextStyle::Heading => 18.0,
                _ => 15.0,
            };
        }
    });
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(16)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn small(text: &str, color: Color32) -> RichText {
    RichText::new(text).size(12.0).color(color)
}

/// A clickable line of small text.
fn link(ui: &mut Ui, text: &str, color: Color32) -> bool {
    ui.add(Label::new(small(text, color)).sense(Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// A row of equal-width option buttons; returns the value picked.
fn chips(ui: &mut Ui, lang: Lang, options: &[(&'static str, &'static str)], current: &str, enabled: bool) -> Option<&'static str> {
    let gap = 8.0;
    let width = (ui.available_width() - gap * (options.len() as f32 - 1.0)) / options.len() as f32;
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for &(value, key) in options {
            let label = if key.len() > 1 { lang.t(key) } else { key };
            let selected = value == current;
            let text = if selected { RichText::new(label).strong().color(ON_ACCENT) } else { RichText::new(label) };
            let button = Button::new(text).fill(if selected { ACCENT } else { CARD });
            if ui.add_enabled_ui(enabled, |ui| ui.add_sized([width, 40.0], button)).inner.clicked() {
                picked = Some(value);
            }
        }
    });
    picked
}

impl App {
    /// The bar at the top: drag it to move the panel; the pin keeps the panel open.
    fn top_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click_and_drag());
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, BAR);
        painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, LINE));
        let grip = egui::Rect::from_center_size(rect.center(), Vec2::new(56.0, 5.0));
        painter.rect_filled(grip, 3.0, if response.hovered() { DIM } else { Color32::from_rgb(0x5b, 0x6b, 0x80) });
        if response.drag_started() {
            actions.push(Action::Drag);
        }
        let pinned = platform::PINNED.load(Ordering::Relaxed);
        let pin_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 22.0, rect.center().y), Vec2::new(32.0, 24.0));
        let pin = Button::new(RichText::new("📌").size(14.0).color(if pinned { TEXT } else { DIM }))
            .fill(if pinned { ACCENT.linear_multiply(0.25) } else { Color32::TRANSPARENT })
            .stroke(Stroke::NONE);
        if ui.put(pin_rect, pin).on_hover_text(self.lang.t("pin_title")).clicked() {
            actions.push(Action::Pin);
        }
    }

    fn body(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let lang = self.lang;

        // Unit picker
        ui.horizontal(|ui| {
            let selected = self
                .unit()
                .map(|u| format!("{} ({})", u.name, if u.cloud_only() { "☁" } else { &u.host }))
                .unwrap_or_else(|| lang.t("no_devices").into());
            egui::ComboBox::from_id_salt("unit")
                .selected_text(selected)
                .width(ui.available_width() - 120.0)
                .show_ui(ui, |ui| {
                    for u in &self.settings.units {
                        let label = format!("{} ({})", u.name, if u.cloud_only() { "☁" } else { &u.host });
                        if ui.selectable_label(u.host == self.settings.current, label).clicked() {
                            actions.push(Action::Select(u.host.clone()));
                        }
                    }
                });
            if ui.add_enabled(!self.scanning, Button::new(lang.t("scan"))).clicked() {
                actions.push(Action::Scan);
            }
            if ui.add_enabled(self.unit().is_some(), Button::new("✕")).on_hover_text(lang.t("remove_title")).clicked() {
                actions.push(Action::Remove);
            }
        });

        // Add by IP
        ui.horizontal(|ui| {
            let field = ui.add(
                TextEdit::singleline(&mut self.ip)
                    .hint_text(lang.t("ip_placeholder"))
                    .desired_width(ui.available_width() - 70.0)
                    .margin(Margin::symmetric(10, 9)),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.button(lang.t("add")).clicked() || enter {
                actions.push(Action::Add);
            }
        });

        // Cloud sign-in state
        let row = Vec2::new(ui.available_width(), 16.0);
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            let account = self.unit().and_then(|u| u.cloud.as_ref());
            let (text, color) = match account {
                Some(_) if self.sign_out_armed.is_some() => (lang.t("cloud_signout_confirm").to_string(), WARN),
                Some(a) => (lang.tf("cloud_signed", &[("id", &a.id)]), ACCENT),
                None => (lang.t("cloud_link").to_string(), DIM),
            };
            if link(ui, &text, color) {
                actions.push(Action::CloudLink);
            }
        });

        if self.cloud_form {
            card(ui, |ui| {
                ui.label(small(lang.t("h_cloud"), DIM).strong());
                ui.add(
                    TextEdit::singleline(&mut self.cloud_id)
                        .hint_text(lang.t("cloud_id"))
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 9)),
                );
                ui.horizontal(|ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut self.cloud_pw)
                            .password(true)
                            .hint_text(lang.t("cloud_pw"))
                            .desired_width(ui.available_width() - 70.0)
                            .margin(Margin::symmetric(10, 9)),
                    );
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.add_enabled(!self.signing_in, Button::new(lang.t("save"))).clicked() || enter {
                        actions.push(Action::SignIn);
                    }
                });
            });
        }

        if self.unit().is_some() {
            self.unit_panel(ui, actions);
        }

        if let Some(msg) = &self.msg {
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(&msg.text).size(13.0).color(if msg.error { WARN } else { DIM }));
            });
        }

        if self.diag {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button(lang.t("copy")).clicked() {
                        actions.push(Action::Copy);
                    }
                    let field = ui.add(
                        TextEdit::singleline(&mut self.raw)
                            .hint_text("/aircon/get_control_info")
                            .font(egui::TextStyle::Monospace)
                            .desired_width(ui.available_width() - 70.0)
                            .margin(Margin::symmetric(8, 9)),
                    );
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.button(lang.t("send")).clicked() || enter {
                        actions.push(Action::SendRaw);
                    }
                });
                Frame::new().fill(BG).stroke(Stroke::new(1.0, LINE)).corner_radius(8).inner_margin(8).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(self.log_text()).monospace().color(DIM)).selectable(true));
                });
            });
        }

        // Footer
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(small(lang.t("app_name"), DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                egui::ComboBox::from_id_salt("lang").selected_text(lang.label()).width(96.0).show_ui(ui, |ui| {
                    for l in Lang::ALL {
                        if ui.selectable_label(l == lang, l.label()).clicked() {
                            actions.push(Action::Lang(l));
                        }
                    }
                });
                if link(ui, lang.t("diag"), DIM) {
                    actions.push(Action::Diagnostics);
                }
            });
        });
    }

    fn unit_panel(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let lang = self.lang;
        let unit = self.unit().expect("checked by the caller");
        let Some(st) = &self.status else {
            // Not reached yet. Without cloud sign-in, offer it.
            if unit.cloud.is_none() && self.msg.as_ref().is_some_and(|m| m.error) {
                ui.vertical_centered(|ui| {
                    if link(ui, lang.t("via_offline"), ACCENT) {
                        actions.push(Action::ConnectionLine);
                    }
                });
            }
            return;
        };
        let c = &st.control;
        let cloud = st.via == "cloud";
        let can_control = !cloud && !self.busy;
        let on = c.get("pow").map(String::as_str) == Some("1");
        let stemp = c.get("stemp").and_then(|t| t.parse::<f64>().ok()); // dry mode reports "M", fan mode "--"

        card(ui, |ui| {
            ui.vertical_centered(|ui| {
                let line = if cloud {
                    format!("{}{}", lang.t("via_cloud"), if self.force_cloud { lang.t("via_cloud_back") } else { "" })
                } else if unit.cloud.is_some() {
                    lang.t("via_local_test").into()
                } else if st.account.is_some() {
                    lang.t("via_local_setup").into()
                } else {
                    lang.t("via_local").into()
                };
                if link(ui, &line, if cloud { ACCENT } else { DIM }) {
                    actions.push(Action::ConnectionLine);
                }
            });

            // − 24°C +, centred
            let temp = stemp.map(|t| format!("{t}")).unwrap_or_else(|| "—".into());
            let color = if on { TEXT } else { DIM };
            let big = egui::FontId::proportional(64.0);
            let temp_width = ui.painter().layout_no_wrap(temp.clone(), big.clone(), color).size().x + 30.0;
            let total = 52.0 * 2.0 + temp_width + 24.0 * 2.0;
            let row = Vec2::new(ui.available_width(), 84.0);
            ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                ui.spacing_mut().item_spacing.x = 24.0;
                let round = |label: &str| Button::new(RichText::new(label).size(24.0)).corner_radius(26).min_size(Vec2::splat(52.0));
                if ui.add_enabled(can_control && stemp.is_some(), round("−")).clicked() {
                    if let Some(t) = stemp {
                        actions.push(Action::Temp((t.round() - 1.0).clamp(TEMP_MIN, TEMP_MAX)));
                    }
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.label(RichText::new(temp).font(big).color(color));
                    ui.label(RichText::new("°C").size(22.0).color(DIM));
                });
                if ui.add_enabled(can_control && stemp.is_some(), round("+")).clicked() {
                    if let Some(t) = stemp {
                        actions.push(Action::Temp((t.round() + 1.0).clamp(TEMP_MIN, TEMP_MAX)));
                    }
                }
            });

            let power = Button::new(
                RichText::new(lang.t(if on { "power_on" } else { "power_off" }))
                    .size(16.0)
                    .strong()
                    .color(if on { ON_GREEN } else { TEXT }),
            )
            .fill(if on { ON } else { CARD })
            .corner_radius(12);
            let size = Vec2::new(ui.available_width(), 50.0);
            if ui.add_enabled_ui(can_control, |ui| ui.add_sized(size, power)).inner.clicked() {
                actions.push(Action::Apply(vec![("pow", if on { "0" } else { "1" }.into())]));
            }

            let s = &st.sensor;
            let reading = |key: &str, suffix: &str| {
                s.get(key).and_then(|v| v.parse::<f64>().ok()).map(|v| format!("{v}{suffix}"))
            };
            let mut columns = vec![(lang.t("indoor"), reading("htemp", "°")), (lang.t("outdoor"), reading("otemp", "°"))];
            if let Some(h) = reading("hhum", "%") {
                columns.push((lang.t("humidity"), Some(h)));
            }
            ui.columns(columns.len(), |cols| {
                for (col, (label, value)) in cols.iter_mut().zip(&columns) {
                    col.vertical_centered(|ui| {
                        ui.label(small(label, DIM));
                        ui.label(RichText::new(value.clone().unwrap_or_else(|| "--".into())).size(18.0));
                    });
                }
            });

            if cloud {
                ui.label(small(lang.t("cloud_readonly"), DIM));
            }
        });

        let mode = match c.get("mode").map(String::as_str) {
            Some("1") | Some("7") => "0",
            Some(m) => m,
            None => "",
        };
        card(ui, |ui| {
            ui.label(small(lang.t("h_mode"), DIM).strong());
            if let Some(m) = chips(ui, lang, &MODES, mode, can_control) {
                actions.push(Action::Apply(vec![("mode", m.into()), ("pow", "1".into())]));
            }
        });
        // Some indoor units expose no fan speed or swing: show only what the unit reports.
        if let Some(rate) = c.get("f_rate") {
            card(ui, |ui| {
                ui.label(small(lang.t("h_fan"), DIM).strong());
                if let Some(v) = chips(ui, lang, &FAN, rate, can_control) {
                    actions.push(Action::Apply(vec![("f_rate", v.into())]));
                }
            });
        }
        if let Some(dir) = c.get("f_dir") {
            card(ui, |ui| {
                ui.label(small(lang.t("h_swing"), DIM).strong());
                if let Some(v) = chips(ui, lang, &SWING, dir, can_control) {
                    actions.push(Action::Apply(vec![("f_dir", v.into())]));
                }
            });
        }
    }
}
