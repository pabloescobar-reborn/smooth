//! The program: one thread that waits, hears what happened, changes the state and repaints
//! what the change touched. Between events it sleeps.
use crate::icons::FACE;
use crate::jobs::{self, Link, Loader, Msg, StatsAsk};
use crate::overlay::{in_the_middle, Overlay, Panel, Scene, Shown, Side, Slot};
use crate::state::*;
use crate::surface::{Place, Poke, LEAP};
use crate::ui::g;
use crate::update::Answer;
use crate::views::topic;
use crate::win::{self, Call, Ev};
use smooth_compose::{Bitmap, Gfx};
use smooth_core::agents::{Agent, Phase};
use smooth_core::bubble::{Bubble, Level};
use smooth_core::color::{Color, Palette};
use smooth_core::config::{Agents, Config, DiskShows, Edge, Glass, Hide, Island, MotionSpeed, MotionStyle, Seat, Theme};
use smooth_core::devices::{self as gear, Wanted};
use smooth_core::edit::TextBox;
use smooth_core::i18n::tr;
use smooth_core::lyrics::{self, Song};
use smooth_core::release::{Memory, News, Version};
use smooth_core::stash::StashKind;
use smooth_core::store::{self, KeptTimer};
use smooth_core::usage::{self, Turn};
use smooth_core::{rect, Rect};
use smooth_motion::{Motion, Speed, Style};
use smooth_platform as os;
use smooth_platform::{audio, devices, keys, media, net, notify, power, taskbar, tray, util, wins};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Things that happen at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    Minute,
    Power,
    Second,
    Stats,
    /// Something the pill shows has run out.
    Pill,
    Windows,
    /// Is anything covering a screen?
    Look,
    Cover,
    Tip,
    /// The pointer left a preview.
    Unhover,
    /// The pointer has rested on a preview or on the desktop button: let the windows step aside.
    Peek,
    /// Nothing has come of what was started.
    Passing,
    /// Has the Start menu of Windows made way for ours?
    Claim,
    /// Put what was chosen where the user was writing.
    Paste,
    /// The picture of a screenshot reaches the pill.
    Land,
    /// What is being dragged hangs straight again.
    Level,
    Reveal,
    /// Is the window on the pointer still wanted there?
    Haul,
    /// Something from another program is held over an app: bring its window.
    Bring,
    /// Icons of what is being started hop again.
    Hop,
    Switcher,
    Apps,
    Files,
    Towns,
    /// The next line of the song.
    Line,
    /// Ask for the words of what has been playing for a moment.
    Lyrics,
    NightLight,
    NightLightRead,
    Rescan,
    Weather,
    Calendars,
    Github,
    Limits,
    Agents,
    /// Is there a new version?
    Update,
    /// What an update has left behind can go.
    Clean,
    Save,
    Restyle,
    /// The same for the bars only. The window of the settings has nothing to do with them.
    Dress,
    Display,
    /// The windows may have lost their live glass for good.
    Renew,
    Trim,
    /// The second click of a double click on a tray icon did not come.
    TrayClick,
    /// A bar needs more or less room than before.
    Reserve,
    /// Pictures have arrived.
    Icons,
    /// Get the pictures of all apps, before anybody scrolls to them.
    Preload,
    /// A list has come to rest.
    Rest,
    /// Is the menu of a background program still open?
    Lent,
}
/// How long such a program may take to open its menu.
const LENT: Duration = Duration::from_millis(1200);

/// How often painting is tried again after it failed, with twice the time in between each time: a minute in all. After
/// that it waits for something that has everything painted.
const PAINT_AGAIN: u32 = 8;
/// After this many failures the taskbar comes back while we keep trying.
const GIVE_BACK: u32 = 3;
/// How long a login code is offered.
const CODE: Duration = Duration::from_secs(45);
/// How often to look for a new version, in milliseconds.
const LOOK: u64 = 6 * 60 * 60_000;

const CONFIG: &str = "config.toml";
const TODOS: &str = "todos.json";
const OWN: &str = "events.json";
const STASH: &str = "stash.json";
const SCREEN: &str = "screen.json";
const HABITS: &str = "habits.json";

/// What must be written to disk.
#[derive(Default)]
pub struct Unsaved {
    pub config: bool,
    pub todos: bool,
    pub own: bool,
    pub stash: bool,
    pub screen: bool,
    pub habits: bool,
}

/// Something is being started. Until its window comes, the keyboard stays where it was, and that may be
/// with us. Windows lets the new window have it only sometimes: not after the next key, and that is
/// already the release of Enter; and not if a program hands the work to a copy that is running, as browsers do.
struct Passing {
    /// Who had the keyboard at the start, and who gets it back if nothing comes.
    holder: isize,
    before: isize,
    /// The windows that were open then.
    known: Vec<isize>,
}

pub struct Services {
    pub audio: Sender<audio::Cmd>,
    pub media: Sender<media::Cmd>,
    pub net: Sender<net::Cmd>,
    pub devices: Sender<devices::Cmd>,
    /// While something needs them.
    pub notes: Option<Sender<notify::Cmd>>,
    pub light: Sender<power::Cmd>,
    pub power: Sender<power::Pick>,
    pub stats: Sender<StatsAsk>,
    pub clips: Sender<()>,
    pub loader: Loader,
}
impl Services {
    pub fn notes(&self, c: notify::Cmd) {
        if let Some(to) = &self.notes {
            let _ = to.send(c);
        }
    }
}

/// How it was started.
#[derive(Clone, Copy, Default)]
pub struct Run {
    /// Beside the Windows taskbar: no keys taken, nothing hidden.
    pub trial: bool,
    /// Never take the keyboard; for automatic checks.
    pub hands_off: bool,
    /// Only on these screens: the first is bit 0. None of them means whatever the settings say.
    pub screens: u32,
}

/// The sound Windows has for a message.
fn chime() {
    unsafe {
        let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
    }
}

pub struct App {
    pub gfx: Rc<Gfx>,
    pub st: State,
    pub motion: Motion,
    pub run: Run,
    pub link: Link,
    rx: Receiver<Msg>,
    host: isize,
    pub to: Services,
    pub screens: Vec<Overlay>,
    pub shown: Shown,
    pub dirty: u32,
    timers: Vec<(Tick, Instant)>,
    pub night_light: smooth_core::night_light::Switch,
    pub unsaved: Unsaved,
    writer: store::Writer,
    lister: wins::Lister,
    walls: HashMap<isize, Rc<Bitmap>>,
    /// How full each limit was at the last look: account, limit, length.
    used_up: HashMap<(String, String, i64), f32>,
    /// Songs whose words were asked for.
    songs: HashMap<String, Vec<Song>>,
    /// When T3 Code last wrote something.
    agents_at: Option<(u64, std::time::SystemTime)>,
    /// Whether they are being watched, and which of them were spoken about.
    batteries: (bool, smooth_core::devices::Warner),
    // The pointer and the keyboard.
    pub hover: Option<(isize, Slot, Option<Place>)>,
    /// Where it is, on which input window.
    pub pointer: Option<(isize, f32, f32)>,
    /// Where the last event had it, on the desktop.
    pub last: (i32, i32),
    /// Cursor position when the switcher opened; hover selection waits until it moves.
    pub switch_cursor: Option<(i32, i32)>,
    /// Parts of a wheel step not used yet.
    pub turned: i32,
    /// When a list was last pulled, and whether by a wheel with notches.
    pub pulled: Option<(Instant, bool)>,
    pub month_wheel: smooth_core::date::MonthWheel,
    pub grab: crate::input::Grab,
    pub focus_tray: bool,
    pub focus: Option<(isize, Slot, Place)>,
    /// What the place with the focus is called.
    pub focus_name: String,
    /// The last key pressed what has the focus, so the letter it makes is not for the field.
    pub key_used: bool,
    /// The panel was opened by pointing, so it leaves with the pointer and never takes the keyboard.
    pub soft: bool,
    /// The window of the settings has the keyboard.
    pub at_desk: bool,
    /// What the windows have stepped aside for.
    pub peeked: Option<smooth_core::peek::Target>,
    /// Whose keyboard it was before a panel took it.
    pub before: isize,
    active: bool,
    passing: Option<Passing>,
    /// While ours takes the place of the Start menu of Windows: how often the keyboard was asked for, and for how many
    /// looks in a row it has been here.
    pub claiming: Option<(u32, u32)>,
    // The world outside.
    /// Screens covered by something that is full screen, and those where a window reaches the bar.
    pub covered: Vec<isize>,
    reached: Vec<(isize, Edge)>,
    /// The screen where the pointer called the bar back.
    pub revealed: Option<(isize, Edge)>,
    pub game: bool,
    visible: bool,
    /// The player whose sound moves the bars.
    listening: Option<String>,
    watching_audio: bool,
    used: (String, i64),
    /// The last notification shown, and when.
    said: (String, Instant),
    /// How many times in a row the screens could not be set up.
    failed: u32,
    /// How often in a row not everything could be painted.
    unpainted: u32,
    pub tray_hover: tray::Hover,
    pub tray_click: Option<(usize, Instant)>,
    /// A background program whose menu is open next to a panel, and since when.
    pub lent: Option<(u32, Instant)>,
    /// A program in the background was clicked and may have a menu open; whose keyboard it was before.
    /// Which program that was comes second.
    pub guest: Option<(isize, u32)>,
    /// Apps being started, how many windows each had before, and how many hops are left.
    starting: Vec<(String, usize, u32)>,
    pub switch_all: Vec<isize>,
    pub switch_screen: Option<isize>,
    /// The windows by when they were used, the last one first. Also those that are in no list right now, because they
    /// are on another virtual desktop.
    pub recent: Vec<isize>,
    // What was copied; see `clips`.
    pub pasting: Option<crate::clips::Pasting>,
    pub flight: Option<crate::clips::Flight>,
    pub shots: smooth_core::stash::ShotOffers,
    /// What Windows shows the volume in, and whether the pill does it instead.
    bubble: (isize, Bubble),
    /// The last version of a screenshot that is being drawn on.
    pub sketch: Option<u64>,
    /// What is being dragged into another program.
    pub taking: Option<crate::clips::Taking>,
    /// The app or the window that something from another program is held over.
    pub under: Option<crate::input::Under>,
    /// Bring what is selected into view after the next painting.
    pub reveal: bool,
    apps_at: Option<Instant>,
    /// How long to wait before each further look at them, the next one last.
    apps_again: Vec<u64>,
    /// About updates, from one run to the next.
    memory: Memory,
    /// The pins the order of the apps was made for.
    pins_were: Vec<String>,
    /// Last known Recycle Bin item count and animation state.
    recycle_count: Option<i64>,
    bin_watched: bool,
    pub recycle_hovered: bool,
    pub recycle_gulped_at: Option<Instant>,
    quit: bool,
}

pub fn file(name: &str) -> PathBuf {
    util::data_dir().join(name)
}

/// What a song is remembered by.
fn song_key(t: &media::Track) -> String {
    format!("{}\n{}", t.title, t.artist)
}

fn power_source_changed(before: Option<power::Battery>, after: Option<power::Battery>) -> bool {
    before.map(|b| (b.plugged, b.saver)) != after.map(|b| (b.plugged, b.saver))
}

/// The names of the apps that share a program with others, for `tasks::match_window`.
fn shared(apps: &[os::apps::App]) -> Vec<&str> {
    apps.iter().map(|a| if a.shared { a.name.as_str() } else { "" }).collect()
}

impl App {
    pub fn new(run: Run) -> Result<App> {
        let _ = std::fs::create_dir_all(util::data_dir());
        let cfg = Config::load(&file(CONFIG));
        let look = util::system_look();
        win::register()?;
        let host = win::host()?;
        let (link, rx) = Link::new(host);
        let gfx = Gfx::new()?;
        gfx.shared.set_family(&cfg.look.font);
        let mut st = State::new(cfg, look);
        st.user = util::user_name();
        st.me = smooth_platform::account::who();
        st.todos = store::load(&file(TODOS));
        st.own = store::load(&file(OWN));
        st.stash = store::load(&file(STASH));
        st.screen = store::load(&file(SCREEN));
        st.habits = store::load(&file(HABITS));
        st.battery = power::battery();
        st.claude_ready = crate::install::claude_ready();
        st.autostart = crate::install::autostart();
        let to = Services {
            audio: audio::start(link.post(Msg::Sound)),
            media: media::start(link.post(Msg::Track), link.post(Msg::Players)),
            net: net::start(link.post(Msg::Net)),
            devices: devices::start(link.post(Msg::Devices)),
            notes: st.cfg.reads_notifications().then(|| notify::start(link.post(Msg::Notes))),
            light: power::brightness(link.post(Msg::Screens)),
            power: power::schemes(link.post(Msg::Schemes), link.post(Msg::PowerFailed)),
            stats: jobs::stats(&link),
            clips: jobs::clips(&link),
            loader: Loader::new(&link),
        };
        let _ = to.devices.send(devices::Cmd::ListenOnly(st.cfg.batteries.listen_only));
        let writer = {
            let link = link.clone();
            store::Writer::new(move |p| link.send(Msg::NotSaved(p.to_path_buf())))
        };
        let mut a = App {
            gfx,
            st,
            motion: Motion::default(),
            run,
            link,
            rx,
            host,
            to,
            screens: vec![],
            shown: Shown::default(),
            dirty: topic::ALL,
            timers: vec![],
            night_light: Default::default(),
            unsaved: Unsaved::default(),
            writer,
            lister: wins::Lister::default(),
            walls: HashMap::new(),
            used_up: HashMap::new(),
            songs: HashMap::new(),
            agents_at: None,
            batteries: (false, Default::default()),
            hover: None,
            pointer: None,
            last: (0, 0),
            switch_cursor: None,
            key_used: false,
            turned: 0,
            pulled: None,
            month_wheel: Default::default(),
            grab: crate::input::Grab::None,
            focus_tray: false,
            focus: None,
            focus_name: String::new(),
            soft: false,
            at_desk: false,
            peeked: None,
            before: 0,
            passing: None,
            claiming: None,
            active: false,
            covered: vec![],
            reached: vec![],
            revealed: None,
            game: false,
            visible: true,
            listening: None,
            watching_audio: false,
            used: (String::new(), util::now()),
            said: (String::new(), Instant::now()),
            failed: 0,
            unpainted: 0,
            tray_hover: tray::Hover::default(),
            tray_click: None,
            lent: None,
            guest: None,
            starting: vec![],
            switch_all: vec![],
            switch_screen: None,
            recent: vec![],
            pasting: None,
            flight: None,
            shots: Default::default(),
            bubble: Default::default(),
            sketch: None,
            taking: None,
            under: None,
            reveal: false,
            apps_at: None,
            apps_again: vec![],
            memory: store::load(&crate::update::memory_file()),
            pins_were: vec![],
            recycle_count: None,
            bin_watched: false,
            recycle_hovered: false,
            recycle_gulped_at: None,
            quit: false,
        };
        a.tidy();
        if a.st.stash.forget_codes() {
            a.unsaved.stash = true;
            a.after(Tick::Save, 1000);
        }
        a.look();
        a.windows();
        a.build()?;
        // take_over reserves space after asking Explorer to hide its bar. Reserving it
        // in build would queue a strip helper per screen ahead of that request.
        a.take_over();
        // Everything else arrives while the bar is already there.
        wins::watch(a.link.post(Msg::Windows));
        os::privacy::watch(a.link.post(Msg::InUse));
        os::apps::watch(a.link.post(|()| Msg::AppsChanged));
        a.refresh_apps();
        a.wallpaper();
        a.power();
        let _ = a.to.light.send(power::Cmd::Refresh);
        let now = Instant::now();
        for t in [Tick::Minute, Tick::Weather, Tick::Calendars, Tick::Github, Tick::Limits, Tick::Agents, Tick::Look] {
            a.at(t, now);
        }
        a.arrived();
        if !run.trial {
            util::thread("autostart", crate::install::mend_autostart);
        }
        if !a.st.cfg.general.welcomed && !run.hands_off {
            a.open(What::Welcome(0), None, None);
        }
        Ok(a)
    }

    // Time.

    /// Do this at `when`; an earlier appointment is kept.
    pub fn at(&mut self, t: Tick, when: Instant) {
        match self.timers.iter_mut().find(|x| x.0 == t) {
            Some(x) => x.1 = x.1.min(when),
            None => self.timers.push((t, when)),
        }
    }
    pub fn after(&mut self, t: Tick, ms: u64) {
        self.at(t, Instant::now() + Duration::from_millis(ms));
    }
    /// Do this `ms` from now, however often it was asked for before.
    pub fn later(&mut self, t: Tick, ms: u64) {
        self.cancel(t);
        self.after(t, ms);
    }
    pub fn cancel(&mut self, t: Tick) {
        self.timers.retain(|x| x.0 != t);
    }
    pub fn waiting(&self, t: Tick) -> bool {
        self.timers.iter().any(|x| x.0 == t)
    }

    pub fn main_loop(&mut self) {
        while !self.quit {
            let next = self.settle();
            // The compositor sends what was changed from inside `GetMessageW`. Waiting in any
            // other way, however similar, leaves its changes lying around until something else happens.
            unsafe {
                let mut m = MSG::default();
                let due = next.is_some_and(|t| t <= Instant::now());
                if !due {
                    let ms = next.map_or(60_000, |t| t.saturating_duration_since(Instant::now()).as_millis().min(60_000) as u32 + 1);
                    SetTimer(Some(util::hwnd(self.host)), 1, ms, None);
                    if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                        self.quit = true;
                    }
                    // Without this the key that wakes us up types nothing.
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT {
                        self.quit = true;
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            while let Some(e) = win::next() {
                self.event(e);
            }
            self.link.awake();
            while let Ok(m) = self.rx.try_recv() {
                self.message(m);
            }
            let now = Instant::now();
            let due: Vec<Tick> = self.timers.iter().filter(|t| t.1 <= now).map(|t| t.0).collect();
            for t in due {
                self.cancel(t);
                self.tick(t);
            }
        }
        self.leave();
    }

    /// Repaint what changed and find out when something happens next.
    fn settle(&mut self) -> Option<Instant> {
        // Whatever took the preview away (a click, a key, the window closing), the desktop comes back with it.
        if self.peek_lost() {
            self.peek(None);
        }
        // A low battery that could not be mentioned: whatever ends the quiet wakes the loop, so nothing has
        // to watch for it. And the pill says one thing at a time.
        let free = self.st.toast.as_ref().is_none_or(|t| t.until <= Instant::now());
        if self.batteries.0 && self.batteries.1.waiting() && free && self.may_say() {
            self.battery_news();
        }
        if self.dirty != 0 {
            let arranging = self.panel() == Some(&What::Arrange);
            if self.st.arranging != arranging {
                self.st.arranging = arranging;
                self.dirty = topic::ALL;
            }
            self.aside();
            // Numbers can wait until a list has come to rest.
            let later = if self.waiting(Tick::Rest) { self.dirty & topic::STATS } else { 0 };
            let dirty = std::mem::replace(&mut self.dirty, later) & !later;
            if dirty != 0 {
                self.refresh(dirty);
            }
        }
        let now = Instant::now();
        let mut next = None::<Instant>;
        for s in &mut self.screens {
            if let Some(t) = s.tick(now) {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        }
        self.timers.iter().map(|t| t.1).chain(next).min()
    }

    fn refresh(&mut self, dirty: u32) {
        let mut failed = false;
        let mut whole = dirty == topic::ALL;
        for s in &mut self.screens {
            failed |= s.refresh(&self.st, self.motion, &self.shown, dirty).is_err();
        }
        // The graphics device can be taken away at any time: a driver update, a crash, sleep.
        if failed && self.gfx.recover() {
            for s in &mut self.screens {
                s.recover_thumbs();
            }
            self.restyle();
            (failed, whole) = (false, true);
            for s in &mut self.screens {
                failed |= s.refresh(&self.st, self.motion, &self.shown, topic::ALL).is_err();
            }
        }
        if !failed {
            // Others may have been painted while the one that failed was not asked.
            if whole {
                self.unpainted = 0;
            }
        } else if self.unpainted < PAINT_AGAIN {
            // What has changed is forgotten by now, and a page may be half done, so everything starts over.
            self.after(Tick::Restyle, 250 << self.unpainted);
            self.unpainted += 1;
        }
        self.take_off();
        if std::mem::take(&mut self.reveal) {
            if let Some((n, slot)) = self.front() {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| {
                    let what = s.what.clone();
                    s.page.reveal(cx, &what)
                });
            }
        }
        self.fetch();
        self.check_focus();
        self.demand();
        // Where a window shrinks to: its icon, if that can be seen on its screen, or else on the only one with a bar.
        let replace = !self.run.trial && self.st.cfg.general.replace_taskbar && self.visible && !self.game;
        win::minimize_targets(self.st.wins.iter().filter(|_| replace).filter_map(|w| {
            let screen = self.bars().find(|s| s.m.id == w.monitor).or(self.bars().next())?;
            Some((w.hwnd, screen.minimize_rect(self.st.owner.get(&w.hwnd)?)?))
        }));
        crate::uia::publish(self);
    }
    /// Load the pictures somebody has asked for.
    fn fetch(&mut self) {
        let wanted: Vec<String> = self.st.wanted.borrow_mut().drain().collect();
        if !wanted.is_empty() {
            self.thin_out();
        }
        for k in wanted {
            // Remember that it is on its way, or it would be asked for with every repaint.
            if self.st.icons.borrow_mut().insert(k.clone(), None).is_none() {
                let window = self.st.tasks.iter().find(|t| t.id == k).and_then(|t| t.windows.first().copied());
                self.to.loader.load(k, window);
            }
        }
    }
    /// Is that the menu of the program whose icon was clicked last? Its windows are on the bar, its menu is not.
    fn guest_in_front(&self) -> bool {
        let Some((_, pid)) = self.guest else { return false };
        let front = wins::foreground();
        front != 0 && !self.is_bar(front) && !self.st.owner.contains_key(&wins::root_owner(front)) && wins::kin(pid, wins::pid(util::hwnd(front)))
    }
    /// The menu of a program in the background has the keyboard while ours stays open next to it.
    fn lent(&mut self) {
        let Some((pid, since)) = self.lent else { return };
        let (front, age) = (wins::foreground(), since.elapsed());
        if self.shown.panel.is_none() || self.is_bar(front) && age > LENT {
            self.lent = None;
            return;
        }
        let theirs = front != 0 && wins::kin(pid, wins::pid(util::hwnd(front)));
        if front == 0 || self.is_bar(front) {
            // Not there yet.
        } else if theirs && !self.st.owner.contains_key(&wins::root_owner(front)) {
            if !wins::shows(front) && age > Duration::from_millis(400) {
                // Nothing was chosen, or nothing that opens a window: back to where we were.
                self.lent = None;
                if let (false, Some(h)) = (self.run.hands_off, self.shown.panel.as_ref().and_then(|p| self.screen(p.monitor)).map(|s| s.input)) {
                    win::focus(h);
                }
                return;
            }
        } else if age > Duration::from_millis(300) {
            self.lent = None;
            self.close(false);
            return;
        }
        self.after(Tick::Lent, 120);
    }

    /// The clock is on a bar that can be seen, and wants its seconds.
    fn seconds_wanted(&self) -> bool {
        self.st.cfg.general.show_seconds && self.visible && !self.game && self.st.cfg.bar.edge_of(Island::Clock).is_some() && self.screens.iter().any(|s| s.shows(Island::Clock))
    }
    /// Start and stop whatever costs something, depending on what is on show.
    fn demand(&mut self) {
        let bar = self.visible && !self.game;
        // Once is enough: it sleeps until something is thrown away.
        if self.st.cfg.bar.recycle_bin && !self.bin_watched && !self.run.hands_off {
            self.bin_watched = true;
            util::watch_recycle_bin(self.link.post(Msg::RecycleBin));
        }
        let widget = match self.shown.panel.as_ref().map(|p| &p.what) {
            Some(What::Widget(i)) => Some(*i),
            _ => None,
        };
        let measured = |i: &Island| matches!(i, Island::Memory | Island::Cpu | Island::Gpu | Island::Disk | Island::Network);
        let stats = widget.is_some_and(|i| measured(&i)) || bar && self.st.cfg.bar.islands().any(|i| measured(&i) && self.screens.iter().any(|s| s.shows(i)));
        if stats && !self.waiting(Tick::Stats) {
            // Real numbers as soon as possible: the processor's load needs two looks.
            self.after(
                Tick::Stats,
                if self.st.cpu.len() < 2 {
                    250
                } else if widget.is_some() {
                    1000
                } else {
                    2000
                },
            );
        } else if !stats {
            self.cancel(Tick::Stats);
        }
        // Also behind a game: that is when a controller runs out.
        let batteries = widget == Some(Island::Batteries) || self.st.cfg.bar.islands().any(|i| i == Island::Batteries);
        if batteries != self.batteries.0 {
            self.batteries.0 = batteries;
            let _ = self.to.devices.send(devices::Cmd::Watch(batteries));
        }
        // Only enumerate audio sessions while per-app controls are visible.
        let watch = match self.panel() {
            Some(What::Quick(Quick::Sound)) => true,
            Some(What::Home) => self.st.cfg.home.media && self.st.visible_track().is_some(),
            _ => false,
        };
        if watch != self.watching_audio {
            self.watching_audio = watch;
            let _ = self.to.audio.send(audio::Cmd::Watch(watch));
        }
        // The second hand: a running timer, or a song that is being looked at.
        let home = self.shown.panel.as_ref().is_some_and(|p| p.what == What::Home);
        let playing = self.st.visible_track().is_some_and(|t| t.playing);
        let running = self.st.timer.as_ref().filter(|t| t.paused.is_none()).map(|t| t.left());
        if let Some(left) = running {
            let ms = left.subsec_millis() as u64 + 2;
            self.after(Tick::Second, if ms > 990 || left.is_zero() { 1 } else { ms });
        } else if self.seconds_wanted() {
            // As the second turns, not some time within it.
            let part = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_millis());
            self.after(Tick::Second, 1005 - part as u64);
        } else if home && playing {
            self.after(Tick::Second, 1000);
        }
        let sings = self.st.visible_track().filter(|t| t.playing && self.visible && !self.game).and_then(|t| {
            let now = t.now();
            self.st.lyrics.iter().find(|l| l.at > now).map(|l| l.at - now)
        });
        match sings {
            Some(s) => self.later(Tick::Line, (s * 1000.0) as u64 + 5),
            None => self.cancel(Tick::Line),
        }
        // When does what the pill shows run out?
        let now = Instant::now();
        let ends = [self.st.level.map(|l| l.1), self.st.hint.as_ref().map(|h| h.3), self.st.toast.as_ref().map(|t| t.until), self.st.code.as_ref().map(|c| c.until), self.st.shot.map(|s| s.until)];
        if let Some(t) = ends.into_iter().flatten().filter(|t| *t > now).min() {
            self.cancel(Tick::Pill);
            self.at(Tick::Pill, t);
        }
        // Also during a game: a screen that it covers shows no wave, and the others are still looked at.
        let dance = self.visible && playing && !self.motion.reduced && self.screens.iter().any(|s| s.has_wave());
        let player = self.st.track.as_ref().filter(|_| dance).map(|t| t.app.clone());
        if player != self.listening {
            self.listening = player.clone();
            if let Some(app) = player {
                audio::listen(app, self.link.post(Msg::Levels));
            } else {
                audio::stop_listening();
                self.st.levels = [0.0; os::audio::BANDS];
                let time = if self.motion.reduced { Duration::from_millis(1) } else { Duration::from_millis(250) };
                for s in &self.screens {
                    s.levels(&[0.0; 5], time);
                }
            }
        }
    }

    fn tick(&mut self, t: Tick) {
        match t {
            Tick::Power => {
                if matches!(self.panel(), Some(What::Quick(Quick::Power | Quick::Main))) {
                    self.refresh_power_choices();
                }
            }
            Tick::Minute => {
                let was_day = self.st.now.div_euclid(86_400);
                self.st.now = util::local_now();
                self.dirty |= topic::CLOCK | topic::AGENDA;
                if self.st.now.div_euclid(86_400) != was_day {
                    self.dirty |= topic::GITHUB;
                    if !self.st.cfg.feeds.github.is_empty() {
                        self.later(Tick::Github, 0);
                    }
                }
                self.power();
                self.screen_time();
                self.after(Tick::Minute, (60 - self.st.now.rem_euclid(60)) as u64 * 1000 + 20);
            }
            Tick::Second => {
                if self.seconds_wanted() {
                    self.st.now = util::local_now();
                    self.dirty |= topic::SECOND;
                }
                if self.st.timer.as_ref().is_some_and(|t| t.paused.is_none() && t.left().is_zero()) {
                    self.timer_done();
                }
                self.dirty |= topic::TIMER | if self.shown.panel.as_ref().is_some_and(|p| p.what == What::Home) { topic::MEDIA } else { 0 };
            }
            Tick::Line => self.dirty |= topic::MEDIA,
            Tick::Lyrics => {
                let Some(t) = self.st.visible_track().filter(|t| t.playing) else { return };
                let key = song_key(t);
                if !self.songs.contains_key(&key) {
                    if let Some(url) = lyrics::address(&t.title, &t.artist, t.duration) {
                        if self.songs.len() > 200 {
                            self.songs.clear();
                        }
                        self.songs.insert(key.clone(), vec![]);
                        jobs::songs(&self.link, key, url);
                    }
                }
            }
            Tick::Stats => {
                let widget = match self.shown.panel.as_ref().map(|p| &p.what) {
                    Some(What::Widget(i)) => Some(*i),
                    _ => None,
                };
                let bar = self.visible && !self.game && self.bars().any(|s| Edge::ALL.iter().any(|e| s.side(*e) == Side::Here));
                let on_bar = |i| bar && self.st.cfg.bar.islands().any(|x| x == i);
                let ask = StatsAsk {
                    disks: widget == Some(Island::Disk) || on_bar(Island::Disk),
                    disk_activity: widget == Some(Island::Disk) || on_bar(Island::Disk) && self.st.cfg.bar.disk == DiskShows::Activity,
                    gpu: widget == Some(Island::Gpu) || on_bar(Island::Gpu),
                    gpu_details: widget == Some(Island::Gpu),
                    top: match widget {
                        Some(Island::Memory) => Some(true),
                        Some(Island::Cpu) => Some(false),
                        _ => None,
                    },
                };
                let _ = self.to.stats.send(ask);
            }
            Tick::Pill => {
                let now = Instant::now();
                if self.st.toast.as_ref().is_some_and(|t| t.until <= now) {
                    self.st.toast = None;
                }
                if self.st.code.as_ref().is_some_and(|c| c.until <= now) {
                    self.st.code = None;
                    if self.soft && self.panel() == Some(&What::Code) {
                        self.close(false);
                    }
                }
                self.shot_expires();
                self.dirty |= topic::PILL | topic::NOTES;
            }
            Tick::Paste => self.go_on_pasting(),
            Tick::Land => self.land(),
            Tick::Level => self.level(),
            Tick::Windows => {
                self.windows();
                self.look_around();
            }
            Tick::Passing => {
                if let Some(p) = self.passing.take() {
                    let ours = self.is_bar(p.holder);
                    if ours && wins::foreground() == p.holder && self.shown.panel.is_none() && wins::exists(p.before) {
                        wins::activate(p.before);
                    }
                }
            }
            Tick::Claim => self.claim(),
            Tick::Haul => self.haul(),
            Tick::Bring => self.bring(),
            Tick::Look => {
                self.look_around();
                // Explorer does not always say so when a strip is gone.
                for s in &mut self.screens {
                    s.check_strips(&self.st);
                }
                self.after(Tick::Look, self.pause());
            }
            Tick::Cover => taskbar::cover_again(),
            Tick::Tip => self.show_tip(),
            Tick::Peek => self.peek_now(),
            Tick::Unhover => {
                // On the way from the bar to what opened there, which has a gap in between.
                let (x, y) = self.pointer();
                let on_the_way = || self.shown.panel.as_ref().is_some_and(|p| self.screen(p.monitor).is_some_and(|s| s.between(p, x, y)));
                if self.soft && on_the_way() {
                    self.after(Tick::Unhover, 150);
                } else if self.soft {
                    self.close(false);
                }
            }
            Tick::Reveal => {
                let found = self.screens.iter().find_map(|s| Some((s.m.id, *Edge::ALL.iter().find(|e| self.called(s, **e))?)));
                if found.is_some() {
                    self.revealed = found;
                    self.look_around();
                }
            }
            Tick::Hop => self.hop(),
            Tick::Switcher => self.open_switcher(),
            Tick::Apps => {
                self.apps_at = None;
                self.refresh_apps();
                if let Some(ms) = self.apps_again.pop() {
                    self.after(Tick::Apps, ms);
                }
            }
            Tick::Files => {
                let q = self.st.draft(Field::Search).trim().to_string();
                if self.st.cfg.search.files && q.chars().count() >= 2 {
                    jobs::files(&self.link, q);
                }
            }
            Tick::Towns => {
                let q = self.st.draft(Field::Town).trim().to_string();
                if q.chars().count() >= 2 {
                    self.st.asking_towns = true;
                    self.dirty |= topic::VIEW;
                    jobs::towns(&self.link, &q);
                } else if !self.st.towns.is_empty() {
                    self.st.towns.clear();
                    self.dirty |= topic::VIEW;
                }
            }
            Tick::NightLightRead => {
                self.st.night_light = os::night_light::active();
                self.dirty |= topic::VIEW;
            }
            Tick::NightLight => {
                self.st.night_light = os::night_light::active();
                self.dirty |= topic::VIEW;
                let Some(on) = self.st.night_light else {
                    self.night_light = Default::default();
                    self.say(tr("Night light"), tr("Not available"));
                    return;
                };
                if let Some(target) = self.night_light.next_write(on) {
                    if os::night_light::set_active(target).is_some() {
                        // Refresh the tile after the transition, then read again
                        // before sending any queued clicks to CloudStore.
                        self.after(Tick::NightLightRead, 350);
                        self.after(Tick::NightLight, 2_000);
                    } else {
                        self.night_light = Default::default();
                        self.say(tr("Night light"), tr("Not available"));
                    }
                }
            }
            Tick::Rescan => {
                if std::mem::take(&mut self.st.scanning) {
                    self.dirty |= topic::NET;
                }
                if matches!(self.panel(), Some(What::Quick(Quick::Wifi | Quick::Bluetooth | Quick::Device))) {
                    let _ = self.to.net.send(net::Cmd::Scan);
                    self.after(Tick::Rescan, 10_000);
                }
            }
            Tick::Weather => {
                if let Some(t) = &self.st.cfg.weather.town {
                    jobs::weather(&self.link, t);
                    self.after(Tick::Weather, 30 * 60_000);
                }
            }
            Tick::Calendars => {
                let urls = self.st.cfg.feeds.calendars.clone();
                if !urls.is_empty() {
                    jobs::calendars(&self.link, urls);
                    self.after(Tick::Calendars, 30 * 60_000);
                }
            }
            Tick::Github => {
                if !self.st.cfg.feeds.github.is_empty() {
                    jobs::github(&self.link, &self.st.cfg.feeds.github);
                    // On the bar it is looked at all the time.
                    let minutes = if self.st.cfg.bar.islands().any(|i| i == Island::Github) { 15 } else { 60 };
                    self.after(Tick::Github, minutes * 60_000);
                }
            }
            Tick::Limits if !self.visible => self.after(Tick::Limits, 600_000),
            Tick::Limits => {
                jobs::limits(&self.link, &self.st.cfg.ai);
                self.after(Tick::Limits, if self.st.cfg.bar.zone_of(Island::Ai).is_some() { 60_000 } else { 600_000 });
            }
            Tick::Agents if self.st.cfg.alerts.agents != Agents::Off => {
                let now = smooth_platform::agents::root().and_then(|r| smooth_platform::agents::stamp(&r));
                if now != self.agents_at {
                    self.agents_at = now;
                    jobs::agents(&self.link);
                }
                self.after(Tick::Agents, self.pause());
            }
            Tick::Agents => {
                (self.agents_at, self.st.agents) = (None, None);
                self.dirty |= topic::APPS | topic::PILL;
            }
            Tick::Update => {
                if self.st.cfg.general.updates {
                    if !self.st.update.busy() {
                        crate::update::look(&self.link);
                    }
                    self.after(Tick::Update, LOOK);
                }
            }
            Tick::Clean if self.st.update.busy() => {}
            Tick::Clean => crate::update::clean(),
            Tick::Save => self.save(),
            Tick::Restyle => self.restyle(),
            Tick::Dress => self.dress(false),
            Tick::Display => self.rebuild(),
            Tick::Renew => self.renew(),
            Tick::Trim => {
                if self.shown.panel.is_none() {
                    self.thin_out();
                    // Pictures of files and wallpapers are only looked at in panels, and are read again in no time.
                    self.st.icons.borrow_mut().retain(|k, _| !k.starts_with("preview:") && !k.starts_with("wall:"));
                    self.gfx.trim();
                    util::give_back();
                }
            }
            Tick::TrayClick => {
                self.tray_click = None;
                let ours = self.is_bar(wins::foreground());
                if !ours && !self.soft && self.lent.is_none() && matches!(self.panel(), Some(What::Quick(_))) {
                    self.close(false);
                }
            }
            Tick::Reserve => self.reserve(),
            // Each of them alone would mean to paint everything again, and that while a list is moving.
            Tick::Icons if self.waiting(Tick::Rest) => self.after(Tick::Icons, 60),
            Tick::Icons => self.dirty |= topic::ICONS,
            Tick::Preload => {
                let custom = &self.st.cfg.bar.icons;
                self.st.apps.iter().for_each(|a| drop(self.st.icon(custom.get(&a.id).unwrap_or(&a.id))));
                self.fetch();
            }
            Tick::Rest => self.rested(),
            Tick::Lent => self.lent(),
        }
    }

    // What the system says.

    fn event(&mut self, e: Ev) {
        match e {
            Ev::Active(h, on) => {
                if !self.screens.iter().any(|s| s.input == h) {
                    return;
                }
                self.active = on;
                if on {
                    self.lent = None;
                } else if self.lent.is_some() {
                    return;
                } else if self.claiming.is_some() {
                    // That was the menu of Windows giving the keyboard back to the program before it.
                    return self.after(Tick::Claim, 0);
                }
                // The first click on an icon may bring its program forward; the second one still needs the icon.
                if !on && self.tray_click.is_some() {
                    return;
                }
                if self.desk().is_some_and(|n| self.screens[n].input == h) {
                    self.at_desk = on;
                    if !on && self.shown.panel.is_none() {
                        self.set_field(None);
                        self.show_focus(None);
                    }
                    return;
                }
                // Clicking anywhere else closes what is open. If it is on another screen, the keyboard has only gone there.
                let here = |p: &Option<Panel>| p.as_ref().is_some_and(|p| self.screen(p.monitor).is_none_or(|s| s.input == h));
                // What is in the middle of the screen is a window of its own, and stays next to the others.
                if !on && !self.soft && here(&self.shown.panel) && !self.panel().is_some_and(in_the_middle) {
                    self.close(false);
                } else if !on {
                    if here(&self.shown.menu) {
                        self.close_menu();
                    }
                    if matches!(self.panel(), Some(What::Settings(_) | What::Welcome(_))) {
                        // What is typed now goes elsewhere.
                        self.set_field(None);
                    }
                }
            }
            Ev::Shell(code, h) => self.shell(code, h),
            Ev::Clipboard => {
                if self.st.cfg.feeds.clipboard {
                    let _ = self.to.clips.send(());
                }
            }
            Ev::Settings(what) => {
                if matches!(self.panel(), Some(What::Quick(Quick::Power | Quick::Main))) {
                    self.later(Tick::Power, 200);
                }
                // SPI_SETDESKWALLPAPER
                if what == 0x14 {
                    self.wallpaper();
                }
                let look = util::system_look();
                if look != self.st.look {
                    self.st.look = look;
                    self.look();
                    self.restyle();
                    self.wallpaper();
                }
                self.after(Tick::Display, 400);
            }
            Ev::Display => self.after(Tick::Display, 400),
            Ev::Light(v) => {
                self.st.light = v;
                if !matches!(&self.grab, crate::input::Grab::Slide(Slide::Brightness(_), ..)) {
                    let _ = self.to.light.send(power::Cmd::Refresh);
                }
                if let Some(what) = self.bubble.1.changed(Level::Brightness, Instant::now()) {
                    self.instead_of_bubble(what);
                }
            }
            Ev::Resumed => {
                self.after(Tick::Display, 800);
                self.later(Tick::Renew, 2000);
                self.after(Tick::Minute, 0);
                for t in [Tick::Weather, Tick::Calendars, Tick::Github] {
                    self.later(t, 8000);
                }
                let _ = self.to.net.send(net::Cmd::Refresh);
                self.power();
                self.refresh_power();
            }
            Ev::Visible(on) => {
                self.screen_time();
                self.visible = on;
                self.dirty |= topic::CLOCK;
                self.to.notes(notify::Cmd::Seen(on));
                if on {
                    self.after(Tick::Look, 0);
                    if self.st.cfg.alerts.agents != Agents::Off {
                        self.after(Tick::Agents, 0);
                    }
                    self.after(Tick::Limits, 1000);
                }
            }
            Ev::Power => {
                if self.power() {
                    self.refresh_power();
                } else if matches!(self.panel(), Some(What::Quick(Quick::Main | Quick::Power))) {
                    self.later(Tick::Power, 150);
                }
            }
            Ev::Explorer => {
                // A new taskbar knows nothing about the old one, nor about our strips.
                if !self.run.trial {
                    taskbar::cover_again();
                }
                for s in &mut self.screens {
                    s.forget_strips();
                }
                self.reserve();
                // This may come several times in a row, so see to it that the last one worked.
                self.later(Tick::Reserve, 800);
                self.after(Tick::Cover, 1500);
            }
            Ev::Ending => {
                self.screen_time();
                self.save_now();
            }
            Ev::Call(Call::Quit) => self.quit(),
            Ev::Call(Call::Show) => self.open(What::Settings(Page::General), None, None),
            Ev::Drop(h, at, files, text) => self.dropped(h, at, files, text),
            Ev::Drag(h, at) => self.dragged(h, at),
            Ev::Ask(h, n, a) => self.asked(h, n, a),
            Ev::Placed(_) => {
                if let Some(n) = self.desk() {
                    self.screens[n].place(&self.st);
                    self.dirty |= topic::VIEW;
                }
            }
            Ev::Closed(_) => self.leave_settings(),
            e => self.input(e),
        }
    }

    fn shell(&mut self, code: u32, h: isize) {
        const ACTIVATED: [u32; 2] = [4, 0x8004];
        /// The title or the icon of a window is another one.
        const REDRAW: u32 = 6;
        const FLASH: u32 = 0x8006;
        if code == FLASH && self.pass_to(h) {
            return;
        }
        if code == FLASH {
            if h != self.st.active && self.st.attention.insert(h) {
                self.dirty |= topic::APPS;
                if let Some(id) = self.st.owner.get(&h).cloned() {
                    self.poke(&id, Poke::Hop(LEAP));
                }
            }
            return;
        }
        if ACTIVATED.contains(&code) {
            self.activated();
            // It must not end up above a menu that is open next to it, whether its icon is in a panel or on the bar.
            if self.lent.is_none() && !self.guest_in_front() {
                for s in &self.screens {
                    s.raise();
                }
            }
        }
        // Some programs count in their title, many times a second. A window that is not known yet cannot wait: it may have
        // had no title until now.
        let only_words = code == REDRAW && self.st.owner.contains_key(&h);
        self.after(Tick::Windows, if only_words { 500 } else { 40 });
    }
    /// How long until the next look at something that does not say when it changes. While nobody can see the screen that
    /// is seldom, but not never.
    fn pause(&self) -> u64 {
        if self.visible {
            2000
        } else {
            30_000
        }
    }
    /// The Start menu of Windows lies above everything and keeps the keyboard until it is closed. While it does that,
    /// the keyboard can be had; once a program that runs as administrator has it back, no longer.
    fn claim(&mut self) {
        let Some((asked, here)) = self.claiming.take() else { return };
        let Some(h) = self.shown.panel.as_ref().filter(|p| p.what == What::Start).and_then(|p| self.screen(p.monitor)).map(|s| s.input) else { return };
        if self.run.hands_off || asked >= 60 || here >= 14 {
            return;
        }
        if wins::foreground() == h {
            self.claiming = Some((asked, here + 1));
        } else {
            // It may not have been listening yet when it had just come.
            if asked.is_multiple_of(6) && wins::start_in_front() {
                keys::escape();
            }
            win::focus(h);
            self.claiming = Some((asked + 1, 0));
        }
        self.after(Tick::Claim, 15);
    }
    /// Something is about to be started: its window is to have the keyboard.
    pub fn expect(&mut self) {
        let known = self.st.wins.iter().filter(|w| !w.minimized).map(|w| w.hwnd).collect();
        let holder = wins::foreground();
        self.passing = Some(Passing { holder, before: self.before, known });
        // Started from the bar, the keyboard is with another program, where somebody may go on typing.
        let ours = self.is_bar(holder);
        self.later(Tick::Passing, if ours { 15_000 } else { 5000 });
        wins::let_forward();
    }
    /// This is the window that was started, or one that wants to come forward and may not.
    fn pass_to(&mut self, h: isize) -> bool {
        let Some(p) = self.passing.take() else { return false };
        self.cancel(Tick::Passing);
        // Somebody else has the keyboard by now, most likely the right one.
        let still = wins::foreground() == p.holder && h != p.holder;
        if still {
            wins::activate(h);
        }
        still
    }
    /// Let the icon of an app feel something, wherever it can be seen.
    pub fn poke(&mut self, id: &str, p: Poke) {
        for s in self.screens.iter_mut().filter(|s| s.shows(Island::Apps)) {
            let _ = s.with(&self.st, self.motion, Slot::Bar(Island::Apps), |cx, s| s.page.poke(cx, id, p));
        }
    }
    /// The icon hops until the app has a new window, or it takes too long.
    pub fn starts(&mut self, id: &str) {
        let had = self.open_windows(id);
        self.starting.retain(|s| s.0 != id);
        // An app that is open already may only come to the front.
        self.starting.push((id.into(), had, if had > 0 { 2 } else { 8 }));
        self.later(Tick::Hop, 0);
    }
    fn open_windows(&self, id: &str) -> usize {
        self.st.tasks.iter().find(|t| t.id == id).map_or(0, |t| t.windows.len())
    }
    fn hop(&mut self) {
        let mut list = std::mem::take(&mut self.starting);
        list.retain_mut(|(id, had, left)| {
            let on = *left > 0 && self.open_windows(id) <= *had;
            if on {
                *left -= 1;
                self.poke(id, Poke::Hop(LEAP));
            }
            on
        });
        self.starting = list;
        let time = self.motion.hop();
        if !self.starting.is_empty() && !time.is_zero() {
            self.after(Tick::Hop, time.as_millis() as u64 + 40);
        }
    }
    /// Another window came to the front.
    fn activated(&mut self) {
        let front = wins::foreground();
        let h = wins::root_owner(front);
        if self.is_bar(h) || h == 0 {
            return;
        }
        // A window can belong to another one and still have a place of its own in the list.
        let own = self.st.wins.iter().any(|w| w.hwnd == front);
        smooth_core::tasks::used(&mut self.recent, if own { front } else { h });
        if self.st.active != h {
            self.screen_time();
            self.st.active = h;
            self.st.attention.remove(&h);
            self.dirty |= topic::APPS;
        }
        self.used.0 = self.st.owner.get(&h).cloned().unwrap_or_default();
    }

    pub fn message(&mut self, m: Msg) {
        let st = &mut self.st;
        match m {
            Msg::Key(k) => self.key(k),
            Msg::Players(players) => {
                st.players = players;
                self.dirty |= topic::PLAYERS;
            }
            Msg::Track(t) => {
                let new = t.as_ref().and_then(|t| t.cover.clone());
                match new {
                    Some(p) => {
                        if !st.cover.as_ref().is_some_and(|c| std::sync::Arc::ptr_eq(&c.from, &p)) {
                            let tint = smooth_core::color::accent(&p.rgba());
                            st.cover = Some(Cover::new(p.clone(), tint));
                        }
                    }
                    None => st.cover = None,
                }
                st.track = t;
                if st.cfg.home.media {
                    self.dirty |= topic::MEDIA;
                }
                self.lyrics();
            }
            Msg::Songs(key, found) => {
                match found {
                    Some(v) => self.songs.insert(key, v),
                    // To be asked for when it plays again.
                    None => self.songs.remove(&key),
                };
                self.lyrics();
            }
            Msg::Words(found) => match found {
                Ok(t) if t.is_empty() => self.say(tr("No text in this picture"), ""),
                Ok(t) => {
                    if self.copy(&t) {
                        self.say(tr("Text copied"), &t);
                    }
                }
                Err(e) => self.say(tr("Windows could not read this picture"), &e),
            },
            Msg::Levels(v) => {
                let playing = st.track.as_ref().is_some_and(|t| t.playing);
                let Some(v) = active_levels(self.listening.is_some(), playing, v) else { return };
                st.levels = v;
                let flat = v == [0.0; os::audio::BANDS];
                for s in self.screens.iter().filter(|s| flat || s.has_wave()) {
                    s.levels(&v, Duration::from_millis(60));
                }
            }
            Msg::Sound(s) => {
                // While a slider is being dragged it knows better.
                let mine = matches!(&self.grab, crate::input::Grab::Slide(Slide::Volume | Slide::App(_), ..));
                if !mine && st.sound != s {
                    let turned = st.sound.device == s.device && (st.sound.volume, st.sound.muted) != (s.volume, s.muted);
                    let other = !st.sound.device.is_empty() && st.sound.device != s.device;
                    st.sound = s;
                    self.dirty |= topic::SOUND;
                    let what = turned.then(|| self.bubble.1.changed(Level::Volume, Instant::now())).flatten();
                    if matches!(smooth_core::search::level(st.draft(Field::Search)), Some((smooth_core::search::Level::Volume, _))) {
                        self.refresh_search();
                        self.dirty |= topic::SEARCH;
                    }
                    if let Some(d) = self.st.sound.devices.iter().find(|d| other && d.id == self.st.sound.device) {
                        let (glyph, name) = (if d.headphones { g::HEADPHONES } else { g::SPEAKER }, d.name.clone());
                        self.hint(glyph, &name, "");
                    }
                    if let Some(what) = what {
                        self.instead_of_bubble(what);
                    }
                }
            }
            Msg::Net(n) => {
                if st.net != n {
                    // The ring turns for as long as the adapter looks around.
                    st.scanning &= n.scanning;
                    st.net = n;
                    self.dirty |= topic::NET;
                    // The device being looked at was forgotten, or went away.
                    let (n, id) = (&st.net, &st.device_at);
                    let there = n.devices.iter().any(|d| d.id == *id) || n.near.iter().any(|d| d.id == *id);
                    if let (false, Some((What::Quick(Quick::Device), m))) = (there, self.shown.panel.as_ref().map(|p| (&p.what, p.monitor))) {
                        self.open(What::Quick(Quick::Bluetooth), Some(m), None);
                    }
                }
            }
            Msg::Devices(v) => {
                (st.devices, st.seen) = (st.cfg.batteries.wanted(&v), v);
                self.dirty |= topic::DEVICES;
                self.battery_news();
            }
            Msg::Screens(v) => {
                if !matches!(&self.grab, crate::input::Grab::Slide(Slide::Brightness(_), ..)) {
                    st.screens = v;
                    self.dirty |= topic::SOUND;
                    if matches!(smooth_core::search::level(st.draft(Field::Search)), Some((smooth_core::search::Level::Brightness, _))) {
                        self.refresh_search();
                        self.dirty |= topic::SEARCH;
                    }
                }
            }
            Msg::PowerFailed(()) => self.say(tr("Windows did not allow it"), tr("Power settings")),
            Msg::Schemes((mode, plans)) => {
                if (st.mode, &st.plans) != (mode, &plans) {
                    (st.mode, st.plans) = (mode, plans);
                    self.dirty |= topic::POWER;
                }
            }
            Msg::InUse(v) => {
                st.in_use = v;
                self.dirty |= topic::PRIVACY;
            }
            Msg::NoteOpened(0, true) => {}
            Msg::NoteOpened(id, true) => self.dismiss(id),
            Msg::NoteOpened(_, false) => self.say(tr("Notifications"), tr("That did not work")),
            Msg::Notes(e) => self.notes(e),
            Msg::Tray(e) => self.tray(e),
            Msg::NotSaved(p) => self.not_saved(&p),
            Msg::Windows(wins::Change::List) => self.after(Tick::Windows, 40),
            Msg::Windows(wins::Change::Foreground) => {
                if self.game {
                    self.after(Tick::Windows, 40);
                }
            }
            Msg::Windows(wins::Change::Moved) => self.after(Tick::Look, 60),
            Msg::Windows(wins::Change::Start(before)) => {
                // The Windows key was pressed where we could not see it: in front of a program that runs as
                // administrator.
                if keys::WIN.load(Relaxed) && !self.game && self.panel() != Some(&What::Start) {
                    self.open(What::Start, Some(self.here()), None);
                    self.before = before;
                    self.claiming = Some((0, 0));
                    self.claim();
                }
            }
            Msg::Windows(wins::Change::Bubble(h)) => {
                self.bubble.0 = h;
                if let Some(what) = self.bubble.1.window(Instant::now()) {
                    self.instead_of_bubble(what);
                }
            }
            Msg::Windows(wins::Change::Taskbar) => {
                if !self.run.trial {
                    self.after(Tick::Cover, 20);
                }
            }
            Msg::Stats(s, top) => {
                st.cpu.push_back(s.cpu);
                if let Some((_, load)) = s.gpu.first() {
                    st.gpu.push_back(*load);
                    if st.gpu.len() > 60 {
                        st.gpu.pop_front();
                    }
                } else {
                    st.gpu.clear();
                }
                st.traffic.push_back((s.down as f32, s.up as f32));
                while st.cpu.len() > 60 {
                    st.cpu.pop_front();
                }
                while st.traffic.len() > 60 {
                    st.traffic.pop_front();
                }
                st.stats = s;
                if let Some(t) = top {
                    st.top = t;
                }
                self.dirty |= topic::STATS;
            }
            Msg::Copied(c) => self.copied(c),
            Msg::Dragged => self.drag_on(),
            Msg::Taken(yes) => self.taken(yes),
            Msg::NotOpened(name) => self.say(tr("That did not work"), &name),
            Msg::Icon(k, p) => {
                // Whatever is still in use will be asked for again.
                if st.icons.borrow().len() > 500 + st.apps.len() {
                    let apps: std::collections::HashSet<&str> = st.apps.iter().map(|a| a.id.as_str()).collect();
                    st.icons.borrow_mut().retain(|k, _| k.starts_with("tray:") || apps.contains(k.as_str()));
                }
                st.icons.borrow_mut().insert(k, p.map(|p| Bitmap::new(p.w, p.h, p.bgra)));
                self.after(Tick::Icons, 40);
            }
            Msg::Apps(v) => {
                if st.apps == v {
                    return;
                }
                let gone = st.apps.iter().filter(|a| !v.iter().any(|b| b.id == a.id));
                // Before Windows knew a new app there was at best the icon of its window to be had. The first list
                // is no news, though: only what could not be found comes again.
                let first = st.apps.is_empty();
                let new = v.iter().filter(|a| !st.apps.iter().any(|b| b.id == a.id));
                let new = new.filter(|a| !first || matches!(st.icons.borrow().get(&a.id), Some(None)));
                let other: Vec<String> = gone.chain(new).map(|a| a.id.clone()).collect();
                if !other.is_empty() {
                    st.icons.borrow_mut().retain(|k, _| !other.contains(k));
                    self.dirty |= topic::ICONS;
                }
                st.apps = v;
                self.mend_pins();
                // The pictures are ready before Start or the search asks for them.
                self.after(Tick::Preload, 1500);
                self.windows();
                self.refresh_search();
                self.dirty |= topic::APPS | topic::SEARCH;
            }
            Msg::AppsChanged => {
                self.apps_changed(1200);
            }
            Msg::Uninstalled(_, name, Err(e)) => self.say(&format!("{}: {name}", tr("That did not work")), &e),
            Msg::Uninstalled(id, name, Ok(())) => {
                st.apps.retain(|a| a.id != id);
                st.icons.borrow_mut().remove(&id);
                let start = st.cfg.bar.start_pins.clone().filter(|v| v.contains(&id));
                let bar = Some(st.pins().to_vec()).filter(|v| v.contains(&id));
                if start.is_some() || bar.is_some() {
                    let without = |v: Vec<String>| v.into_iter().filter(|p| *p != id).collect::<Vec<_>>();
                    let (start, bar) = (start.map(without), bar.map(without));
                    self.set(|c| {
                        c.bar.start_pins = start.or(c.bar.start_pins.take());
                        c.bar.pins = bar.or(c.bar.pins.take());
                    });
                }
                self.windows();
                self.refresh_search();
                self.dirty |= topic::APPS | topic::SEARCH | topic::ICONS;
                // Its shortcut may go a moment later, so rescan once it has settled.
                self.apps_changed(2000);
                self.say(&tr("{} is uninstalled").replace("{}", &name), "");
            }
            Msg::Pins(v) => {
                st.taskbar_pins = v.iter().map(|p| p.id.clone()).collect();
                st.shortcuts = v;
                self.mend_pins();
                self.windows();
            }
            Msg::Dns(name, ok) => {
                if ok {
                    self.say(tr("DNS changed"), &name);
                } else {
                    self.say(tr("DNS was not changed"), tr("Windows needs your permission for that"));
                }
                let _ = self.to.net.send(net::Cmd::Refresh);
            }
            Msg::Name(exe, name) => {
                st.names.insert(exe, name);
                self.dirty |= topic::APPS | topic::STATS;
            }
            Msg::Settings(v) => {
                st.settings = v;
                self.refresh_search();
                self.dirty |= topic::SEARCH;
            }
            Msg::Recent(v) => {
                if st.recent != v {
                    st.recent = v;
                    self.dirty |= topic::SEARCH;
                }
            }
            Msg::Files(q, v) => {
                if st.draft(Field::Search).trim() == q {
                    st.results.retain(|h| !matches!(h.icon, IconRef::File(_)));
                    st.results.extend(v.iter().map(crate::search::file_hit));
                    crate::search::sort(&mut st.results);
                    self.dirty |= topic::SEARCH;
                }
            }
            Msg::Weather(turn, _) if !jobs::WEATHER.counts(turn) => {}
            Msg::Towns(turn, _) if !jobs::TOWNS.counts(turn) => {}
            Msg::Events(turn, _) if !jobs::CALENDARS.counts(turn) => {}
            Msg::Github(turn, _) if !jobs::GITHUB.counts(turn) => {}
            Msg::Weather(_, w) => match w {
                Some(w) => {
                    st.weather = Some(w);
                    self.dirty |= topic::WEATHER;
                }
                // Perhaps there is no network yet.
                None => self.later(Tick::Weather, 60_000),
            },
            Msg::Towns(_, v) => {
                (st.towns, st.asking_towns) = (v, false);
                self.dirty |= topic::VIEW;
            }
            Msg::Events(_, v) => {
                st.events = v;
                self.dirty |= topic::AGENDA;
            }
            Msg::Github(_, v) => {
                if st.github != v {
                    st.github = v;
                    self.dirty |= topic::GITHUB;
                }
            }
            Msg::Limits(accounts, found) => {
                if st.found.codex_since != found.codex_since {
                    // A new account's lower usage is not a reset of the previous plan.
                    self.used_up.retain(|(id, _, _), _| id != "codex");
                }
                if st.accounts != accounts || st.found != found {
                    (st.accounts, st.found) = (accounts, found);
                    self.dirty |= topic::LIMITS;
                }
                self.limits();
            }
            Msg::Release(a) => self.newest(a),
            Msg::Fetched(v) => {
                if st.update.busy() {
                    st.update.stage = Stage::Fetching(v);
                    self.dirty |= topic::UPDATE;
                }
            }
            Msg::Updated(Ok(())) => {
                st.update.stage = Stage::Ready;
                self.dirty |= topic::UPDATE;
                self.keep_timer();
                self.quit();
            }
            Msg::Updated(Err(e)) => {
                if self.panel() != Some(&What::Update) {
                    self.say(tr("That did not work"), &e);
                }
                self.st.update.stage = Stage::Failed(e);
                self.dirty |= topic::UPDATE;
            }
            Msg::Agents(now) => {
                if now != st.agents {
                    self.agents(now);
                }
            }
            Msg::Wallpaper(small, accent, blurred) => {
                st.wallpaper = Some(Bitmap::new(small.w, small.h, small.bgra));
                let had = !self.walls.is_empty();
                self.walls = blurred.into_iter().map(|(id, p)| (id, Bitmap::new(p.w, p.h, p.bgra))).collect();
                let accent = accent.unwrap_or(smooth_core::color::rgb(0x7aa2f7));
                let glass = had || !self.walls.is_empty();
                if accent != st.accent || glass {
                    st.accent = accent;
                    self.look();
                    self.restyle();
                }
                self.dirty |= topic::WALL;
            }
            Msg::Wallpapers(v) => {
                st.wallpapers = v;
                self.dirty |= topic::WALL;
            }
            Msg::ChosenIcon(id, path) => self.set(move |c| {
                c.bar.icons.insert(id.clone(), path.clone());
            }),
            Msg::Picked(p) => self.picked(p),
            Msg::Recycled(n) => self.say(tr("Moved to Recycle Bin"), &n.to_string()),
            Msg::RecycleBin(count) => {
                // The first one only says how it is.
                let Some(prev) = self.recycle_count.replace(count) else { return };
                if (prev == 0) != (count == 0) {
                    self.st.icons.borrow_mut().remove("::{645FF040-5081-101B-9F08-00AA002F954E}");
                    self.dirty |= topic::ICONS | topic::APPS;
                }
                if self.st.cfg.bar.recycle_bin {
                    let recently_gulped = self.recycle_gulped_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1200));
                    if count > prev && !recently_gulped {
                        self.recycle_gulped_at = Some(Instant::now());
                        self.poke("sys:recycle", Poke::Gulp);
                        for s in &self.screens {
                            s.land(Island::Apps, self.motion);
                        }
                    } else if count == 0 && prev > 0 {
                        self.poke("sys:recycle", Poke::Dip);
                    }
                }
            }
        }
    }

    // The desktop around.

    /// Everything about how it looks: language, colours, motion.
    pub fn look(&mut self) {
        let (cfg, sys) = (&self.st.cfg, self.st.look);
        smooth_core::i18n::set_language(smooth_core::i18n::resolve(&cfg.general.language, sys.language));
        smooth_core::i18n::set_typed(&util::typed_languages());
        self.gfx.shared.set_locale(smooth_core::i18n::tag());
        let dark = match cfg.look.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::Auto => sys.dark,
        };
        let accent = match cfg.look.accent.as_str() {
            "windows" => sys.accent.map(|c| smooth_core::color::readable(smooth_core::color::rgb(c))),
            // The file can say any colour, also one that would be lost on dark glass.
            c => Color::parse(c).map(|c| if dark { smooth_core::color::readable(c) } else { c }),
        };
        let accent = accent.unwrap_or(self.st.accent);
        self.motion = Motion {
            style: if cfg.look.style == MotionStyle::Calm { Style::Calm } else { Style::Springy },
            speed: match cfg.look.speed {
                MotionSpeed::Relaxed => Speed::Relaxed,
                MotionSpeed::Normal => Speed::Normal,
                MotionSpeed::Snappy => Speed::Snappy,
            },
            reduced: !sys.animations,
            grounded: !cfg.look.hop,
        };
        self.st.pal = Palette::new(dark, accent, cfg.look.tint);
    }
    /// What the glass is made of now. Without the charger Windows stops blurring what is behind a window and hands
    /// out plain black instead, which no transparency gets through. Windows 10 has none at all.
    fn glass(&self) -> Glass {
        match self.st.cfg.look.glass {
            Glass::Live if !util::win11() || self.st.battery.is_some_and(|b| !b.plugged || b.saver) => Glass::Wallpaper,
            g => g,
        }
    }
    /// Without transparency in Windows there is nothing to blur.
    fn solid(&self) -> bool {
        !self.st.look.transparency || self.st.cfg.look.glass == Glass::Solid
    }

    pub fn restyle(&mut self) {
        self.dress(true);
    }
    fn dress(&mut self, all: bool) {
        let (solid, glass) = (self.solid(), self.glass());
        for s in self.screens.iter_mut().filter(|s| all || s.desk.is_none()) {
            let wall = self.walls.get(&s.m.id).filter(|_| glass == Glass::Wallpaper);
            // Until the picture is there: the live one may be black.
            let bare = glass == Glass::Wallpaper && wall.is_none();
            let _ = s.restyle(&self.st, self.motion, solid || bare, wall);
        }
        self.dirty = topic::ALL;
    }
    pub fn wallpaper(&self) {
        let v = if self.glass() == Glass::Wallpaper { self.bars().map(|s| (s.m.id, s.m.x, s.m.y, s.m.w, s.m.h)).collect() } else { vec![] };
        let main = self.screens.first().map_or((0, 0), |s| (s.m.x + s.m.w / 2, s.m.y + s.m.h / 2));
        jobs::wallpaper(&self.link, main, v);
    }

    fn monitors(&self) -> Vec<util::Monitor> {
        let all = util::monitors();
        match self.run.screens {
            0 if self.st.cfg.bar.all_screens => all,
            0 => all.into_iter().take(1).collect(),
            bits => all.into_iter().enumerate().filter(|(n, _)| bits >> n & 1 == 1).map(|m| m.1).collect(),
        }
    }
    fn build(&mut self) -> Result<()> {
        // The window of the settings stays, whatever becomes of the bars. It is always the last.
        let desk = self.desk().map(|n| self.screens.remove(n));
        self.tray_hover.clear();
        self.screens.clear();
        let mut made = vec![];
        let all = self.monitors().iter().try_for_each(|m| Overlay::new(&self.gfx, &self.st, m).map(|o| made.push(o)));
        self.screens = made;
        if let Some(mut d) = desk {
            d.place(&self.st);
            self.screens.push(d);
        }
        all?;
        for s in self.bars() {
            crate::drop::accept(s.input);
        }
        self.st.monitor = self.screens.first().map_or(0, |s| s.m.id);
        self.st.main = self.st.monitor;
        let px = if self.screens.iter().any(|s| s.scale > 1.55) { 96 } else { 64 };
        if crate::icons::SIZE.swap(px, Relaxed) != px {
            self.st.icons.borrow_mut().retain(|k, _| k.starts_with("tray:"));
        }
        self.restyle();
        // Both take a while to answer, and the panel that shows them should open complete.
        let _ = self.to.light.send(power::Cmd::Refresh);
        let _ = self.to.power.send(power::Pick::Refresh);
        Ok(())
    }
    /// Screens came, went or changed size.
    fn rebuild(&mut self) {
        let same = {
            let now = self.monitors();
            now.len() == self.bars().count() && now.iter().zip(self.bars()).all(|(a, b)| *a == b.m)
        };
        if same {
            if self.gfx.recover() {
                for s in &mut self.screens {
                    s.recover_thumbs();
                }
                self.restyle();
            } else {
                for s in &mut self.screens {
                    s.check_thumbs();
                }
            }
            return;
        }
        self.start_over();
    }
    /// Once Windows has stopped the live blur for a window, that one stays black, even with the charger back. A new
    /// window gets it again, so make new ones, on new devices, as if we had just been started.
    fn renew(&mut self) {
        if self.glass() != Glass::Live || self.solid() {
            return;
        }
        let s = &self.shown;
        let open = s.panel.is_some() || s.menu.is_some() || s.held.is_some() || s.cargo.is_some();
        let busy = open || !matches!(self.grab, crate::input::Grab::None) || self.taking.is_some();
        if busy || self.game || !self.visible {
            return self.later(Tick::Renew, 1500);
        }
        if let Ok(g) = Gfx::new() {
            g.shared.set_family(&self.st.cfg.look.font);
            self.gfx = g;
        }
        self.start_over();
    }
    pub fn start_over(&mut self) {
        (self.shown, self.hover, self.pointer, self.focus, self.switch_cursor) = (Shown::default(), None, None, None, None);
        self.grab = crate::input::Grab::None;
        self.gfx.recover();
        if self.build().is_ok() {
            if self.failed >= GIVE_BACK {
                self.take_over();
            } else {
                self.reserve();
            }
            self.failed = 0;
        } else {
            self.after(Tick::Display, 2000);
            self.failed += 1;
            if self.failed == GIVE_BACK && !self.run.trial {
                // Nothing to show, so nobody should have to do without the real one.
                keys::stop();
                tray::stop();
                taskbar::give_back(Duration::ZERO);
            }
        }
        self.wallpaper();
        self.look_around();
    }

    /// Something other than our keys has changed the volume or the brightness, and Windows is about to say so.
    fn instead_of_bubble(&mut self, what: Level) {
        // Whoever leaves the volume keys to Windows wants its bubble, and in a game nothing of ours is in the way.
        if keys::VOLUME.load(Relaxed) && !self.game {
            wins::hide_bubble(self.bubble.0);
            self.level_shown(what);
        }
    }
    fn take_keys(&self) {
        let g = &self.st.cfg.general;
        let on = !self.run.trial && !self.game;
        let win_only = !self.run.trial && self.game && g.win_key;
        keys::WIN_ONLY.store(win_only, Relaxed);
        keys::WIN.store(on && g.win_key, Relaxed);
        let alt_tab = !self.run.trial && g.alt_tab;
        keys::ALT_TAB.store(alt_tab, Relaxed);
        keys::VOLUME.store(on && g.media_keys, Relaxed);
        // The list of Windows does the job when ours has nothing to show.
        let clips = g.clips_key && self.st.cfg.feeds.clipboard;
        keys::CLIPS.store(on && clips, Relaxed);
        keys::NOTES.store(on && self.st.cfg.home.notifications, Relaxed);
        if win_only || alt_tab || on && (g.win_key || g.media_keys || clips) {
            keys::start(self.link.post(Msg::Key));
        } else {
            keys::stop();
        }
    }
    /// Hide the taskbar, take the keys: whatever the settings say.
    pub fn take_over(&mut self) {
        self.take_keys();
        let g = &self.st.cfg.general;
        let on = !self.run.trial;
        if on && g.replace_taskbar {
            taskbar::hide();
            self.after(Tick::Cover, 500);
            // Better before there is a tray host of ours in between, but not at any price.
            taskbar::finish(Duration::from_millis(300));
            tray::start(self.link.post(Msg::Tray));
        } else if on {
            tray::stop();
            taskbar::give_back(Duration::ZERO);
            self.tray_hover.clear();
            self.st.tray.clear();
            self.st.badges.clear();
        }
        self.reserve();
    }
    /// Keep maximised windows off the bars, or keep an eye on whether they reach them.
    fn reserve(&mut self) {
        let c = &self.st.cfg;
        wins::FOLLOW.store(Edge::ALL.iter().any(|e| c.bar.hide(*e) == Hide::Covered), Relaxed);
        let on = c.general.replace_taskbar && !self.run.trial;
        for s in &mut self.screens {
            s.reserve(&self.st, on);
        }
    }

    pub fn refresh_apps(&mut self) {
        if self.apps_at.is_none_or(|t| t.elapsed().as_secs() > 600) {
            self.apps_at = Some(Instant::now());
            jobs::apps(&self.link);
        }
    }
    /// Look at the apps again in `ms`, and twice more: Windows takes some seconds to put a new shortcut into its own
    /// list, or to drop one, and does not say when it has.
    fn apps_changed(&mut self, ms: u64) {
        self.apps_at = None;
        self.apps_again = vec![10_000, 4000];
        self.later(Tick::Apps, ms);
    }
    fn refresh_search(&mut self) {
        if self.panel() != Some(&What::Start) {
            return;
        }
        let q = self.st.draft(Field::Search).to_string();
        if q.trim().is_empty() {
            return;
        }
        self.st.results = crate::search::refresh(&self.st, &q, &self.st.results);
        self.st.selected = self.st.selected.min(self.st.results.len().saturating_sub(1));
    }

    /// Exchange pins that cannot be started for the apps they stand for.
    fn mend_pins(&mut self) {
        let st = &mut self.st;
        let apps: Vec<(&str, &str)> = st.apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
        let shared = shared(&st.apps);
        let mend = |v: &[String]| smooth_core::tasks::mend(v, &st.shortcuts, &apps, &shared);
        let (bar, start) = (st.cfg.bar.pins.as_deref().map(mend), st.cfg.bar.start_pins.as_deref().map(mend));
        st.taskbar_pins = mend(&st.taskbar_pins);
        self.set(|c| (c.bar.pins, c.bar.start_pins) = (bar, start));
    }

    /// Read the list of windows and match them with apps.
    pub fn windows(&mut self) {
        let list = self.lister.list();
        let st = &mut self.st;
        let apps: Vec<(&str, &str)> = st.apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
        let shared = shared(&st.apps);
        let mut owner = HashMap::new();
        for w in &list {
            let was = st.owner.get(&w.hwnd).map_or("", |o| o);
            let app = smooth_core::tasks::match_window(&w.aumid, &w.exe, &w.title, was, &apps, &shared);
            let id = smooth_core::tasks::group_id(&w.aumid, &w.exe, app, &st.shortcuts, &apps);
            owner.insert(w.hwnd, id);
        }
        let pairs: Vec<(isize, String)> = list.iter().map(|w| (w.hwnd, owner[&w.hwnd].clone())).collect();
        let pins = st.pins().to_vec();
        if st.cfg.bar.pins.is_none() && self.pins_were != pins {
            // The taskbar's pins arrive after the first look at the windows, and again with better ids. An arrangement
            // of one's own is in the settings.
            smooth_core::tasks::pins_first(&mut st.order, &pins);
            self.pins_were.clone_from(&pins);
        }
        let tasks = smooth_core::tasks::arrange(&mut st.order, &pins, &pairs, &st.cfg.bar.hidden_apps);
        for id in owner.values() {
            if id.contains(":\\") && !st.apps.iter().any(|a| a.id == *id) && !st.names.contains_key(id) {
                st.names.insert(id.clone(), util::file_stem(id));
                jobs::describe(&self.link, id.clone());
            }
        }
        for t in smooth_core::tasks::opened(&st.tasks, &tasks).filter(|t| t.id.contains(":\\") && st.icons.borrow().contains_key(&t.id)) {
            // Its picture was looked for while there was no window to ask.
            self.to.loader.load(t.id.clone(), t.windows.first().copied());
        }
        // The bars show no titles, only what opens above them does.
        let same = |a: &wins::Win, b: &wins::Win| a.hwnd == b.hwnd && a.minimized == b.minimized && a.monitor == b.monitor && a.aumid == b.aumid && a.exe == b.exe;
        let open = self.shown.panel.is_some() || self.shown.cargo.is_some();
        if tasks != st.tasks || list.len() != st.wins.len() || !list.iter().zip(&st.wins).all(|(a, b)| same(a, b) && (!open || a.title == b.title)) {
            self.dirty |= topic::APPS;
        }
        st.attention.retain(|h| owner.contains_key(h));
        (st.wins, st.owner, st.tasks) = (list, owner, tasks);
        self.recent.retain(|h| wins::exists(*h));
        self.activated();
        // The last window of the app that is being looked at is gone, so there is nothing to look at.
        if matches!(self.panel(), Some(What::Windows(id)) if !self.st.owner.values().any(|o| o == id)) {
            self.close(!self.soft);
        }
        if let Some(p) = &self.passing {
            // The question of Windows about an administrator belongs to what was started, and may wait minimized.
            let asks = |w: &&wins::Win| if w.minimized { wins::is_consent(w.hwnd) } else { !p.known.contains(&w.hwnd) };
            let h = self.st.wins.iter().find(asks).map(|w| w.hwnd);
            if let Some(h) = h {
                self.pass_to(h);
            }
        }
    }

    /// Step aside on screens where something covers everything; respect the Start and switcher preferences in games.
    pub fn look_around(&mut self) {
        let foreground = wins::foreground();
        // Start takes focus from the game. Keep checking the window it will return to.
        let front = if self.game && self.panel().is_some() && self.before != 0 && self.screens.iter().any(|s| s.input == foreground) { self.before } else { foreground };
        let mut covered: Vec<isize> = vec![];
        self.reached.clear();
        for s in self.screens.iter().filter(|s| s.desk.is_none()) {
            for e in Edge::ALL.iter().copied().filter(|e| self.st.cfg.bar.hide(*e) == Hide::Covered) {
                let area = s.area(&self.st, e);
                if self.st.wins.iter().any(|w| !w.minimized && wins::reaches(w.hwnd, s.m.id, area)) {
                    self.reached.push((s.m.id, e));
                }
            }
            // What is in front on that screen decides, not only what has the keyboard.
            let top = self.st.wins.iter().find(|w| w.monitor == s.m.id && !w.minimized).map(|w| w.hwnd);
            if [Some(front), top].into_iter().flatten().any(|h| wins::fullscreen(h) == Some(s.m.id)) {
                covered.push(s.m.id);
            }
        }
        let front_is_game = !covered.is_empty() && {
            let exe = self.st.wins.iter().find(|w| w.hwnd == front).map(|w| w.exe.to_lowercase()).unwrap_or_default();
            let known = exe.contains("\\steamapps\\common\\") || self.st.cfg.games.exes.iter().any(|e| exe.ends_with(&e.to_lowercase())) || wins::listed_game(&exe);
            wins::fullscreen(front).is_some() && known || wins::game_running()
        };
        let front_is_shell_overlay = self.game && !front_is_game && wins::shell_overlay(front);
        let game = step_aside_game(self.st.cfg.games.step_aside, self.game, !covered.is_empty(), front_is_game, front_is_shell_overlay);
        if game != self.game {
            self.game = game;
            if game {
                self.cancel(Tick::Reveal);
                self.revealed = None;
                self.close(false);
                self.take_keys();
            } else {
                self.take_over();
            }
            for s in &self.screens {
                s.vanish(game);
            }
            self.dirty |= topic::CLOCK;
        }
        if let Some((m, e)) = self.revealed {
            // Shown by the pointer at the edge; hidden again once the pointer is elsewhere.
            let near = !self.game && !covered.contains(&m) && self.screens.iter().any(|s| s.m.id == m && self.near(s, e));
            let busy = self.shown.panel.is_some() || self.shown.menu.is_some() || !matches!(self.grab, crate::input::Grab::None);
            if !near && !busy {
                self.revealed = None;
            } else {
                self.after(Tick::Look, 400);
            }
        }
        self.covered = covered;
        // The settings stay open next to other windows, but not on top of a video.
        if self.shown.panel.as_ref().is_some_and(|p| matches!(p.what, What::Settings(_)) && wins::fullscreen(front) == Some(p.monitor)) {
            self.close(false);
        }
        self.aside();
    }
    /// Show as much of each bar on each screen as is wanted there.
    pub fn aside(&mut self) {
        for n in 0..self.bars().count() {
            let full = self.covered.contains(&self.screens[n].m.id) || self.game && self.covered.is_empty();
            self.screens[n].keep_off(full || self.game);
            for e in Edge::ALL {
                self.bar_aside(n, *e, full);
            }
        }
    }
    fn bar_aside(&mut self, n: usize, e: Edge, full: bool) {
        let id = self.screens[n].m.id;
        let s = &self.screens[n];
        // While they are arranged both are needed.
        let away = !self.st.arranging && (full || self.st.cfg.bar.hide(e) == Hide::Always || self.reached.contains(&(id, e)));
        // It does not leave from under the pointer, except for something that is full screen.
        if away && !full && s.side(e) == Side::Here && self.revealed.is_none() && self.near(s, e) {
            self.revealed = Some((id, e));
            self.after(Tick::Look, 400);
        }
        let s = &self.screens[n];
        let pill = self.st.cfg.bar.edge_of(Island::Pill) == Some(e);
        let open = self.shown.panel.as_ref().filter(|p| p.monitor == id);
        let middle = open.is_some_and(|p| in_the_middle(&p.what));
        // What is open belongs to one of the bars, and the other may stay away.
        let panel = open.is_some_and(|p| !in_the_middle(&p.what) && p.edge(&self.st, s.ctx) == e);
        let cargo = self.shown.cargo.as_ref().is_some_and(|c| s.concerns(c)) || self.taking.as_ref().is_some_and(|t| s.touches(t.size, t.at));
        let picker = self.shown.picker.as_ref().is_some_and(|p| p.monitor == id);
        let menu = open.is_none() && self.shown.menu.as_ref().is_some_and(|p| p.monitor == id && p.edge(&self.st, s.ctx) == e);
        // The card of a screenshot is the pill still, and the rest of the bar stays away.
        let shot = panel && self.panel() == Some(&What::Shot);
        // Nor does the pill, while it is pointed at.
        let pointed = pill && s.side(e) == Side::Pill && matches!(self.hover, Some((w, Slot::Bar(Island::Pill), _)) if w == s.input);
        let side =
            Side::of(Scene { away, revealed: self.revealed == Some((id, e)), used: panel && !shot || menu, middle: middle || cargo || picker, news: pill && (pointed || shot || self.news(full)) });
        if s.side(e) != side {
            let from = self.along(&self.screens[n]);
            self.screens[n].step_aside(&self.st, self.motion, e, side, from);
            self.dirty |= topic::CLOCK;
        }
        if pointed {
            self.after(Tick::Look, 400);
        }
    }
    /// Has the pill something to say that is worth coming out for? Over a video only the volume and the brightness are.
    fn news(&self, full: bool) -> bool {
        let (st, now) = (&self.st, Instant::now());
        let secs = Duration::from_secs(st.cfg.alerts.seconds as u64);
        // A code is offered for longer than anyone wants the pill in the way.
        let code = st.code.as_ref().is_some_and(|c| c.until > now && (c.copied || c.until - now + secs > CODE));
        let shot = st.shot.is_some_and(|s| s.until > now);
        st.level.is_some_and(|l| l.1 > now) || !full && (shot || st.toast.as_ref().is_some_and(|t| t.until > now) || st.hint.as_ref().is_some_and(|h| h.3 > now) || code)
    }
    /// Where the pointer is on the desktop. Automatic checks only pretend to have one.
    pub fn pointer(&self) -> (i32, i32) {
        if self.run.hands_off {
            self.last
        } else {
            util::cursor()
        }
    }
    /// How far the pointer is from the edge a bar is at, if it is on that screen.
    pub fn depth(&self, s: &Overlay, e: Edge) -> Option<i32> {
        let (x, y) = self.pointer();
        (util::monitor_at(x, y) == s.m.id).then_some(if e == Edge::Bottom { s.m.y + s.m.h - y } else { y - s.m.y })
    }
    /// Where along the bar the pointer is, if it is on that screen.
    fn along(&self, s: &Overlay) -> Option<f32> {
        let (x, y) = self.pointer();
        (util::monitor_at(x, y) == s.m.id).then(|| s.point(x - s.m.x, 0).0)
    }
    pub fn at_edge(&self, s: &Overlay, e: Edge) -> bool {
        self.depth(s, e).is_some_and(|d| (d as f32) <= (6.0 * s.scale).max(4.0))
    }
    /// Is the pointer calling a bar that is away? Not in a game, nor over what is full screen, nor while something is being dragged.
    pub fn called(&self, s: &Overlay, e: Edge) -> bool {
        let held = || util::down(VK_LBUTTON) || util::down(VK_RBUTTON);
        s.side(e) != Side::Here && s.has(e) && !self.game && !self.covered.contains(&s.m.id) && self.at_edge(s, e) && !held()
    }
    fn near(&self, s: &Overlay, e: Edge) -> bool {
        self.depth(s, e).is_some_and(|d| (d as f32) < (crate::layout::strip(&self.st, e) + 34.0).max(80.0) * s.scale)
    }

    /// Hibernate is in the power menu and in search only while Windows has it switched on.
    fn hibernate_changed(&mut self, on: bool) {
        if self.st.can_hibernate == on {
            return;
        }
        self.st.can_hibernate = on;
        self.refresh_search();
        self.dirty |= topic::POWER | topic::SEARCH | topic::VIEW;
    }

    /// Show for a moment that something small has changed.
    pub fn hint(&mut self, glyph: char, what: &str, how: &str) {
        if self.st.cfg.alerts.hints {
            self.st.hint = Some((glyph, what.into(), how.into(), Instant::now() + Duration::from_millis(1800)));
            self.dirty |= topic::PILL;
        }
    }
    /// The words that go with what is playing, as far as they are known.
    fn lyrics(&mut self) {
        let track = self.st.visible_track().filter(|_| self.st.cfg.home.lyrics);
        let known = track.and_then(|t| Some((self.songs.get(&song_key(t))?, t.duration)));
        let wanted = known.is_none() && track.is_some_and(|t| t.playing) && !self.run.hands_off;
        let lines = known.and_then(|(v, d)| lyrics::pick(v, d)).map(|s| s.lines.clone()).unwrap_or_default();
        if wanted {
            // Who skips through a list wants none of them.
            self.later(Tick::Lyrics, 1200);
        }
        if lines != self.st.lyrics {
            self.st.lyrics = lines;
            self.dirty |= topic::MEDIA;
        }
    }
    fn power(&mut self) -> bool {
        let before = self.st.battery;
        let b = power::battery();
        if b != before {
            let was = self.glass();
            self.st.battery = b;
            self.dirty |= topic::POWER;
            if self.glass() != was {
                self.wallpaper();
                // Windows needs a moment to turn it on again.
                self.later(Tick::Renew, 1500);
            }
        }
        self.hibernate_changed(power::can_hibernate());
        power_source_changed(before, b)
    }
    fn refresh_power_choices(&self) {
        let _ = self.to.power.send(power::Pick::Refresh);
    }
    fn refresh_power(&mut self) {
        self.refresh_power_choices();
        let _ = self.to.light.send(power::Cmd::Refresh);
    }
    /// Give the time since the last look to the app that was in front, unless nobody was there.
    fn screen_time(&mut self) {
        let now = util::now();
        let secs = now - self.used.1;
        self.used.1 = now;
        if self.visible && (1..=300).contains(&secs) && util::idle_seconds() < 180 && !self.used.0.is_empty() {
            let id = self.used.0.clone();
            self.st.screen.add(self.st.today(), &id, secs);
            self.unsaved.screen = true;
            self.after(Tick::Save, 60_000);
            self.dirty |= topic::SCREEN;
        }
    }

    // Panels.

    pub fn panel(&self) -> Option<&What> {
        self.shown.panel.as_ref().map(|p| &p.what)
    }
    /// The screen to open something on when nobody said which.
    pub fn here(&self) -> isize {
        let (x, y) = util::cursor();
        let m = util::monitor_at(x, y);
        if self.bars().any(|s| s.m.id == m) {
            m
        } else {
            self.st.monitor
        }
    }
    pub fn screen(&self, id: isize) -> Option<&Overlay> {
        self.screens.iter().find(|s| s.m.id == id)
    }

    /// The screens, without the window of the settings.
    pub fn bars(&self) -> impl Iterator<Item = &Overlay> {
        self.screens.iter().filter(|s| s.desk.is_none())
    }
    /// Whether that window takes the clicks for the bars of a screen.
    pub fn is_bar(&self, h: isize) -> bool {
        self.bars().any(|s| s.input == h)
    }
    /// The window of the settings, while there is one.
    pub fn desk(&self) -> Option<usize> {
        self.screens.iter().position(|s| s.desk.is_some())
    }
    /// The settings are a window like those of other programs: it stays until somebody closes it.
    fn settings(&mut self, page: Page) {
        self.close(false);
        self.commit_field();
        self.set_field(None);
        self.show_focus(None);
        let fresh = self.desk().is_none();
        if fresh {
            let size = (crate::views::settings::W, crate::views::settings::H);
            let title = format!("{} – {}", smooth_core::APP, tr("Settings"));
            let made = win::desk(&title, size, self.st.cfg.general.size.factor(), self.pointer()).and_then(|h| Overlay::window(&self.gfx, &self.st, h, page));
            let Ok(mut o) = made else { return };
            let _ = o.restyle(&self.st, self.motion, true, None);
            self.screens.push(o);
            self.prepare(&What::Settings(page));
        }
        let Some(n) = self.desk() else { return };
        self.screens[n].desk = Some(page);
        self.dirty |= topic::VIEW;
        if fresh {
            // Painted before it is seen.
            let _ = self.screens[n].refresh(&self.st, self.motion, &self.shown, topic::ALL);
        }
        win::present(self.screens[n].input, !self.run.hands_off);
    }
    fn leave_settings(&mut self) {
        let Some(n) = self.desk() else { return };
        self.at_desk = false;
        if self.shown.panel.is_none() {
            self.set_field(None);
            self.show_focus(None);
        }
        let win = self.screens[n].input;
        self.hover = self.hover.filter(|h| h.0 != win);
        self.pointer = self.pointer.filter(|p| p.0 != win);
        self.screens.remove(n);
        self.later(Tick::Trim, 5000);
        self.after(Tick::Windows, 40);
    }

    /// Open a panel. `from`: what it belongs to; found out when not given.
    pub fn open(&mut self, what: What, monitor: Option<isize>, from: Option<Rect>) {
        if let What::Settings(page) = what {
            return self.settings(page);
        }
        // Asked for in the window of the settings, it opens on the screen that one is on.
        let monitor = monitor.map(|m| if self.bars().any(|s| s.m.id == m) { m } else { self.here() });
        self.close_menu();
        self.cancel(Tick::Unhover);
        // A screen that has just lost its bar cannot show anything.
        let monitor = monitor.filter(|m| self.screen(*m).is_some()).unwrap_or_else(|| match &self.shown.panel {
            Some(p) => p.monitor,
            None => self.here(),
        });
        let island = match &what {
            What::Widget(i) => *i,
            What::Weather => Island::Weather,
            What::Day => Island::Clock,
            What::Quick(_) => Island::Quick,
            // Start belongs to its mark, which is with the apps.
            What::Windows(_) | What::Start => Island::Apps,
            _ => Island::Pill,
        };
        let from = from.or_else(|| {
            let s = self.screen(monitor)?;
            s.island(island).or_else(|| s.island(Island::Pill))
        });
        if self.game && matches!(what, What::Start | What::Switcher) {
            if let Some(screen) = self.screen(monitor) {
                screen.vanish(false);
            }
        }
        let fresh = self.panel() != Some(&what);
        let was = std::mem::take(&mut self.soft);

        self.shown.panel = Some(Panel { what: what.clone(), monitor, from: from.unwrap_or(rect(0.0, 0.0, 0.0, 0.0)) });
        self.passing = None;
        self.shown.tip = None;
        self.at_desk = false;
        self.st.monitor = monitor;
        self.focus = None;
        self.set_field(None);
        if fresh {
            self.switch_cursor = matches!(what, What::Switcher).then(|| self.pointer());
        }
        if fresh || was {
            self.prepare(&what);
        }
        self.dirty |= topic::VIEW;
        // A game can keep recentering the pointer until it loses foreground focus.
        let switcher = what == What::Switcher;
        if !self.run.hands_off && (!switcher || self.game || wins::fullscreen(wins::foreground()).is_some() || win::cursor_confined()) {
            if let Some(h) = self.screen(monitor).map(|s| s.input) {
                let front = wins::foreground();
                if front != h {
                    if !self.is_bar(front) {
                        self.before = front;
                    }
                    win::focus(h);
                }
                if switcher && wins::foreground() == h {
                    win::release_cursor();
                    self.switch_cursor = Some(self.pointer());
                }
            }
        }
    }
    /// Open by pointing: no keyboard, and it leaves with the pointer.
    pub fn open_soft(&mut self, what: What, monitor: isize, from: Rect) {
        self.shown.panel = Some(Panel { what, monitor, from });
        self.shown.tip = None;
        self.soft = true;
        self.dirty |= topic::VIEW;
    }
    /// Have ready what a panel is going to show.
    fn prepare(&mut self, w: &What) {
        self.rest_search(matches!(w, What::Quick(Quick::Bluetooth | Quick::Device)));
        match w {
            What::Start => {
                self.st.up = util::up_seconds();
                self.st.drafts.insert(Field::Search, TextBox::default());
                (self.st.results, self.st.selected) = (vec![], 0);
                self.set_field(Some(Field::Search));
                self.refresh_apps();
                self.later(Tick::Preload, 350);
                jobs::settings(&self.link);
                if self.st.cfg.search.recent {
                    jobs::recent(&self.link);
                }
            }
            What::Clips => self.open_clips(),
            What::Weather => {
                self.st.choosing_town = self.st.cfg.weather.town.is_none();
                self.new_town();
            }
            What::Home | What::Day => {
                self.st.more = false;
                self.st.day = self.st.today();
                self.st.now = util::local_now();
            }
            What::Quick(q) => {
                if matches!(q, Quick::Main | Quick::Power) {
                    self.refresh_power_choices();
                }
                self.st.night_light = os::night_light::active();
                let _ = self.to.light.send(power::Cmd::Refresh);
                let _ = self.to.net.send(net::Cmd::Refresh);
                match q {
                    Quick::Wifi | Quick::Bluetooth => {
                        self.forget_password();
                        self.after(Tick::Rescan, 0);
                        if *q == Quick::Bluetooth && !self.st.net.seeking && self.st.net.pairing.is_none() {
                            let _ = self.to.net.send(net::Cmd::Seek(false));
                        }
                    }
                    Quick::Device => self.after(Tick::Rescan, 0),
                    Quick::Network => {
                        self.st.net.info = None;
                        self.st.drafts.insert(Field::Dns, TextBox::default());
                        let _ = self.to.net.send(net::Cmd::Look(Some(self.st.wifi_at.clone())));
                    }
                    _ => {}
                }
            }
            What::Update if self.st.update.release.is_none() => self.look_for_update(),
            What::Widget(Island::Wallpaper) => jobs::wallpapers(&self.link),
            What::Widget(Island::Ai) => self.after(Tick::Limits, 0),
            What::Widget(Island::Batteries) => {
                let _ = self.to.devices.send(devices::Cmd::Look);
            }
            What::Widget(Island::ScreenTime) => {
                self.st.screen_day = 0;
                self.screen_time();
            }
            What::Widget(Island::Memory | Island::Cpu | Island::Gpu | Island::Disk | Island::Network) => {
                self.st.top.clear();
                self.later(Tick::Stats, 0);
            }
            What::Settings(_) => {
                let c = &self.st.cfg;
                for (f, t) in [(Field::Name, &c.general.name), (Field::Font, &c.look.font), (Field::Github, &c.feeds.github)] {
                    self.st.drafts.insert(f, TextBox::new(t));
                }
                self.st.autostart = crate::install::autostart();
                self.st.claude_ready = crate::install::claude_ready();
            }
            _ => {}
        }
    }
    /// Close what is open. `back`: return the keyboard to whoever had it.
    pub fn close(&mut self, back: bool) {
        self.month_wheel = Default::default();
        self.close_menu();
        self.shown.tip = None;
        let Some(p) = self.shown.panel.take() else { return };
        if p.what == What::Switcher {
            self.clear_switch();
        }
        self.commit_field();
        self.set_field(None);
        self.forget_password();
        self.rest_search(false);
        if matches!(p.what, What::Welcome(_)) && !self.st.cfg.general.welcomed {
            self.set(|c| c.general.welcomed = true);
        }
        self.focus = None;
        self.soft = false;
        self.switch_cursor = None;
        self.dirty |= topic::VIEW;
        self.later(Tick::Trim, 5000);
        let mine = wins::foreground();
        if back && self.before != 0 && self.is_bar(mine) {
            // The window that was in front may be the one that was just closed.
            let next = Some(self.before).filter(|w| wins::exists(*w)).or_else(|| self.st.wins.iter().find(|w| !w.minimized && wins::exists(w.hwnd)).map(|w| w.hwnd));
            if let Some(w) = next {
                wins::activate(w);
            }
        }
        self.before = 0;
        if self.game {
            if let Some(screen) = self.screen(p.monitor) {
                screen.vanish(true);
            }
        }
    }
    /// Nobody looks at new devices any more, so stop looking for them. `on`: somebody does.
    fn rest_search(&mut self, on: bool) {
        if self.st.net.seeking && !on {
            self.st.net.seeking = false;
            let _ = self.to.net.send(net::Cmd::SeekEnd(false));
        }
        if !on && self.st.net.pin.take().is_some() {
            let _ = self.to.net.send(net::Cmd::Answer(false));
        }
    }
    /// Begin to look for a town.
    pub fn new_town(&mut self) {
        self.st.drafts.insert(Field::Town, TextBox::default());
        self.st.towns.clear();
        self.st.asking_towns = false;
    }
    pub fn forget_password(&mut self) {
        self.st.wifi_ask = None;
        self.st.peek = false;
        self.st.drafts.remove(&Field::WifiPassword);
        if !std::mem::take(&mut self.st.wifi_at).is_empty() {
            self.st.net.info = None;
            let _ = self.to.net.send(net::Cmd::Look(None));
        }
    }
    pub fn close_menu(&mut self) {
        if self.shown.menu.take().is_some() {
            self.focus = None;
            self.dirty |= topic::VIEW;
        }
    }
    pub fn open_menu(&mut self, what: What, monitor: isize, x: f32, y: f32) {
        if let What::Menu(Menu::App(id)) = &what {
            self.st.jumps = smooth_platform::jumps::read(id);
        }
        if what == What::Menu(Menu::Power) {
            self.hibernate_changed(power::can_hibernate());
        }
        self.shown.tip = None;
        self.cancel(Tick::Tip);
        self.focus = None;
        self.shown.menu = Some(Panel { what, monitor, from: rect(x, y, 0.0, 0.0) });
        self.dirty |= topic::VIEW;
        if !self.run.hands_off {
            if let Some(h) = self.screen(monitor).map(|s| s.input) {
                if wins::foreground() != h {
                    self.before = wins::foreground();
                    win::focus(h);
                }
            }
        }
    }
    /// Whether this is already open.
    pub fn is_open(&self, w: &What, monitor: isize) -> bool {
        self.shown.panel.as_ref().is_some_and(|p| p.monitor == monitor && p.what == *w)
    }

    // Things that happen to the user.

    fn notes(&mut self, e: notify::Event) {
        if self.to.notes.is_none() {
            // Read before they were switched off.
            return;
        }
        match e {
            notify::Event::Denied => self.st.notes_denied = true,
            notify::Event::All(v, new) => {
                self.st.notes_denied = false;
                self.st.notes = v;
                // Pictures of people go when their messages do.
                let notes = &self.st.notes;
                self.st.icons.borrow_mut().retain(|k, _| k.strip_prefix(FACE).is_none_or(|p| notes.iter().any(|n| n.face.as_ref().is_some_and(|f| f.path == p))));
                let fresh: Vec<_> = self.st.notes.iter().filter(|n| new.contains(&n.id) && !self.st.cfg.alerts.muted.contains(&n.aumid)).cloned().collect();
                for n in fresh.into_iter().rev() {
                    self.toast(n);
                }
            }
        }
        self.dirty |= topic::NOTES;
    }
    pub fn quiet(&self) -> bool {
        self.st.cfg.alerts.do_not_disturb || self.st.timer.as_ref().is_some_and(|t| t.focus && t.paused.is_none())
    }
    /// Suppress pill pop-ups (including login codes and screenshots) while Windows reports a presentation or full-screen view.
    pub fn presenting_quiet(&self) -> bool {
        self.st.cfg.alerts.quiet_when_presenting && wins::presenting()
    }
    /// Let the pill say something.
    pub fn toast(&mut self, n: notify::Note) {
        // The same thing said twice: by a program and by the phone, or as a balloon that Windows
        // turns into a notification.
        let text = format!("{}\n{}", n.title, n.body);
        let again = self.said.0 == text && self.said.1.elapsed() < Duration::from_secs(4);
        self.said = (text, Instant::now());
        if again || self.told_by_shot(&n.aumid) {
            return;
        }
        // The agents of T3 Code are told about by `agents`, which knows the thread.
        if self.st.cfg.alerts.agents != Agents::Off && self.st.t3().is_some_and(|a| a.id == self.st.sender(&n)) {
            return;
        }
        if self.presenting_quiet() {
            return;
        }
        let secs = Duration::from_secs(self.st.cfg.alerts.seconds as u64);
        if self.st.cfg.alerts.codes {
            if let Some(d) = smooth_core::codes::find(&format!("{}\n{}", n.title, n.body)) {
                let from = if n.title.is_empty() { n.app.clone() } else { n.title.clone() };
                self.keep(StashKind::Code { code: d.clone(), from: from.clone() });
                self.st.code = Some(Code { digits: d, from, copied: false, until: Instant::now() + CODE });
                self.dirty |= topic::PILL;
                return;
            }
        }
        if self.st.cfg.alerts.in_pill && !self.quiet() {
            self.st.toast = Some(Toast { note: n, until: Instant::now() + secs, to: To::Sender });
            self.dirty |= topic::NOTES;
        }
    }
    /// A message of our own.
    pub fn say(&mut self, title: &str, body: &str) {
        let n = notify::Note { id: 0, app: smooth_core::APP.into(), aumid: String::new(), title: title.into(), body: body.into(), at: util::now(), face: None, link: None };
        self.st.toast = Some(Toast { note: n, until: Instant::now() + Duration::from_secs(self.st.cfg.alerts.seconds as u64), to: To::Sender });
        crate::uia::announce(self, &format!("{title} {body}"));
        self.dirty |= topic::NOTES;
    }
    /// Whether the pill would be seen saying something of our own.
    fn may_say(&self) -> bool {
        !self.game && self.st.cfg.alerts.in_pill && !self.quiet()
    }
    /// Speak up about batteries: nearly empty, full, or switched on just now.
    fn battery_news(&mut self) {
        let a = &self.st.cfg.alerts;
        let want = Wanted { low: a.battery_low, full: a.battery_full, here: a.battery_on };
        let aloud = self.may_say();
        // The pill has room for one. Another low battery comes after it, the rest the island shows.
        let Some((n, d)) = self.batteries.1.news(&self.st.devices, want, aloud).first().map(|(n, d)| (*n, (*d).clone())) else { return };
        let left = d.charge.says(self.st.cfg.batteries.steps_as_numbers);
        let text = match n {
            gear::News::Low => format!("{}: {left}", tr("Battery is running low")),
            gear::News::Full => tr("Fully charged").into(),
            gear::News::Here => format!("{}, {left}", tr("Connected")),
        };
        self.say(&d.name, &text);
        if self.st.cfg.batteries.sound {
            chime();
        }
    }
    fn tray(&mut self, e: tray::Event) {
        match e {
            tray::Event::Icons(mut v) => {
                // Without words of its own, an icon goes by the name of its program.
                for i in v.iter_mut().filter(|i| i.available() && i.tip.trim().is_empty()) {
                    let id = self.st.app_of(util::process_path(tray::owner_pid(i)).unwrap_or_default());
                    i.tip = self.st.app_name(&id);
                }
                let mut icons = self.st.icons.borrow_mut();
                icons.retain(|k, _| !k.starts_with("tray:"));
                for (i, t) in v.iter().enumerate() {
                    let b = t.image.as_ref().map(|p| Bitmap::new(p.w, p.h, p.bgra.clone()));
                    icons.insert(format!("tray:{i}"), b);
                }
                drop(icons);
                self.tray_hover.retain(&v);
                self.st.tray = v;
                self.dirty |= topic::TRAY;
            }
            tray::Event::Badges(v) => {
                self.st.badges = v.into_iter().map(|(w, p)| (w, Bitmap::new(p.w, p.h, p.bgra.clone()))).collect();
                self.dirty |= topic::APPS;
            }
            tray::Event::Balloon { hwnd, title, body } => {
                let exe = self.st.tray.iter().find(|i| i.hwnd == hwnd).and_then(|i| util::process_path(tray::owner_pid(i))).unwrap_or_default();
                let id = self.st.apps.iter().find(|a| a.target.eq_ignore_ascii_case(&exe)).map_or(exe, |a| a.id.clone());
                if !self.st.cfg.alerts.muted.contains(&id) {
                    let app = self.st.app_name(&id);
                    self.toast(notify::Note { id: 0, app, aumid: id, title, body, at: util::now(), face: None, link: None });
                }
            }
        }
    }
    /// Say when a limit is nearly used up, and when it is back.
    fn limits(&mut self) {
        let now = util::now();
        let seats = usage::seats(&self.st.cfg.ai, &self.st.accounts);
        let mut news = vec![];
        for (p, seat) in self.st.accounts.iter().zip(seats) {
            for w in &p.windows {
                let is = w.current(now);
                let was = self.used_up.insert((p.id.clone(), w.label.clone(), w.length), is.used);
                if let Some(t) = was.and_then(|was| usage::turn(was, is.used)).filter(|_| seat != Seat::Hidden) {
                    news.push((p.name.clone(), t, is));
                }
            }
        }
        if self.st.cfg.ai.warn && !self.quiet() {
            for (name, t, w) in news {
                let what = crate::views::widgets::window_name(&w);
                let limit = |used| crate::views::bar::limit(&self.st.cfg.ai, used);
                match t {
                    Turn::NearlyOut if w.resets_at > now => self.say(
                        &format!("{name}: {}", tr("limit nearly used up")),
                        &format!("{what}: {}, {}", limit(w.used), tr("resets in {}").replace("{}", &smooth_core::i18n::span(w.resets_at - now))),
                    ),
                    Turn::NearlyOut => self.say(&format!("{name}: {}", tr("limit nearly used up")), &format!("{what}: {}", limit(w.used))),
                    Turn::Fresh => self.say(&format!("{name}: {}", tr("limit is back")), &what),
                }
            }
        }
    }
    /// Agents have moved on. What matters most is told, unless the user is looking at T3 Code anyway.
    fn agents(&mut self, now: Option<Vec<Agent>>) {
        let was = std::mem::replace(&mut self.st.agents, now);
        self.dirty |= topic::APPS | topic::PILL;
        let (Some(was), Some(now)) = (was, &self.st.agents) else { return };
        let mut news = smooth_core::agents::news(&was, now);
        news.retain(|a| a.phase.wanted(self.st.cfg.alerts.agents));
        let Some(a) = news.into_iter().max_by_key(|a| (a.phase.waits(), a.phase == Phase::Failed)).cloned() else { return };
        let app = self.st.t3().map_or(String::new(), |a| a.id.clone());
        let looking = !app.is_empty() && self.st.owner.get(&self.st.active) == Some(&app);
        if looking || self.quiet() {
            return;
        }
        let body = [crate::views::bar::doing(a.phase), a.project.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        self.say(&a.title, &body);
        if let Some(t) = &mut self.st.toast {
            (t.note.app, t.note.aumid, t.to) = ("T3 Code".into(), app, To::Thread(a.id));
        }
    }
    // New versions.

    /// The first moments of this copy. If it is an update, or one that had to be taken back, that is worth a word.
    fn arrived(&mut self) {
        let kept = file("timer.json");
        if kept.exists() {
            let t: KeptTimer = store::load(&kept);
            let _ = std::fs::remove_file(kept);
            if let Some(ms) = t.now(util::now()) {
                let left = Duration::from_millis(ms as u64);
                self.st.timer = Some(Timer { total: t.total, ends: Instant::now() + left, paused: t.paused.then_some(left), focus: t.focus });
            }
        }
        let was = self.memory.clone();
        let own = Version::own();
        let news = self.memory.begin(own);
        if self.memory != was {
            crate::install::refresh();
            let _ = store::save(&crate::update::memory_file(), &self.memory);
        }
        // Whoever has just updated may ask at once what is new. Otherwise there is no hurry, and maybe no network yet.
        self.after(Tick::Update, if news == Some(News::Updated) { 1000 } else { 40_000 });
        // By then the old copy has seen that this one is well.
        self.after(Tick::Clean, 40_000);
        let own = own.to_string();
        match news {
            Some(News::Updated) => self.say_update(&tr("Smooth is now {}").replace("{}", &own), tr("Click to see what is new")),
            Some(News::Failed(v)) => self.say_update(&tr("Smooth {} did not start").replace("{}", &v), &tr("So this is {} again").replace("{}", &own)),
            None => {}
        }
    }
    /// A word about a version; a click on it shows more.
    fn say_update(&mut self, title: &str, body: &str) {
        self.say(title, body);
        if let Some(t) = &mut self.st.toast {
            t.to = To::Update;
            t.until += Duration::from_secs(6);
        }
    }
    pub fn look_for_update(&mut self) {
        if !self.st.update.busy() {
            self.st.update.stage = Stage::Looking;
            self.dirty |= topic::UPDATE;
            crate::update::look(&self.link);
        }
        if self.st.cfg.general.updates {
            // The only start there is when this was switched on after the program had started.
            self.later(Tick::Update, LOOK);
        }
    }
    fn newest(&mut self, a: Answer) {
        let u = &mut self.st.update;
        if u.busy() {
            return;
        }
        let asked = u.stage == Stage::Looking;
        u.stage = Stage::Rest;
        match a {
            Answer::Newest(r) => (u.release, u.looked) = (Some(r), Some(util::local_now())),
            Answer::Nothing => u.looked = Some(util::local_now()),
            Answer::Silence => {
                if asked {
                    u.stage = Stage::Failed(tr("GitHub does not answer").into());
                }
                self.later(Tick::Update, 30 * 60_000);
            }
        }
        self.dirty |= topic::UPDATE;
        // Told once for each version, and not while somebody wants quiet. A later look tells it then.
        let Some(v) = self.st.update.newer().map(|r| r.version) else { return };
        let looking = asked || matches!(self.panel(), Some(What::Update));
        if (looking || !self.quiet() && !self.game) && self.memory.tell(v) {
            let _ = store::save(&crate::update::memory_file(), &self.memory);
            if looking {
                return;
            }
            self.say_update(&tr("Smooth {} is here").replace("{}", &v.to_string()), tr("Click to see what is new"));
        }
    }
    /// A timer goes on in the next copy.
    fn keep_timer(&self) {
        if let Some(t) = &self.st.timer {
            let t = KeptTimer { total: t.total, left: t.left().as_millis() as i64, at: util::now(), paused: t.paused.is_some(), focus: t.focus };
            let _ = store::save(&file("timer.json"), &t);
        }
    }

    fn timer_done(&mut self) {
        let Some(t) = self.st.timer.take() else { return };
        chime();
        let len = smooth_core::i18n::exact(t.total);
        self.say(if t.focus { tr("Focus is over") } else { tr("Time is up") }, &len);
        self.dirty |= topic::TIMER;
    }

    // Settings and files.

    /// Change the settings and do whatever follows from the change.
    pub fn set(&mut self, f: impl FnOnce(&mut Config)) {
        let was = self.st.cfg.clone();
        f(&mut self.st.cfg);
        self.st.cfg.repair();
        let now = self.st.cfg.clone();
        if was == now {
            return;
        }
        self.unsaved.config = true;
        self.after(Tick::Save, 400);
        if was.look != now.look || was.general.language != now.general.language {
            if was.look.font != now.look.font {
                self.gfx.shared.set_family(&now.look.font);
            }
            self.look();
            if was.look.glass != now.look.glass {
                self.wallpaper();
            }
            self.after(Tick::Restyle, 25);
        }
        if was.general.size != now.general.size || was.bar.all_screens != now.bar.all_screens {
            let open = self.shown.panel.clone();
            self.start_over();
            // Stay in the settings while trying things out.
            if let Some(p) = open {
                self.open(p.what, Some(p.monitor), None);
            }
        }
        let g = |c: &Config| {
            let g = &c.general;
            (g.replace_taskbar, g.win_key, g.alt_tab, g.media_keys, g.clips_key && c.feeds.clipboard, c.home.notifications)
        };
        if g(&was) != g(&now) {
            self.take_over();
            self.look_around();
        }
        let strips = |c: &Config| [Edge::Bottom, Edge::Top].map(|e| (c.bar.reserves(e), c.bar.hide(e), c.bar.size(e), c.bar.top_height, (c.bar.top_fit, c.bar.top_gap), c.bar.sizes.clone()));
        if strips(&was) != strips(&now) {
            // Every maximised window has to follow, so not for each step of a slider.
            self.later(Tick::Reserve, 300);
            self.look_around();
        }
        if !now.alerts.shots || !now.feeds.clipboard {
            self.drop_shot();
        }
        if was.alerts.do_not_disturb != now.alerts.do_not_disturb && !self.run.hands_off {
            let on = now.alerts.do_not_disturb;
            util::thread("quiet", move || drop(smooth_platform::quiet::set(on)));
        }
        if was.weather.town != now.weather.town {
            self.st.weather = None;
            self.st.towns.clear();
            // What is still on its way is about the town before.
            jobs::WEATHER.next();
            jobs::TOWNS.next();
            self.st.asking_towns = false;
            self.later(Tick::Weather, 0);
        }
        if was.feeds.calendars != now.feeds.calendars {
            self.st.events.clear();
            jobs::CALENDARS.next();
            self.later(Tick::Calendars, 0);
        }
        if now.reads_notifications() != self.to.notes.is_some() {
            self.to.notes = now.reads_notifications().then(|| notify::start(self.link.post(Msg::Notes)));
            self.to.notes(notify::Cmd::Seen(self.visible));
            self.st.notes.clear();
            self.st.notes_denied = false;
        }
        if was.alerts.agents != now.alerts.agents {
            self.after(Tick::Agents, 0);
        }
        if was.ai != now.ai {
            self.after(Tick::Limits, 0);
        }
        if (was.home.lyrics, was.home.media) != (now.home.lyrics, now.home.media) {
            self.lyrics();
        }
        if was.batteries != now.batteries {
            if was.batteries.listen_only != now.batteries.listen_only {
                let _ = self.to.devices.send(devices::Cmd::ListenOnly(now.batteries.listen_only));
            }
            self.st.devices = now.batteries.wanted(&self.st.seen);
            self.batteries.1.start_over();
            if self.batteries.0 {
                self.battery_news();
            }
        }
        if now.general.updates && !was.general.updates {
            self.look_for_update();
        }
        if was.feeds.github != now.feeds.github {
            self.st.github.clear();
            jobs::GITHUB.next();
            self.later(Tick::Github, 0);
        }
        if was.bar.pins != now.bar.pins || was.bar.hidden_apps != now.bar.hidden_apps {
            self.windows();
        }
        if was.bar.pins != now.bar.pins || was.bar.start_pins != now.bar.start_pins {
            crate::search::pins_changed(&mut self.st);
        }
        if was.bar.islands().any(|i| i == Island::Disk) != now.bar.islands().any(|i| i == Island::Disk) || was.bar.disk != now.bar.disk {
            self.later(Tick::Stats, 0);
        }
        if was.bar.icons != now.bar.icons || was.bar.magnify != now.bar.magnify {
            self.after(Tick::Dress, 0);
        }
        if (was.bar.top_skin, was.bar.top_shadow) != (now.bar.top_skin, now.bar.top_shadow) {
            self.after(Tick::Dress, 0);
        }
        if (was.bar.top_clear, was.bar.dock_clear) != (now.bar.top_clear, now.bar.dock_clear) {
            self.after(Tick::Dress, 25);
        }
        self.dirty = topic::ALL;
    }

    pub fn save(&mut self) {
        let u = std::mem::take(&mut self.unsaved);
        let (st, to) = (&self.st, &self.writer);
        let mut ok = true;
        if u.config {
            ok &= st.cfg.text().and_then(|t| to.write(file(CONFIG), t.into_bytes())).is_ok();
        }
        if u.todos {
            ok &= to.save(file(TODOS), &st.todos).is_ok();
        }
        if u.own {
            ok &= to.save(file(OWN), &st.own).is_ok();
        }
        if u.stash {
            ok &= to.save(file(STASH), &st.stash).is_ok();
        }
        if u.screen {
            ok &= to.save(file(SCREEN), &st.screen).is_ok();
        }
        if u.habits {
            ok &= to.save(file(HABITS), &st.habits).is_ok();
        }
        if !ok {
            // The disk may be full or busy; what is not written yet is not forgotten.
            self.unsaved = u;
            self.later(Tick::Save, 30_000);
        }
    }
    /// The same for a file that could not be written on the other thread.
    fn not_saved(&mut self, path: &Path) {
        let u = &mut self.unsaved;
        match path.file_name().and_then(|n| n.to_str()) {
            Some(CONFIG) => u.config = true,
            Some(TODOS) => u.todos = true,
            Some(OWN) => u.own = true,
            Some(STASH) => u.stash = true,
            Some(SCREEN) => u.screen = true,
            Some(HABITS) => u.habits = true,
            _ => return,
        }
        self.after(Tick::Save, 30_000);
    }
    /// Save, and wait for the disk: the program or the computer may be gone in a moment.
    pub fn save_now(&mut self) {
        self.save();
        self.writer.finish();
    }

    pub fn quit(&mut self) {
        self.quit = true;
    }
    fn leave(&mut self) {
        self.peek(None);
        self.screen_time();
        self.save_now();
        audio::stop_listening();
        keys::stop();
        tray::stop();
        self.tray_hover.clear();
        self.screens.clear();
        if !self.run.trial {
            taskbar::give_back(Duration::from_secs(2));
        }
    }

    // For the parts of the program that live in other files.

    pub fn link_host(&self) -> isize {
        self.host
    }
    /// Whose keyboard it was before a panel took it, or 0.
    pub fn before(&self) -> isize {
        self.before
    }
}

/// Whether Smooth should step aside for a game.
/// While already stepped aside, keep hands off as long as a native Windows shell overlay (Start
/// menu, Search, Task View) holds foreground focus so a second `Win` press closes the native menu
/// instead of opening Smooth's bar and Start menu underneath it.
fn step_aside_game(enabled: bool, was_game: bool, covered: bool, front_is_game: bool, front_is_shell_overlay: bool) -> bool {
    enabled && (covered && front_is_game || was_game && front_is_shell_overlay)
}

/// Start the interface and stay in it until the end.
pub fn start(run: Run) -> Result<()> {
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    // Animations need it for as long as the thread runs.
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    // For dragging things onto the bar.
    unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
    App::new(run)?.main_loop();
    Ok(())
}

fn active_levels(listening: bool, playing: bool, incoming: [f32; os::audio::BANDS]) -> Option<[f32; os::audio::BANDS]> {
    (listening && playing).then_some(incoming)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_levels_after_pause_are_ignored() {
        let live = [0.7, 0.5, 0.9, 0.4, 0.6];
        assert_eq!(active_levels(true, true, live), Some(live));
        assert_eq!(active_levels(false, false, live), None);
        assert_eq!(active_levels(true, false, live), None);
        assert_eq!(active_levels(false, true, live), None);
    }
    #[test]
    fn step_aside_survives_native_start_menu_until_focus_leaves() {
        // Enter game mode when a fullscreen game covers a screen.
        assert!(step_aside_game(true, false, true, true, false));
        // Native Start opens over a borderless fullscreen game (still covered) -> stay stepped aside.
        assert!(step_aside_game(true, true, true, false, true));
        // Native Start opens after an exclusive fullscreen game minimizes (not covered) -> stay stepped aside.
        assert!(step_aside_game(true, true, false, false, true));
        // Focus leaves native Start for the desktop or a regular app -> exit game mode.
        assert!(!step_aside_game(true, true, false, false, false));
        assert!(!step_aside_game(true, true, true, false, false));
        // Native Start opened outside a game (or over a non-game fullscreen video) -> never enter game mode.
        assert!(!step_aside_game(true, false, false, false, true));
        assert!(!step_aside_game(true, false, true, false, true));
        // Disabling the setting exits game mode immediately even while native Start is open.
        assert!(!step_aside_game(false, true, true, true, false));
        assert!(!step_aside_game(false, true, true, false, true));
    }
    fn bat(percent: u8, charging: bool, plugged: bool, saver: bool, minutes: Option<u32>) -> power::Battery {
        power::Battery { percent, charging, plugged, saver, minutes }
    }

    #[test]
    fn power_source_changed_tracks_ac_saver_and_presence() {
        let dc = Some(bat(80, false, false, false, Some(240)));
        let ac = Some(bat(80, false, true, false, Some(240)));
        assert!(power_source_changed(dc, ac));
        assert!(power_source_changed(ac, dc));

        let dc_saver = Some(bat(80, false, false, true, Some(240)));
        assert!(power_source_changed(dc, dc_saver));
        assert!(power_source_changed(dc_saver, dc));

        assert!(power_source_changed(None, dc));
        assert!(power_source_changed(dc, None));
    }

    #[test]
    fn power_source_changed_ignores_level_charging_or_none() {
        let base = Some(bat(80, false, false, false, Some(240)));
        assert!(!power_source_changed(base, Some(bat(79, false, false, false, Some(240)))));
        assert!(!power_source_changed(base, Some(bat(80, false, false, false, Some(230)))));
        assert!(!power_source_changed(base, Some(bat(80, true, false, false, Some(240)))));
        assert!(!power_source_changed(base, Some(bat(81, true, false, false, None))));
        assert!(!power_source_changed(None, None));
    }
}
