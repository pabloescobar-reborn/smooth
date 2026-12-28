//! Notification-area icons. Programs send them to whatever window is called `Shell_TrayWnd`;
//! this one stands in front of Explorer's, keeps a copy, and passes every message on.
use crate::image::{self, Pixels};
use crate::util::{hwnd, id, text};
use crate::Post;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{WM_MOUSEHOVER, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Icon {
    pub hwnd: isize,
    pub uid: u32,
    guid: u128,
    /// The same the next time the program runs, unlike its window.
    pub key: String,
    pub tip: String,
    pub image: Option<std::sync::Arc<Pixels>>,
    pub hidden: bool,
    callback: u32,
    version: u32,
}

/// By what an icon is known again.
fn key(window: isize, uid: u32, guid: u128) -> String {
    if guid != 0 {
        return format!("guid:{guid:032x}");
    }
    let h = hwnd(window);
    if let Some(path) = crate::util::process_path(crate::wins::pid(h)) {
        return format!("app:{}:{uid}", crate::util::file_stem(&path).to_lowercase());
    }
    // A program that runs as administrator may not say which one it is.
    let mut name = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut name) };
    format!("class:{}:{uid}", String::from_utf16_lossy(&name[..n as usize]))
}

impl Icon {
    /// Whether there is anything to show.
    pub fn available(&self) -> bool {
        !self.hidden && !self.of_windows() && self.image.is_some()
    }
    /// Volume, network, battery and notifications, which Windows itself puts there.
    pub fn of_windows(&self) -> bool {
        (0x7820_AE73..=0x7820_AE76).contains(&(self.guid as u32))
    }

    fn matches(&self, guid: u128, hwnd: isize, uid: u32) -> bool {
        if guid != 0 {
            self.guid == guid
        } else {
            self.guid == 0 && self.hwnd == hwnd && self.uid == uid
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Icons(Vec<Icon>),
    /// The small pictures programs put on their taskbar buttons, most often a number, by window.
    Badges(Badges),
    /// An old-style balloon: icon owner, title, text.
    Balloon {
        hwnd: isize,
        title: String,
        body: String,
    },
}

pub type Badges = HashMap<isize, Arc<Pixels>>;

/// One request to add, change or remove an icon, as it travels between processes.
#[derive(Clone, Debug, PartialEq)]
struct Request {
    what: u32,
    hwnd: isize,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: isize,
    tip: String,
    state: u32,
    mask: u32,
    info: String,
    version: u32,
    title: String,
    guid: u128,
}
fn parse(b: &[u8]) -> Option<Request> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let s = |at: usize, n: usize| b.get(at..at + n * 2).map(|x| text(&x.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())).unwrap_or_default();
    if u(0)? != 0x3475_3423 {
        return None;
    }
    const N: usize = 8;
    Some(Request {
        what: u(4)?,
        // Handles travel as 32 bits and are sign-extended.
        hwnd: u(N + 4)? as i32 as isize,
        uid: u(N + 8)?,
        flags: u(N + 12)?,
        callback: u(N + 16)?,
        hicon: u(N + 20)? as i32 as isize,
        tip: s(N + 24, 128),
        state: u(N + 280).unwrap_or(0),
        mask: u(N + 284).unwrap_or(0),
        info: s(N + 288, 256),
        version: u(N + 800).unwrap_or(0),
        title: s(N + 804, 64),
        guid: b.get(N + 936..N + 952).map_or(0, |x| u128::from_le_bytes(x.try_into().unwrap())),
    })
}

/// An icon with its bounds in physical screen coordinates.
struct Located {
    hwnd: isize,
    uid: u32,
    guid: u128,
    place: RECT,
}
static HOVERED: Mutex<Option<Located>> = Mutex::new(None);
static CLICKED: Mutex<Option<Located>> = Mutex::new(None);

/// A program asks where its icon is (`Shell_NotifyIconGetRect`), often to put a menu there. It asks
/// twice, for the corner and for the size. Explorer would name a place on its hidden taskbar.
/// Prefer the current hover, keeping the last click available for menus after the pointer leaves.
fn whereabouts(b: &[u8], icon: &Located) -> Option<isize> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    if u(0)? != 0x3475_3423 {
        return None;
    }
    let guid = u128::from_le_bytes(b.get(24..40)?.try_into().unwrap());
    let same = if guid != 0 { guid == icon.guid } else { (u(16)? as i32 as isize, u(20)?) == (icon.hwnd, icon.uid) };
    let (x, y) = match u(4)? {
        1 => (icon.place.left, icon.place.top),
        2 => (icon.place.right - icon.place.left, icon.place.bottom - icon.place.top),
        _ => return None,
    };
    same.then_some(((y as i16 as i32) << 16 | x as u16 as i32) as isize)
}

const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SETVERSION: u32 = 4;

/// Apply a request. Returns whether the list changed, or `None` if there was no such icon.
fn apply(list: &mut Vec<Icon>, r: &Request, image: impl Fn(isize) -> Option<Pixels>, removed: impl FnOnce(Icon)) -> Option<bool> {
    let by_guid = r.flags & NIF_GUID.0 != 0 && r.guid != 0;
    let guid = if by_guid { r.guid } else { 0 };
    // A program may have an icon named by GUID and one by number, with the same number in both. Only when a change fits none
    // of them is it for the one whose GUID was left out this time.
    let same = |i: &Icon| guid == 0 && r.what != ADD && (i.hwnd, i.uid) == (r.hwnd, r.uid);
    let at = list.iter().position(|i| i.matches(guid, r.hwnd, r.uid)).or_else(|| list.iter().position(same));
    match r.what {
        DELETE => at.map(|i| {
            removed(list.remove(i));
            true
        }),
        SETVERSION => at.map(|i| {
            // Clicks are sent from a copy of the list, which has to learn it too.
            std::mem::replace(&mut list[i].version, r.version) != r.version
        }),
        ADD | MODIFY => {
            if r.what == MODIFY && at.is_none() {
                return None;
            }
            let i = at.unwrap_or_else(|| {
                list.push(Icon { hwnd: r.hwnd, uid: r.uid, guid, key: key(r.hwnd, r.uid, guid), ..Default::default() });
                list.len() - 1
            });
            let before = list[i].clone();
            let o = &mut list[i];
            // A program that names its icon by GUID may leave its window out of later requests.
            // Keep the one we know, or the icon is taken for dead and removed.
            if r.hwnd != 0 {
                (o.hwnd, o.uid) = (r.hwnd, r.uid);
            }
            if r.flags & NIF_MESSAGE.0 != 0 {
                o.callback = r.callback;
            }
            if r.flags & NIF_TIP.0 != 0 {
                o.tip = r.tip.clone();
            }
            if r.flags & NIF_ICON.0 != 0 {
                // A null icon can be the blank frame of a blinking notification.
                // Keep the slot and its hit target until the next frame arrives.
                if r.hicon == 0 {
                    if let Some(p) = &mut o.image {
                        std::sync::Arc::make_mut(p).bgra.fill(0);
                    }
                } else if let Some(p) = image(r.hicon) {
                    if o.image.as_deref() != Some(&p) {
                        o.image = Some(p.into());
                    }
                }
            }
            if r.flags & NIF_STATE.0 != 0 && r.mask & NIS_HIDDEN.0 != 0 {
                o.hidden = r.state & NIS_HIDDEN.0 != 0;
            }
            Some(before != list[i] || at.is_none())
        }
        _ => Some(false),
    }
}

/// On TaskbarCreated some programs (e.g. Proton VPN) delete their icon before adding it
/// again. The delete can come to us and the add go to Explorer's new window.
#[derive(Default)]
struct Restart {
    bar: isize,
    wait: u8,
    removed: Vec<Removed>,
}
struct Removed {
    guid: u128,
    hwnd: isize,
    uid: u32,
    pid: u32,
}
impl Restart {
    fn remember(&mut self, i: &Icon, owner: impl Fn(isize) -> u32) {
        // A delete can precede the first tick of a restart. Ignore ordinary deletes
        // while the taskbar from the last tick is still alive.
        if i.hidden || i.of_windows() || i.image.is_none() || (self.wait == 0 && owner(self.bar) != 0) {
            return;
        }
        let pid = owner(i.hwnd);
        if pid != 0 && pid != std::process::id() {
            self.removed.push(Removed { guid: i.guid, hwnd: i.hwnd, uid: i.uid, pid });
        }
    }

    /// Once the new taskbar has settled, ask only owners whose icons never came back.
    fn tick(&mut self, bar: isize, in_front: bool, icons: &[Icon], pid: impl Fn(isize) -> u32) -> Vec<isize> {
        if bar != self.bar {
            self.bar = bar;
            self.wait = 2;
            return vec![];
        }
        if self.wait == 0 {
            self.removed.clear();
            return vec![];
        }
        self.wait -= 1;
        if self.wait > 0 {
            return vec![];
        }
        let mut ask = vec![];
        for r in self.removed.drain(..) {
            if bar == 0 || !in_front || icons.iter().any(|i| i.matches(r.guid, r.hwnd, r.uid)) {
                continue;
            }
            if !ask.contains(&r.hwnd) && pid(r.hwnd) == r.pid {
                ask.push(r.hwnd);
            }
        }
        ask
    }
}

/// Keep the badge of a window, or take it away. Returns whether anything changed.
fn put_badge(all: &mut Badges, window: isize, image: Option<Pixels>) -> bool {
    match image {
        Some(p) if all.get(&window).is_some_and(|old| **old == p) => false,
        Some(p) => {
            all.insert(window, p.into());
            true
        }
        None => all.remove(&window).is_some(),
    }
}

/// A program that was running before us sent its icon to Explorer, and may later only change it. Such a change can say all
/// there is to know, and then the icon is taken over. The program still hears that we did not know it, so that it may
/// add the icon again in the proper way.
fn adopt(list: &mut Vec<Icon>, r: Request, image: impl Fn(isize) -> Option<Pixels>) -> bool {
    let all = NIF_MESSAGE.0 | NIF_ICON.0;
    r.what == MODIFY && r.hwnd != 0 && r.flags & all == all && apply(list, &Request { what: ADD, ..r }, image, drop) == Some(true)
}

struct Host {
    icons: Vec<Icon>,
    badges: Badges,
    post: Post<Event>,
    restart: Restart,
}
thread_local!(static HOST: RefCell<Option<Host>> = const { RefCell::new(None) });
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn explorer() -> Option<HWND> {
    crate::taskbar::explorer_bars().into_iter().next()
}
/// Explorer sends this to whichever window is called `Shell_TrayWnd` while it starts its taskbar.
/// Forwarded with `SendMessage`, Explorer runs the startup inside our synchronous send and
/// aborts; posted, Explorer handles it in its own loop, as it expects.
const START_TASKBAR: u32 = 0x574;
fn forward(m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(h) = explorer() else { return LRESULT(0) };
    if m == START_TASKBAR {
        let _ = unsafe { PostMessageW(Some(h), m, w, l) };
        return LRESULT(0);
    }
    pass(h, m, w, l)
}
fn pass(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let mut out = 0usize;
    unsafe {
        SendMessageTimeoutW(h, m, w, l, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 1500, Some(&mut out));
    }
    LRESULT(out as isize)
}

/// Programs look on the first taskbar for the window that keeps the list of tasks. Without it `ITaskbarList` refuses to
/// work at all, which some programs do not survive.
const TASKS: PCWSTR = w!("TaskbandHWND");
/// `ITaskbarList3::SetOverlayIcon`: a window and its icon. Not documented; from the notes of ManagedShell.
const OVERLAY: u32 = WM_USER + 79;

/// Explorer's own list of tasks. It has a new one whenever it starts again.
fn real_tasks() -> Option<HWND> {
    thread_local!(static KNOWN: Cell<isize> = const { Cell::new(0) });
    let known = hwnd(KNOWN.get());
    unsafe {
        if IsWindow(Some(known)).as_bool() {
            return Some(known);
        }
        let real = GetPropW(explorer()?, TASKS);
        KNOWN.set(real.0 as isize);
        (!real.is_invalid()).then_some(HWND(real.0))
    }
}

/// Stands in for Explorer's list of tasks: looks at the badges and passes everything on, so Explorer has them too.
unsafe extern "system" fn tasks_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m < WM_USER {
            return DefWindowProcW(h, m, w, l);
        }
        if m == OVERLAY {
            // The icon belongs to the program and may be gone once it has its answer.
            let image = if l.0 != 0 && wanted() { image::from_hicon(HICON(l.0 as _)) } else { None };
            let news = HOST.with_borrow_mut(|host| {
                let host = host.as_mut()?;
                put_badge(&mut host.badges, w.0 as isize, image).then(|| (host.post.clone(), host.badges.clone()))
            });
            if let Some((p, b)) = news {
                p(Event::Badges(b));
            }
        }
        real_tasks().map_or(LRESULT(0), |real| pass(real, m, w, l))
    }
}
/// "Show badges on taskbar apps" in the settings of Windows.
fn wanted() -> bool {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    crate::util::reg_u32(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "TaskbarBadges") != Some(0)
}

const RAISE: usize = 1;
const ASK: usize = 2;
/// Not every program listens at the first call, above all while Windows is still starting. Seconds between the calls;
/// after the last one it is quiet.
const PAUSES: [u32; 5] = [2, 4, 8, 16, 30];
thread_local!(static ASKED: Cell<usize> = const { Cell::new(0) });

/// Wait for the next call, if there is one.
unsafe fn ask_later(h: HWND) {
    let n = ASKED.replace(ASKED.get() + 1);
    unsafe {
        match PAUSES.get(n) {
            Some(s) => _ = SetTimer(Some(h), ASK, s * 1000, None),
            None => _ = KillTimer(Some(h), ASK),
        }
    }
}

unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
    unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
    true.into()
}

/// Ask programs that have no icon here to send theirs again. Those that have one are left alone: some would add a second.
unsafe fn ask_missing() {
    let mut windows: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut windows as *mut _ as isize));
        // Many programs keep their icon in a window that only takes messages. No broadcast reaches those.
        let mut after = None;
        while let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), after, None, None) {
            windows.push(h);
            after = Some(h);
            // The order can change while we walk through it.
            if windows.len() > 20_000 {
                break;
            }
        }
        let mut skip: HashSet<u32> = HOST.with_borrow(|host| host.iter().flat_map(|x| &x.icons).map(owner_pid).collect());
        skip.insert(std::process::id());
        skip.extend(explorer().map(crate::wins::pid));
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        for h in windows {
            if !skip.contains(&crate::wins::pid(h)) {
                // Posted, so a program that hangs cannot hold us up.
                let _ = PostMessageW(Some(h), created, WPARAM(0), LPARAM(0));
            }
        }
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COPYDATA => {
                let c = &*(l.0 as *const COPYDATASTRUCT);
                if c.dwData == 3 && !c.lpData.is_null() {
                    let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
                    let lookup = |slot: &Mutex<Option<Located>>| slot.lock().unwrap().as_ref().and_then(|i| whereabouts(bytes, i));
                    if let Some(at) = lookup(&HOVERED).or_else(|| lookup(&CLICKED)) {
                        return LRESULT(at);
                    }
                }
                let through = forward(m, w, l);
                if c.dwData != 1 || c.lpData.is_null() {
                    return through;
                }
                let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
                let Some(r) = parse(bytes) else { return through };
                let mut ok = through;
                let mut events = vec![];
                HOST.with_borrow_mut(|host| {
                    let Some(host) = host else { return };
                    match apply(&mut host.icons, &r, |i| image::from_hicon(HICON(i as _)), |i| host.restart.remember(&i, window_pid)) {
                        Some(changed) => {
                            ok = LRESULT(1);
                            if changed {
                                events.push((host.post.clone(), Event::Icons(host.icons.clone())));
                            }
                        }
                        None => {
                            ok = LRESULT(0);
                            // Explorer agreed to the change, so the icon is real.
                            if through.0 != 0 && adopt(&mut host.icons, r.clone(), |i| image::from_hicon(HICON(i as _))) {
                                events.push((host.post.clone(), Event::Icons(host.icons.clone())));
                            }
                        }
                    }
                    if r.what <= MODIFY && r.flags & NIF_INFO.0 != 0 && !r.info.is_empty() {
                        events.push((host.post.clone(), Event::Balloon { hwnd: r.hwnd, title: r.title.clone(), body: r.info.clone() }));
                    }
                });
                for (p, e) in events {
                    p(e);
                }
                ok
            }
            WM_TIMER if w.0 == ASK => {
                ask_missing();
                ask_later(h);
                LRESULT(0)
            }
            WM_TIMER => {
                let bar = explorer().map_or(0, id);
                // Explorer raises its own window now and then; whoever is in front gets the icons.
                let mut first = FindWindowW(w!("Shell_TrayWnd"), None).ok();
                if first.is_some_and(|f| f != h) {
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    first = FindWindowW(w!("Shell_TrayWnd"), None).ok();
                }
                let mut ask = vec![];
                let dead = HOST.with_borrow_mut(|host| {
                    let host = host.as_mut()?;
                    let n = host.icons.len();
                    host.icons.retain(|i| IsWindow(Some(hwnd(i.hwnd))).as_bool());
                    ask = host.restart.tick(bar, first == Some(h), &host.icons, window_pid);
                    (n != host.icons.len()).then(|| (host.post.clone(), host.icons.clone()))
                });
                if let Some((p, i)) = dead {
                    p(Event::Icons(i));
                }
                for owner in ask {
                    let _ = PostMessageW(Some(hwnd(owner)), RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
                }
                let bare = HOST.with_borrow_mut(|host| {
                    let host = host.as_mut()?;
                    let n = host.badges.len();
                    host.badges.retain(|w, _| IsWindow(Some(hwnd(*w))).as_bool());
                    (n != host.badges.len()).then(|| (host.post.clone(), host.badges.clone()))
                });
                if let Some((p, b)) = bare {
                    p(Event::Badges(b));
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = RemovePropW(h, TASKS);
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Everything else that programs ask of the taskbar goes to the real one.
            _ if m >= WM_USER => forward(m, w, l),
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

/// Do something that has to reach Explorer's own taskbar. Some versions of Windows lose what we ask of it on
/// the way through our window, so that one steps back for a moment. Waits for Explorer: only for the thread that may.
pub fn direct<R>(ask: impl FnOnce() -> R) -> R {
    let h = WINDOW.load(Relaxed);
    let to = |z| unsafe {
        if h != 0 {
            let _ = SetWindowPos(hwnd(h), Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    };
    to(HWND_BOTTOM);
    let r = ask();
    to(HWND_TOPMOST);
    r
}

/// Start collecting icons. Programs are asked to send theirs again.
pub fn start(post: Post<Event>) {
    if WINDOW.load(Relaxed) != 0 {
        return;
    }
    crate::util::thread("tray", move || unsafe {
        let Ok(hi) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
        RegisterClassW(&wc);
        HOST.set(Some(Host { icons: vec![], badges: Badges::new(), post, restart: Restart::default() }));
        let Ok(h) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Shell_TrayWnd"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None) else { return };
        // Programs look for the notification area inside.
        let _ = CreateWindowExW(Default::default(), w!("Static"), None, WS_CHILD, 0, 0, 0, 0, Some(h), None, Some(hi.into()), None);
        // Programs running as administrator are allowed to talk to us, and so are the ones below.
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        // When Smooth runs elevated, UIPI blocks Explorer (medium integrity) from sending
        // internal Shell_TrayWnd messages (such as WM_USER + 449 for 4-finger touchpad virtual
        // desktop switching) to our proxy window. Allow the WM_USER taskbar range so `proc`
        // can forward them to Explorer's real Shell_TrayWnd.
        for msg in WM_USER..WM_USER + 1024 {
            let _ = ChangeWindowMessageFilterEx(h, msg, MSGFLT_ALLOW, None);
        }
        let bar = explorer().map_or(0, id);
        HOST.with_borrow_mut(|host| {
            if let Some(host) = host {
                host.restart.bar = bar;
            }
        });
        let tasks = WNDCLASSW { lpfnWndProc: Some(tasks_proc), hInstance: hi.into(), lpszClassName: w!("SmoothTasks"), ..Default::default() };
        RegisterClassW(&tasks);
        let tasks = CreateWindowExW(Default::default(), w!("SmoothTasks"), None, Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(hi.into()), None).ok();
        if let Some(t) = tasks.or_else(real_tasks) {
            let _ = SetPropW(h, TASKS, Some(HANDLE(t.0)));
        }
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        WINDOW.store(id(h), Relaxed);
        SetTimer(Some(h), RAISE, 2000, None);
        let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
        // And for their badges. WPF sets them again when it hears of a new button; others wait until theirs changes.
        let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarButtonCreated")), WPARAM(0), LPARAM(0));
        ask_later(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        if let Some(t) = tasks {
            let _ = DestroyWindow(t);
        }
        let _ = UnregisterClassW(w!("SmoothTasks"), Some(hi.into()));
        WINDOW.store(0, Relaxed);
        let _ = UnregisterClassW(w!("Shell_TrayWnd"), Some(hi.into()));
    });
}
pub fn stop() {
    let h = WINDOW.load(Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        for _ in 0..100 {
            if WINDOW.load(Relaxed) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    /// The second click; the first was already sent.
    Double,
    Right,
    Middle,
}

fn notify(i: &Icon, msg: u32, x: i32, y: i32) {
    let (w, l) = if i.version >= 4 { (((y as u16 as usize) << 16) | x as u16 as usize, ((i.uid << 16) | msg) as isize) } else { (i.uid as usize, msg as isize) };
    unsafe {
        if IsWindow(Some(hwnd(i.hwnd))).as_bool() {
            let _ = SendNotifyMessageW(hwnd(i.hwnd), i.callback, WPARAM(w), LPARAM(l));
        }
    }
}

/// Keep the callback identity across icon redraws and list reordering.
#[derive(Default)]
pub struct Hover {
    current: Option<(Icon, i32, i32)>,
    opened: bool,
}

impl Hover {
    fn same(a: &Icon, b: &Icon) -> bool {
        (a.hwnd, a.uid, a.guid, a.callback, a.version) == (b.hwnd, b.uid, b.guid, b.callback, b.version)
    }

    pub fn update(&mut self, i: &Icon, x: i32, y: i32, place: RECT) {
        if i.callback == 0 || !i.available() {
            return self.clear();
        }
        if self.current.as_ref().is_some_and(|(old, _, _)| !Self::same(old, i)) {
            self.clear();
        }
        // Publish before notifying the owner, which may immediately ask for the rectangle.
        *HOVERED.lock().unwrap() = Some(Located { hwnd: i.hwnd, uid: i.uid, guid: i.guid, place });
        if let Some((_, px, py)) = &mut self.current {
            if (*px, *py) == (x, y) {
                return;
            }
            (*px, *py) = (x, y);
        } else {
            self.current = Some((i.clone(), x, y));
        }
        notify(i, WM_MOUSEMOVE, x, y);
    }

    pub fn open(&mut self) {
        if let Some((i, x, y)) = &self.current {
            if !self.opened {
                self.opened = true;
                notify(i, WM_MOUSEHOVER, *x, *y);
                if i.version >= 4 {
                    notify(i, NIN_POPUPOPEN, *x, *y);
                }
            }
        }
    }

    pub fn clear(&mut self) {
        if let Some((i, x, y)) = self.current.take() {
            *HOVERED.lock().unwrap() = None;
            notify(&i, WM_MOUSELEAVE, x, y);
            if std::mem::take(&mut self.opened) && i.version >= 4 {
                notify(&i, NIN_POPUPCLOSE, x, y);
            }
        }
    }

    pub fn retain(&mut self, icons: &[Icon]) {
        if self.current.as_ref().is_some_and(|(i, _, _)| !icons.iter().any(|o| o.available() && Self::same(i, o))) {
            self.clear();
        }
    }
}

/// Tell the icon's owner it was clicked at a point on screen. `place`: where the icon itself is.
pub fn click(i: &Icon, c: Click, x: i32, y: i32, place: RECT) {
    unsafe {
        if i.callback == 0 || !IsWindow(Some(hwnd(i.hwnd))).as_bool() {
            return;
        }
        *CLICKED.lock().unwrap() = Some(Located { hwnd: i.hwnd, uid: i.uid, guid: i.guid, place });
        // Whoever shows the menu has to come to the front, or it does not notice a click elsewhere and stays open. That
        // may be another process than the one with the icon.
        crate::util::earn_foreground();
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let send = |msg| notify(i, msg, x, y);
        send(WM_MOUSEMOVE);
        match c {
            Click::Left => {
                send(WM_LBUTTONDOWN);
                send(WM_LBUTTONUP);
                if i.version >= 3 {
                    send(NIN_SELECT);
                }
            }
            Click::Double => {
                send(WM_LBUTTONDBLCLK);
                send(WM_LBUTTONUP);
            }
            Click::Right => {
                send(WM_RBUTTONDOWN);
                send(WM_RBUTTONUP);
                if i.version >= 3 {
                    send(WM_CONTEXTMENU);
                }
            }
            Click::Middle => {
                send(WM_MBUTTONDOWN);
                send(WM_MBUTTONUP);
            }
        }
    }
}
fn window_pid(w: isize) -> u32 {
    crate::wins::pid(hwnd(w))
}
pub fn owner_pid(i: &Icon) -> u32 {
    window_pid(i.hwnd)
}
pub fn double_click_time() -> std::time::Duration {
    std::time::Duration::from_millis(unsafe { GetDoubleClickTime() } as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire(what: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x3475_3423);
        put(4, what);
        put(8 + 4, 0xFFFF_FF00);
        put(8 + 8, uid);
        put(8 + 12, flags);
        put(8 + 16, 1234);
        for (i, u) in tip.encode_utf16().enumerate() {
            b[8 + 24 + i * 2..][..2].copy_from_slice(&u.to_le_bytes());
        }
        b
    }
    #[test]
    fn life_of_an_icon() {
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None, drop);
        assert_eq!(go(&mut l, wire(MODIFY, 7, 5, "x")), None, "changing an unknown icon fails");
        assert_eq!(go(&mut l, wire(ADD, 7, 5, "Zażółć")), Some(true));
        assert_eq!((l[0].tip.as_str(), l[0].hwnd, l[0].callback), ("Zażółć", -256, 1234));
        assert_eq!(go(&mut l, wire(MODIFY, 7, 4, "Zażółć")), Some(false), "same tip, nothing to redraw");
        let mut version = wire(SETVERSION, 7, 0, "");
        version[8 + 800] = 4;
        assert_eq!(go(&mut l, version.clone()), Some(true), "clicks are sent differently now");
        assert_eq!((l[0].version, go(&mut l, version)), (4, Some(false)));
        assert_eq!(go(&mut l, wire(DELETE, 7, 0, "")), Some(true));
        assert!(l.is_empty());
    }
    /// Its program was there before us, and only ever changes it.
    #[test]
    fn a_change_that_says_everything_brings_the_icon() {
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, what, flags| adopt(l, parse(&wire(what, 7, flags, "x")).unwrap(), |_| None);
        assert!(!go(&mut l, MODIFY, NIF_TIP.0 | NIF_MESSAGE.0), "no picture");
        assert!(!go(&mut l, MODIFY, NIF_TIP.0 | NIF_ICON.0), "nobody to tell about clicks");
        assert!(!go(&mut l, DELETE, 7), "it is leaving");
        assert!(l.is_empty());
        assert!(go(&mut l, MODIFY, 7));
        assert_eq!((l[0].uid, l[0].callback, l[0].tip.as_str()), (7, 1234, "x"));
        assert_eq!(apply(&mut l, &parse(&wire(ADD, 7, 7, "x")).unwrap(), |_| None, drop), Some(false), "added properly later, it stays one icon");
    }
    /// As Proton VPN does it: the window comes with the icon and is left out afterwards.
    #[test]
    fn an_icon_named_by_guid_keeps_its_window() {
        let named = |what: u32, window: u32, state: u32| {
            let mut b = wire(what, 0, NIF_GUID.0 | NIF_STATE.0, "");
            let mut put = |at: usize, v: u32| b[8 + at..][..4].copy_from_slice(&v.to_le_bytes());
            put(4, window);
            put(280, state);
            put(284, NIS_HIDDEN.0);
            put(936, 0x5048_7227);
            b
        };
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None, drop);
        assert_eq!(go(&mut l, named(ADD, 67296, NIS_HIDDEN.0)), Some(true));
        assert_eq!(go(&mut l, named(MODIFY, 0, 0)), Some(true), "it comes out of hiding");
        assert_eq!((l.len(), l[0].hwnd, l[0].hidden), (1, 67296, false));
    }
    #[test]
    fn an_icon_by_number_leaves_the_one_by_guid_alone() {
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, what: u32, guid: u128, tip: &str| {
            let flags = NIF_TIP.0 | if guid != 0 { NIF_GUID.0 } else { 0 };
            apply(l, &Request { guid, ..parse(&wire(what, 7, flags, tip)).unwrap() }, |_| None, drop)
        };
        go(&mut l, ADD, 5, "Named");
        go(&mut l, MODIFY, 0, "Renamed");
        assert_eq!((l.len(), l[0].tip.as_str()), (1, "Renamed"), "it left out the GUID");
        go(&mut l, ADD, 0, "Numbered");
        assert_eq!(l.len(), 2);
        go(&mut l, DELETE, 0, "");
        assert_eq!((l.len(), l[0].tip.as_str()), (1, "Renamed"));
    }
    #[test]
    fn ask_once_for_an_icon_that_went_to_explorer() {
        let mut restart = Restart { bar: 10, ..Default::default() };
        let owner = |h| if h == 42 { 7 } else { 0 };
        let icon = Icon { hwnd: 42, guid: 123, image: Some(Pixels { w: 1, h: 1, bgra: vec![0; 4] }.into()), ..Default::default() };
        let mut list = vec![icon.clone()];
        let mut delete = parse(&wire(DELETE, 0, NIF_GUID.0, "")).unwrap();
        delete.hwnd = 0;
        delete.guid = 123;
        // The old bar is gone, but we haven't had a timer tick yet.
        assert_eq!(apply(&mut list, &delete, |_| None, |i| restart.remember(&i, owner)), Some(true));
        assert!(list.is_empty());
        assert_eq!(restart.removed.len(), 1);
        assert!(restart.tick(0, true, &list, owner).is_empty());
        assert!(restart.tick(0, true, &list, owner).is_empty());
        assert!(restart.tick(11, false, &list, owner).is_empty());
        restart.remember(&Icon { guid: 456, ..icon }, owner);
        assert!(restart.tick(12, false, &list, owner).is_empty());
        assert!(restart.tick(12, true, &list, owner).is_empty());
        assert_eq!(restart.tick(12, true, &list, owner), [42], "one message even for two icons");
        assert!(restart.tick(12, true, &list, owner).is_empty());
    }
    #[test]
    fn skip_normal_deletes_returned_icons_and_reused_windows() {
        let mut restart = Restart { bar: 10, ..Default::default() };
        let icon = Icon { hwnd: 42, guid: 123, image: Some(Pixels { w: 1, h: 1, bgra: vec![0; 4] }.into()), ..Default::default() };
        restart.remember(&icon, |_| 7);
        assert!(restart.removed.is_empty(), "old taskbar still alive");
        let owner = |h| if h == 10 { 0 } else { 7 };
        restart.remember(&icon, owner);
        restart.remember(&Icon { hwnd: 43, guid: 0, ..icon.clone() }, owner);
        assert_eq!(restart.removed.len(), 2);
        let list = [Icon { hwnd: 44, ..icon }];
        for _ in 0..3 {
            assert!(restart.tick(11, true, &list, |h| if h == 43 { 8 } else { 7 }).is_empty());
        }
        assert!(restart.removed.is_empty());
    }
    #[test]
    fn badges_come_change_and_go() {
        let mut all = Badges::new();
        let number = |n: u8| Some(Pixels { w: 1, h: 1, bgra: vec![n; 4] });
        assert!(!put_badge(&mut all, 7, None), "there was none");
        assert!(put_badge(&mut all, 7, number(1)));
        assert!(!put_badge(&mut all, 7, number(1)), "the same one again, nothing to redraw");
        assert!(put_badge(&mut all, 7, number(2)));
        assert_eq!(all[&7].bgra[0], 2);
        assert!(put_badge(&mut all, 7, None));
        assert!(all.is_empty());
    }
    #[test]
    fn a_program_learns_where_its_icon_was_clicked() {
        let ask = |what: u32, window: u32, uid: u32, guid: u128| {
            let mut b: Vec<u8> = [0x3475_3423, what, 40, 0, window, uid].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
            b.extend(guid.to_le_bytes());
            b
        };
        // On a screen to the left of the main one.
        let mut i = Located { hwnd: -256, uid: 7, guid: 0, place: RECT { left: -300, top: 1030, right: -268, bottom: 1062 } };
        let pair = |v: Option<isize>| v.map(|v| (v as i16, (v >> 16) as i16));
        assert_eq!(pair(whereabouts(&ask(1, 0xFFFF_FF00, 7, 0), &i)), Some((-300, 1030)));
        assert_eq!(pair(whereabouts(&ask(2, 0xFFFF_FF00, 7, 0), &i)), Some((32, 32)), "the size and not the other corner");
        assert_eq!(whereabouts(&ask(1, 0xFFFF_FF00, 8, 0), &i), None, "another icon");
        assert_eq!(whereabouts(&ask(1, 0, 0, 5), &i), None);
        i.guid = 5;
        assert_eq!(pair(whereabouts(&ask(1, 0, 0, 5), &i)), Some((-300, 1030)));
        assert_eq!(whereabouts(&ask(1, 0, 0, 5)[..30], &i), None);
        assert_eq!(whereabouts(&[], &i), None);
    }
    #[test]
    fn blinking_icon_stays_available() {
        let mut list = vec![];
        let mut r = parse(&wire(ADD, 7, NIF_ICON.0, "")).unwrap();
        let pixel = |_| Some(Pixels { w: 1, h: 1, bgra: vec![255; 4] });
        r.hicon = 1;
        apply(&mut list, &r, pixel, drop);
        let old = list[0].clone();
        r.what = MODIFY;
        r.hicon = 0;
        assert_eq!(apply(&mut list, &r, pixel, drop), Some(true));
        assert!(list[0].available() && Hover::same(&list[0], &old));
        assert_eq!(list[0].image.as_ref().unwrap().bgra, [0; 4]);
        r.hicon = 1;
        apply(&mut list, &r, pixel, drop);
        assert_eq!(list[0], old);
    }
    #[test]
    fn real_window_receives_hover_without_click_or_duplicate_popup() {
        const CALLBACK: u32 = WM_APP + 8;
        thread_local! { static GOT: RefCell<Vec<(usize, isize)>> = const { RefCell::new(Vec::new()) }; }
        unsafe extern "system" fn receive(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if msg == CALLBACK {
                GOT.with_borrow_mut(|v| v.push((w.0, l.0)));
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(h, msg, w, l) }
        }
        unsafe {
            let class = w!("Smooth.TrayHover.Test");
            let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            let wc = WNDCLASSW { lpfnWndProc: Some(receive), hInstance: instance, lpszClassName: class, ..Default::default() };
            assert_ne!(RegisterClassW(&wc), 0);
            let h = CreateWindowExW(Default::default(), class, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None).unwrap();
            let mut icon = Icon { hwnd: id(h), callback: CALLBACK, uid: 3, version: 4, image: Some(Pixels { w: 1, h: 1, bgra: vec![255; 4] }.into()), ..Default::default() };
            let mut hover = Hover::default();
            let place = RECT { left: -40, top: 10, right: -8, bottom: 42 };
            hover.update(&icon, -30, 20, place);
            assert_eq!(HOVERED.lock().unwrap().as_ref().unwrap().place, place);
            icon.tip = "new".into();
            hover.update(&icon, -30, 20, place);
            hover.open();
            hover.open();
            hover.update(&icon, -29, 20, place);
            hover.retain(&[]);
            hover.clear();
            assert!(HOVERED.lock().unwrap().is_none());
            icon.version = 0;
            hover.update(&icon, 14, 33, place);
            hover.open();
            hover.clear();
            let got = GOT.take();
            let messages: Vec<_> = got.iter().map(|v| (v.1 & 65535) as u32).collect();
            assert_eq!(messages, [WM_MOUSEMOVE, WM_MOUSEHOVER, NIN_POPUPOPEN, WM_MOUSEMOVE, WM_MOUSELEAVE, NIN_POPUPCLOSE, WM_MOUSEMOVE, WM_MOUSEHOVER, WM_MOUSELEAVE]);
            assert_eq!(got[0].0 as i16, -30);
            assert_eq!(got[0].0 >> 16, 20);
            assert_eq!(got[6].0, 3);
            DestroyWindow(h).unwrap();
            UnregisterClassW(class, Some(instance)).unwrap();
        }
    }
    #[test]
    fn rubbish_is_refused() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[1; 40]), None);
        assert!(parse(&wire(ADD, 1, 0, "a")[..40]).is_some_and(|r| r.tip.is_empty()));
    }
}
