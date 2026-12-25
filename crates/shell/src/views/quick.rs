//! Quick settings: what the island with network, sound and battery grows into.
use super::bar::{battery_glyph, net_glyph, percent, volume_glyph};
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};
use smooth_platform::power::Mode;
use std::rc::Rc;

const W: f32 = 384.0;
const PAD: f32 = 16.0;
const TRAY_COLS: usize = 8;
/// A Bluetooth device in its list.
const DEVICE: f32 = 58.0;
/// A fact about a network, and a service for DNS.
const FACT: f32 = 28.0;
const SERVICE: f32 = 50.0;

/// The icons worth showing, by their place in the list.
pub fn tray(st: &State) -> Vec<usize> {
    st.tray.iter().enumerate().filter(|(_, i)| !i.hidden && !i.of_windows() && i.image.is_some()).map(|(i, _)| i).collect()
}
pub fn tray_icon(ui: &mut Ui, i: usize, q: Rect, size: f32) {
    let t = &ui.st.tray[i];
    let tip = if t.tip.is_empty() { tr("App in the background").to_string() } else { t.tip.replace(['\r', '\n'], " ") };
    let s = ui.spot(q, &tip, 11.0, Act::Tray(i));
    s.alt = Act::TrayMenu(i);
    s.tip = Some(tip);
    ui.picture(&IconRef::File(format!("tray:{i}")), q.center(size, size));
}
fn brightness(st: &State, ctx: Ctx) -> Option<&smooth_platform::power::Screen> {
    st.screens.iter().find(|s| s.monitor == ctx.monitor)
}

#[test]
fn brightness_never_controls_a_different_screen() {
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, polish: false };
    let mut st = State::new(Default::default(), look);
    let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
    st.screens.push(smooth_platform::power::Screen { monitor: 2, level: 0.5 });
    assert!(brightness(&st, ctx).is_none());
    st.screens.push(smooth_platform::power::Screen { monitor: 1, level: 0.3 });
    assert_eq!(brightness(&st, ctx).unwrap().level, 0.3);
}

pub fn size(st: &State, ctx: Ctx, q: Quick) -> (f32, f32) {
    let h = match q {
        Quick::Main => {
            let sliders = 1.0 + brightness(st, ctx).is_some() as u8 as f32;
            let n = tray(st).len().div_ceil(TRAY_COLS) as f32;
            PAD * 2.0 + 2.0 * 62.0 + 8.0 + 12.0 + sliders * 48.0 + 2.0 * 66.0 + 8.0 + 12.0 + if n > 0.0 { 28.0 + n * 42.0 + 8.0 } else { 0.0 } + 36.0
        }
        Quick::Wifi | Quick::Bluetooth => 470.0,
        Quick::Network => (PAD * 2.0 + 48.0 + 46.0 + about(st)).min(680.0),
        Quick::Sound => (PAD * 2.0 + 48.0 + 50.0 + mixer(st) + 46.0).min(680.0),
        Quick::Power => PAD * 2.0 + 48.0 + if st.battery.is_some() { 76.0 } else { 0.0 } + if st.mode.is_some() { 28.0 + 40.0 + 12.0 } else { 0.0 } + 28.0 + st.plans.len() as f32 * 42.0 + 44.0,
    };
    (W, h.min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui, q: Quick) {
    let a = ui.p.area().inset(PAD, PAD);
    match q {
        Quick::Main => main(ui, a),
        Quick::Wifi => wifi(ui, a),
        Quick::Network => {
            let mut a = a;
            head_to(ui, &mut a, &ui.st.wifi_at, None, Quick::Wifi);
            ui.button(a.cut_bottom(36.0), None, tr("More in Windows settings"), Kind::Normal, Act::Url("ms-settings:network-wifi".into()));
            a.cut_bottom(10.0);
            ui.scrolls(a, about(ui.st));
        }
        Quick::Bluetooth => bluetooth(ui, a),
        Quick::Sound => {
            let mut a = a;
            head(ui, &mut a, tr("Sound"), None);
            let st = ui.st;
            ui.button(a.cut_bottom(36.0), None, tr("Sound settings"), Kind::Normal, Act::Url("ms-settings:sound".into()));
            a.cut_bottom(10.0);
            let v = if st.sound.muted { 0.0 } else { st.sound.volume };
            ui.slider(a.cut_top(38.0), v, Some(volume_glyph(st)), tr("Volume"), Slide::Volume);
            a.cut_top(12.0);
            ui.scrolls(a, mixer(st));
        }
        Quick::Power => power(ui, a),
    }
}
/// How high the outputs and the apps that make sound are together.
fn mixer(st: &State) -> f32 {
    28.0 + st.sound.devices.len() as f32 * 44.0 + 44.0 + st.sound.sessions.len().max(1) as f32 * 56.0
}

fn head(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>) {
    head_to(ui, a, title, switch, Quick::Main);
}
/// With a way back to this page.
fn head_to(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>, back: Quick) {
    let mut h = a.cut_top(36.0);
    a.cut_top(12.0);

    ui.icon_button(h.cut_left(34.0).center(32.0, 32.0), g::BACK, tr("Back"), Act::Open(What::Quick(back)));
    h.cut_left(8.0);
    if let Some((on, act)) = switch {
        ui.toggle(h.cut_right(46.0), 0.0, 12.0, on, title, act);
    }
    ui.text(title, h, 15.0, 600, ui.c.text);
}

/// What is known of the network that is being looked at.
fn facts(st: &State) -> Vec<(&'static str, String)> {
    let Some(i) = st.net.info.as_ref().filter(|i| i.ssid == st.wifi_at) else { return vec![] };
    let mut v = vec![];
    if let Some(w) = st.net.networks.iter().find(|w| w.ssid == i.ssid) {
        v.push((tr("Signal"), format!("{}%", w.signal)));
        v.push((tr("Security"), if w.secure { w.security().to_string() } else { tr("None").into() }));
    }
    match i.frequency {
        0 => {}
        f @ ..3000 => v.push((tr("Band"), format!("2.4 GHz · {}", if f == 2484 { 14 } else { f.saturating_sub(2407) / 5 }))),
        f @ ..5925 => v.push((tr("Band"), format!("5 GHz · {}", f.saturating_sub(5000) / 5))),
        f => v.push((tr("Band"), format!("6 GHz · {}", (f - 5950) / 5))),
    }
    if i.interface.is_some() {
        v.push((tr("Speed"), format!("↓ {} ↑ {} Mbit/s", i.speed.0, i.speed.1)));
        v.extend(i.addresses.iter().map(|a| (if a.contains(':') { "IPv6" } else { "IPv4" }, a.clone())));
        v.push((tr("Router"), i.gateway.clone()));
        v.push(("DNS", i.dns.join(", ")));
        v.push(("MAC", i.mac.clone()));
    }
    v.retain(|f| !f.1.is_empty());
    v
}
/// How high all that is.
fn about(st: &State) -> f32 {
    let i = st.net.info.as_ref().filter(|i| i.ssid == st.wifi_at);
    let saved = i.is_some_and(|i| i.auto.is_some());
    let secure = st.net.networks.iter().any(|w| w.ssid == st.wifi_at && w.secure);
    let dns = if i.is_some_and(|i| i.interface.is_some()) { 12.0 + 28.0 + (smooth_platform::dns::SERVICES.len() + 1) as f32 * SERVICE + 48.0 } else { 0.0 };
    46.0 + if saved { 44.0 + if secure { 44.0 } else { 0.0 } } else { 0.0 } + facts(st).len() as f32 * FACT + 8.0 + dns
}

/// A wide tile: the left part switches, the arrow leads further.
#[allow(clippy::too_many_arguments)]
fn wide(ui: &mut Ui, r: Rect, glyph: char, title: &str, sub: &str, on: bool, act: Act, more: Option<Act>) {
    let c = ui.c;
    ui.p.fill(r, 17.0, if on { c.accent.alpha(0.24) } else { c.card });
    let s = ui.spot(r, &format!("{title}: {sub}"), 17.0, act);
    s.role = Role::Toggle(on);
    let mut a = r.inset(11.0, 0.0);
    let i = a.cut_left(36.0).center(36.0, 36.0);
    ui.p.circle(i.cx(), i.cy(), 18.0, if on { c.accent } else { c.track });
    ui.p.icon(glyph, i, 16.0, if on { c.on_accent } else { c.text });
    a.cut_left(10.0);
    if let Some(m) = more {
        let b = a.cut_right(22.0);
        ui.p.icon(g::RIGHT, b, 11.0, c.dim);
        ui.spot(rect(b.x - 6.0, r.y, r.right() - b.x + 6.0, r.h), &format!("{title}: {}", tr("more")), 17.0, m);
    }
    ui.text(title, rect(a.x, a.cy() - 18.0, a.w, 18.0), 13.0, 600, c.text);
    ui.text(sub, rect(a.x, a.cy() + 1.0, a.w, 16.0), 11.5, 400, c.dim);
}

fn small(ui: &mut Ui, r: Rect, glyph: char, label: &str, on: Option<bool>, act: Act) {
    let c = ui.c;
    let lit = on == Some(true);
    ui.p.fill(r, 15.0, if lit { c.accent } else { c.card });
    ui.p.icon(glyph, rect(r.x, r.y + 9.0, r.w, 24.0), 17.0, if lit { c.on_accent } else { c.text });
    ui.center(label, rect(r.x + 3.0, r.bottom() - 25.0, r.w - 6.0, 16.0), 10.8, 400, if lit { c.on_accent } else { c.dim });
    let s = ui.spot(r, label, 15.0, act);
    if let Some(v) = on {
        s.role = Role::Toggle(v);
    }
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Efficiency => tr("Efficiency"),
        Mode::Balanced => tr("Balanced"),
        Mode::Performance => tr("Performance"),
    }
}

fn main(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let n = &st.net;
    let row = a.cut_top(62.0).columns(2, 8.0);
    let name = if n.name.is_empty() { tr("Not connected") } else { &n.name };
    match n.wifi {
        Some(on) if n.wireless || n.name.is_empty() => {
            wide(ui, row[0], if on { net_glyph(st) } else { g::WIFI[0] }, "Wi-Fi", if on { name } else { tr("Off") }, on, Act::Wifi(!on), Some(Act::Open(What::Quick(Quick::Wifi))))
        }
        w => wide(
            ui,
            row[0],
            net_glyph(st),
            tr("Network"),
            name,
            n.online,
            if w.is_some() { Act::Open(What::Quick(Quick::Wifi)) } else { Act::Url("ms-settings:network".into()) },
            w.map(|_| Act::Open(What::Quick(Quick::Wifi))),
        ),
    }
    let bt = n.bluetooth.unwrap_or(false);
    let sub = match n.devices.iter().find(|d| d.connected) {
        _ if n.bluetooth.is_none() => tr("Not available"),
        _ if !bt => tr("Off"),
        Some(d) => &d.name,
        None => tr("On"),
    };
    wide(ui, row[1], g::BLUETOOTH, "Bluetooth", sub, bt, Act::Bluetooth(!bt), n.bluetooth.map(|_| Act::Open(What::Quick(Quick::Bluetooth))));
    a.cut_top(8.0);
    let row = a.cut_top(62.0).columns(2, 8.0);
    let out = st.sound.devices.iter().find(|d| d.id == st.sound.device);
    wide(
        ui,
        row[0],
        if out.is_some_and(|d| d.headphones) { g::HEADPHONES } else { g::SPEAKER },
        tr("Sound"),
        out.map_or(tr("No output"), |d| &d.name),
        !st.sound.muted && out.is_some(),
        Act::Mute,
        Some(Act::Open(What::Quick(Quick::Sound))),
    );
    let plan = st.mode.map(mode_name).or(st.plans.iter().find(|p| p.active).map(|p| p.name.as_str())).unwrap_or("");
    let saver = st.battery.is_some_and(|b| b.saver) || st.mode == Some(Mode::Efficiency);
    wide(ui, row[1], if saver { g::LEAF } else { g::SPEED }, tr("Power"), plan, saver, Act::Open(What::Quick(Quick::Power)), Some(Act::Open(What::Quick(Quick::Power))));
    a.cut_top(12.0);
    if let Some(s) = brightness(st, ui.ctx) {
        ui.slider(a.cut_top(38.0), s.level, Some(g::SUN), tr("Brightness"), Slide::Brightness(s.monitor));
        a.cut_top(10.0);
    }
    ui.slider(a.cut_top(38.0), if st.sound.muted { 0.0 } else { st.sound.volume }, Some(volume_glyph(st)), tr("Volume"), Slide::Volume);
    a.cut_top(10.0);

    let focus = st.timer.as_ref().is_some_and(|t| t.focus);
    let tiles: [(char, &str, Option<bool>, Act); 8] = [
        (g::BELL, tr("Quiet"), Some(st.cfg.alerts.do_not_disturb), Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
        (g::FOCUS, tr("Focus"), Some(focus), if focus { Act::TimerStop } else { Act::Focus }),
        (g::BRUSH, if c.dark { tr("Dark") } else { tr("Light") }, Some(c.dark), {
            let dark = c.dark;
            Act::Set(Rc::new(move |c| c.look.theme = if dark { smooth_core::config::Theme::Light } else { smooth_core::config::Theme::Dark }))
        }),
        (g::PICTURE, tr("Screenshot"), None, Act::Url("ms-screenclip:".into())),
        (g::PICKER, tr("Colour picker"), None, Act::ColorPicker),
        (g::NIGHT, tr("Night light"), None, Act::Url("ms-settings:nightlight".into())),
        (g::CAST, tr("Cast"), None, Act::Url("ms-settings-connectabledevices:devicediscovery".into())),
        (g::ACCESS, tr("Accessibility"), None, Act::Url("ms-settings:easeofaccess".into())),
    ];
    let mut it = tiles.into_iter();
    for _ in 0..2 {
        for r in a.cut_top(66.0).columns(4, 8.0) {
            if let Some((gl, l, on, act)) = it.next() {
                small(ui, r, gl, l, on, act);
            }
        }
        a.cut_top(8.0);
    }
    a.cut_top(4.0);
    let icons = tray(st);
    if !icons.is_empty() {
        ui.text(tr("In the background"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
        for row in icons.chunks(TRAY_COLS) {
            for (i, r) in row.iter().zip(a.cut_top(42.0).columns(TRAY_COLS, 0.0)) {
                tray_icon(ui, *i, r.center(38.0, 38.0), 16.0);
            }
        }
        a.cut_top(8.0);
    }
    let mut foot = a.cut_top(36.0);
    ui.icon_button(foot.cut_right(36.0), g::POWER, tr("Power"), Act::Open(What::Menu(Menu::Power)));
    ui.icon_button(foot.cut_right(36.0), g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General)));
    ui.icon_button(foot.cut_right(36.0), g::LOCK, tr("Lock"), Act::Session(Session::Lock));
    if let Some(b) = &st.battery {
        ui.p.icon(battery_glyph(b), foot.cut_left(24.0), 18.0, c.text);
        foot.cut_left(6.0);
        let left = b.minutes.map(|m| format!(" · {}", smooth_core::date::span(m as i64 * 60))).unwrap_or_default();
        ui.text(&format!("{}%{left}", b.percent), foot, 12.5, 400, c.dim);
    } else if let Some(m) = st.in_use.microphone.first() {
        ui.p.icon(g::MIC, foot.cut_left(20.0), 14.0, c.warn);
        foot.cut_left(6.0);
        ui.text(&format!("{} {}", st.app_name(m), tr("is listening")), foot, 12.5, 400, c.dim);
    }
}

fn wifi(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.wifi.unwrap_or(false);
    head(ui, &mut a, "Wi-Fi", st.net.wifi.map(|on| (on, Act::Wifi(!on))));
    let foot = a.cut_bottom(36.0);
    ui.button(foot, None, tr("Network settings"), Kind::Normal, Act::Url("ms-settings:network-wifi".into()));
    a.cut_bottom(10.0);
    if !on {
        ui.empty(a, g::WIFI[0], tr("Wi-Fi is off"), "");
    } else if st.net.blocked {
        ui.empty(rect(a.x, a.y, a.w, a.h - 40.0), g::PLACE, tr("Windows hides the network list"), tr("Allow location access for desktop apps"));
        ui.button(rect(a.cx() - 90.0, a.bottom() - 110.0, 180.0, 34.0), None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-location".into()));
    } else if st.net.networks.is_empty() {
        ui.empty(a, g::WIFI[4], tr("Looking for networks…"), "");
    } else {
        let ask = st.wifi_ask.is_some() as u8 as f32 * 46.0;
        ui.scrolls(a, st.net.networks.len() as f32 * DEVICE + ask);
    }
}

fn bluetooth(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.bluetooth.unwrap_or(false);
    head(ui, &mut a, "Bluetooth", st.net.bluetooth.map(|on| (on, Act::Bluetooth(!on))));
    let foot = a.cut_bottom(36.0);
    ui.button(foot, Some(g::ADD), tr("Devices"), Kind::Normal, Act::Url("ms-settings:bluetooth".into()));
    a.cut_bottom(10.0);
    if !on {
        ui.empty(a, g::BLUETOOTH, tr("Bluetooth is off"), "");
    } else if st.net.devices.is_empty() {
        ui.empty(a, g::BLUETOOTH, tr("No paired devices"), "");
    } else {
        ui.scrolls(a, st.net.devices.len() as f32 * DEVICE);
    }
}

fn power(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    head(ui, &mut a, tr("Power"), None);
    if let Some(b) = &st.battery {
        let mut r = a.cut_top(64.0);
        a.cut_top(12.0);
        ui.card(r);
        r = r.inset(16.0, 0.0);
        let ring = r.cut_left(44.0);
        let col = if b.percent <= 15 && !b.plugged { c.bad } else { c.good };
        ui.p.ring(ring.cx(), ring.cy(), 18.0, 4.5, b.percent as f32 / 100.0, col, c.track);
        r.cut_left(12.0);
        ui.text(&format!("{}%", b.percent), rect(r.x, r.cy() - 21.0, r.w, 22.0), 17.0, 600, c.text);
        let sub = if b.charging {
            tr("Charging").to_string()
        } else if b.plugged {
            tr("Plugged in").to_string()
        } else {
            b.minutes.map_or(tr("On battery").to_string(), |m| format!("{} {}", smooth_core::date::span(m as i64 * 60), tr("left")))
        };
        ui.text(&sub, rect(r.x, r.cy() + 2.0, r.w, 18.0), 12.5, 400, c.dim);
    }
    if let Some(m) = st.mode {
        ui.text(tr("Mode"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
        let items: Vec<_> = [Mode::Efficiency, Mode::Balanced, Mode::Performance].into_iter().map(|x| (mode_name(x).to_string(), x == m, Act::Mode(x))).collect();
        ui.segments(a.cut_top(40.0), &items);
        a.cut_top(12.0);
    }
    ui.text(tr("Plan"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
    for p in &st.plans {
        let r = a.cut_top(42.0).inset(0.0, 2.0);
        choice(ui, r, &p.name, p.active, Act::Plan(p.id));
    }
    a.cut_top(8.0);
    ui.button(a.cut_top(36.0), None, tr("Power settings"), Kind::Normal, Act::Url("ms-settings:powersleep".into()));
}

fn choice(ui: &mut Ui, r: Rect, label: &str, on: bool, act: Act) {
    let c = ui.c;
    ui.p.fill(r, 12.0, if on { c.accent.alpha(0.22) } else { c.card });
    let mut a = r.inset(14.0, 0.0);
    if on {
        ui.p.icon(g::CHECK, a.cut_right(20.0), 13.0, c.accent);
    }
    ui.text(label, a, 13.0, if on { 600 } else { 400 }, c.text);
    ui.spot(r, label, 12.0, act).role = Role::Radio(on);
}

pub fn body(ui: &mut Ui, q: Quick) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    match q {
        Quick::Wifi => {
            for w in &st.net.networks {
                let r = a.cut_top(DEVICE).inset(0.0, 3.0);
                ui.p.fill(r, 14.0, if w.connected { c.accent.alpha(0.22) } else { c.card });
                let joining = !w.connected && st.net.joining.as_deref() == Some(&w.ssid);
                let failed = !joining && !w.connected && st.net.failed.as_deref() == Some(&w.ssid);
                let what = match w {
                    _ if joining => tr("Connecting…"),
                    _ if failed => tr("Could not connect"),
                    w if w.connected => tr("Connected"),
                    w if w.known => tr("Saved"),
                    w if w.secure => tr("Secured"),
                    _ => tr("Open to everybody"),
                };
                let join = Act::Connect(w.ssid.clone(), w.secure && !w.known);
                let s = ui.spot(r, &w.ssid, 14.0, if w.connected { Act::Network(w.ssid.clone()) } else { join.clone() });
                s.role = Role::Radio(w.connected);
                s.alt = Act::Open(What::Menu(Menu::Wifi(w.ssid.clone())));
                s.detail = what.into();
                let mut r = r.inset(14.0, 0.0);
                ui.p.icon(g::WIFI[(w.signal as usize / 25).clamp(1, 4)], r.cut_left(20.0), 16.0, if w.connected { c.accent } else { c.text });
                r.cut_left(12.0);
                let more = r.cut_right(26.0);
                ui.icon_button(more.center(28.0, 28.0), g::SETTINGS, &format!("{}: {}", tr("Settings"), w.ssid), Act::Network(w.ssid.clone()));
                r.cut_right(6.0);
                if !joining && st.wifi_ask.as_deref() != Some(&w.ssid) {
                    let (label, kind, act) = if w.connected { (tr("Disconnect"), Kind::Normal, Act::Disconnect) } else { (tr("Connect"), Kind::Primary, join) };
                    let wide = ui.p.measure(label, 13.0, 600) + 28.0;
                    ui.button(r.cut_right(wide).center(wide, 30.0), None, label, kind, act).label = format!("{label}: {}", w.ssid);
                    r.cut_right(8.0);
                }
                ui.text(&w.ssid, rect(r.x, r.cy() - 19.0, r.w, 20.0), 13.0, 600, c.text);
                let mut sub = rect(r.x, r.cy() + 1.0, r.w, 16.0);
                if w.secure {
                    ui.p.icon(g::LOCK, sub.cut_left(11.0), 10.0, c.faint);
                    sub.cut_left(5.0);
                }
                ui.text(what, sub, 11.5, 400, if failed { c.warn } else { c.dim });
                if st.wifi_ask.as_deref() == Some(&w.ssid) {
                    let mut f = a.cut_top(46.0).inset(0.0, 4.0);
                    ui.button(f.cut_right(90.0), None, tr("Connect"), Kind::Primary, Act::Submit(Field::WifiPassword));
                    f.cut_right(8.0);
                    let eye = f.cut_right(36.0);
                    f.cut_right(4.0);
                    ui.field(f, Field::WifiPassword, tr("Password"), Some(g::KEY), 13.0);
                    let (glyph, label) = if st.peek { (g::HIDE, tr("Hide the password")) } else { (g::EYE, tr("Show the password")) };
                    ui.icon_button(eye.center(34.0, 34.0), glyph, label, Act::Peek);
                }
            }
        }
        Quick::Network => {
            let at = &st.wifi_at;
            let w = st.net.networks.iter().find(|w| w.ssid == *at);
            let i = st.net.info.as_ref().filter(|i| i.ssid == *at);
            let auto = i.and_then(|i| i.auto);
            let mut row = a.cut_top(46.0).inset(0.0, 4.0);
            if auto.is_some() {
                let l = tr("Forget");
                ui.button(row.cut_right((row.w - 8.0) / 2.0), Some(g::DELETE), l, Kind::Normal, Act::Forget(at.clone()));
                row.cut_right(8.0);
            }
            if w.is_some_and(|w| w.connected) {
                ui.button(row, None, tr("Disconnect"), Kind::Normal, Act::Disconnect);
            } else if st.net.joining.as_ref() == Some(at) {
                ui.center(tr("Connecting…"), row, 13.0, 400, c.dim);
            } else {
                ui.button(row, None, tr("Connect"), Kind::Primary, Act::Connect(at.clone(), w.is_some_and(|w| w.secure && !w.known)));
            }
            if let Some(on) = auto {
                let r = a.cut_top(44.0).inset(4.0, 2.0);
                ui.text(tr("Connect automatically"), r, 13.0, 400, c.text);
                ui.toggle(r, 0.0, 12.0, on, tr("Connect automatically"), Act::AutoJoin(at.clone(), !on));
                if w.is_some_and(|w| w.secure) {
                    let mut r = a.cut_top(44.0).inset(4.0, 2.0);
                    let seen = i.and_then(|i| i.password.as_deref());
                    let (glyph, label) = if seen.is_some() { (g::HIDE, tr("Hide the password")) } else { (g::EYE, tr("Show the password")) };
                    ui.icon_button(r.cut_right(36.0).center(34.0, 34.0), glyph, label, Act::SavedPassword);
                    if let Some(p) = seen.filter(|p| !p.is_empty()) {
                        ui.icon_button(r.cut_right(36.0).center(34.0, 34.0), g::COPY, tr("Copy"), Act::Copy(p.into()));
                    }
                    ui.text(tr("Password"), r.cut_left(90.0), 13.0, 400, c.text);
                    let shown = match seen {
                        None => "••••••••",
                        Some("") => tr("Windows does not tell"),
                        Some(p) => p,
                    };
                    ui.right(shown, r.inset(6.0, 0.0), 13.0, 400, c.dim);
                }
            }
            for (name, value) in facts(st) {
                let mut r = a.cut_top(FACT).inset(4.0, 0.0);
                ui.text(name, r.cut_left(80.0), 12.5, 400, c.dim);
                ui.right(&value, r, 12.5, 400, c.text);
            }
            a.cut_top(8.0);
            let Some(i) = i.filter(|i| i.interface.is_some()) else { return };
            a.cut_top(12.0);
            ui.text(tr("DNS for this network"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            let now = smooth_platform::dns::service(&i.chosen).map(|s| s.name);
            let mut service = |ui: &mut Ui, name: &str, about: &str, on: bool, servers: Vec<std::net::IpAddr>| {
                let r = a.cut_top(SERVICE).inset(0.0, 2.0);
                ui.p.fill(r, 12.0, if on { c.accent.alpha(0.22) } else { c.card });
                let act = if on { Act::None } else { Act::Dns(name.into(), servers) };
                let s = ui.spot(r, name, 12.0, act);
                s.role = Role::Radio(on);
                s.detail = about.into();
                let mut r = r.inset(14.0, 0.0);
                if on {
                    ui.p.icon(g::CHECK, r.cut_right(20.0), 13.0, c.accent);
                }
                ui.text(name, rect(r.x, r.cy() - 18.0, r.w, 19.0), 13.0, if on { 600 } else { 400 }, c.text);
                ui.text(about, rect(r.x, r.cy() + 1.0, r.w, 16.0), 11.5, 400, c.dim);
            };
            service(ui, tr("Automatic"), tr("What the router says"), i.chosen.is_empty(), vec![]);
            for s in &smooth_platform::dns::SERVICES {
                let about = format!("{} · {}", tr(s.about), s.servers[0]);
                service(ui, s.name, &about, now == Some(s.name), s.servers.iter().filter_map(|a| a.parse().ok()).collect());
            }
            let mut f = a.cut_top(48.0).inset(0.0, 5.0);
            ui.button(f.cut_right(70.0), None, tr("Use"), Kind::Normal, Act::Submit(Field::Dns));
            f.cut_right(8.0);
            let own = if now.is_none() && !i.chosen.is_empty() { i.chosen.join(", ") } else { tr("Your own: 1.1.1.1, 8.8.8.8").into() };
            ui.field(f, Field::Dns, &own, Some(g::GLOBE), 13.0);
        }
        Quick::Bluetooth => {
            for d in &st.net.devices {
                let r = a.cut_top(DEVICE).inset(0.0, 3.0);
                ui.p.fill(r, 14.0, if d.connected { c.accent.alpha(0.22) } else { c.card });
                let busy = st.net.pairing.as_ref().filter(|p| p.0 == d.id).map(|p| p.1);
                // It may have come by itself since.
                let missed = busy.is_none() && !d.connected && st.net.missed.as_deref() == Some(&d.id);
                let what = match busy {
                    Some(true) => tr("Connecting…"),
                    Some(false) => tr("Disconnecting…"),
                    None if missed => tr("No answer. Is it on and near?"),
                    None if d.connected => tr("Connected"),
                    None if !d.audio => tr("Connects by itself when it is on"),
                    None => tr("Paired"),
                };
                // What makes no sound cannot be asked; Windows has more to say about it.
                let act = if !d.audio {
                    Act::Url("ms-settings:bluetooth".into())
                } else if busy.is_some() {
                    Act::None
                } else {
                    Act::Device(d.id.clone(), !d.connected)
                };
                ui.spot(r, &d.name, 14.0, act.clone()).detail = what.into();
                let mut r = r.inset(14.0, 0.0);
                ui.p.icon(if d.audio { g::HEADPHONES } else { g::BLUETOOTH }, r.cut_left(20.0), 16.0, if d.connected { c.accent } else { c.text });
                r.cut_left(12.0);
                if d.audio {
                    let (label, kind) = if d.connected { (tr("Disconnect"), Kind::Normal) } else { (tr("Connect"), Kind::Primary) };
                    let w = ui.p.measure(label, 13.0, 600) + 28.0;
                    let b = r.cut_right(w);
                    if busy.is_none() {
                        ui.button(b.center(w, 30.0), None, label, kind, act).label = format!("{label}: {}", d.name);
                    }
                    r.cut_right(8.0);
                }
                if let Some(b) = d.battery {
                    ui.right(&format!("{b}%"), r.cut_right(40.0), 12.5, 600, c.dim);
                    r.cut_right(6.0);
                }
                ui.text(&d.name, rect(r.x, r.cy() - 19.0, r.w, 20.0), 13.0, 600, c.text);
                ui.text(what, rect(r.x, r.cy() + 1.0, r.w, 16.0), 11.5, 400, if missed { c.warn } else { c.dim });
            }
        }
        Quick::Sound => {
            ui.text(tr("Play through"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            for d in &st.sound.devices {
                let r = a.cut_top(44.0).inset(0.0, 2.0);
                choice(ui, r, &d.name, d.id == st.sound.device, Act::Output(d.id.clone()));
            }
            a.cut_top(12.0);
            ui.text(tr("Apps"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            a.cut_top(4.0);
            if st.sound.sessions.is_empty() {
                ui.text(tr("Nothing is playing"), a.cut_top(40.0).inset(4.0, 0.0), 13.0, 400, c.faint);
            }
            for s in &st.sound.sessions {
                let mut r = a.cut_top(56.0).inset(4.0, 2.0);
                let name = if s.exe.is_empty() { tr("System sounds").to_string() } else { st.app_name(&s.exe) };
                let i = r.cut_left(32.0).center(30.0, 30.0);
                if s.exe.is_empty() {
                    ui.p.icon(g::SPEAKER, i, 18.0, c.dim);
                } else {
                    ui.picture(&IconRef::App(s.exe.clone()), i);
                }
                ui.spot(i, &format!("{} {name}", if s.muted { tr("Unmute") } else { tr("Mute") }), 9.0, Act::MuteApp(s.exe.clone(), !s.muted)).role = Role::Toggle(s.muted);
                r.cut_left(12.0);
                let mut top = r.cut_top(24.0);
                ui.right(&if s.muted { tr("Muted").to_string() } else { percent(s.volume) }, top.cut_right(64.0), 11.5, 400, c.dim);
                ui.text(&name, top, 12.5, 600, c.text);
                let line = r.cut_top(18.0);
                let v = if s.muted { 0.0 } else { s.volume };
                let b = rect(line.x, line.cy() - 3.0, line.w, 6.0);
                ui.p.fill(b, 3.0, c.track);
                ui.p.fill(rect(b.x, b.y, (b.w * v).max(6.0), 6.0), 3.0, c.accent);
                ui.p.circle(b.x + 6.0 + (b.w - 12.0) * v, b.cy(), 7.0, c.accent.mix(c.text, 0.35));
                let s = ui.spot(line, &name, 0.0, Act::Slide(Slide::App(s.exe.clone())));
                s.role = Role::Slider;
                s.glow = None;
                s.value = v;
            }
        }
        _ => {}
    }
}
