//! Windows and their messages. Apart from synchronous queries, a window procedure records events and the program
//! reads it later, so nothing is ever called back in the middle of something else.
use smooth_platform::util::{hwnd, id};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::SystemServices::{GUID_ACTIVE_POWERSCHEME, GUID_CONSOLE_DISPLAY_STATE, GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ime {
    /// Text being composed inline, with the caret offset in characters.
    Preedit(String, usize),
    /// Final composed text to insert into the active field.
    Commit(String),
    /// The input method finished or cancelled composition.
    End,
}

/// What happened, in the order it happened. The first number is the window, points are its pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Move(isize, i32, i32),
    Leave(isize),
    Press(isize, Button, i32, i32),
    Release(isize, Button, i32, i32),
    /// The mouse was taken away in the middle of a drag.
    Lost,
    Wheel(isize, i32, i32, i32),
    Key(u16),
    Char(char),
    Ime(Ime),
    Active(isize, bool),
    /// The shell hook: code and window.
    Shell(u32, isize),
    Clipboard,
    /// The brightness of the laptop's own panel, 0–1. Also once at the beginning.
    Light(f32),
    Settings(u32),
    Display,
    /// Woke up from sleep.
    Resumed,
    /// The screen went on or off, or the session was locked or unlocked.
    Visible(bool),
    Power,
    Explorer,
    /// The session ends; keep what must be kept.
    Ending,
    /// Another instance was started with this request.
    Call(Call),
    /// Files or text dragged over a window; `None` when it leaves.
    Drag(isize, Option<(i32, i32)>),
    /// Let go at that point: files, or else text.
    Drop(isize, (i32, i32), Vec<String>, Option<String>),
    /// A screen reader or another tool wants something from the place with this number.
    Ask(isize, usize, crate::uia::Ask),
    /// The window of the settings was moved or resized, or somebody closed it.
    Placed(isize),
    Closed(isize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Show = 1,
    Quit = 2,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static TEXT_CURSOR: Cell<bool> = const { Cell::new(false) };
    static HIGH: Cell<u16> = const { Cell::new(0) };
    static CALLED: Cell<bool> = const { Cell::new(false) };
    static WATCHED: Cell<isize> = const { Cell::new(0) };
    static IDS: Cell<[u32; 3]> = const { Cell::new([0; 3]) };
    /// The window of the settings, a window like those of other programs, and how small it can be made.
    static DESK: Cell<(isize, (i32, i32))> = const { Cell::new((0, (0, 0))) };
}

// Windows asks for the minimize destination synchronously, even during a restore.
// Keep only the last painted destinations here, without borrowing the running App.
thread_local! {
    static MIN_RECTS: RefCell<Vec<(isize, [i16; 4])>> = const { RefCell::new(Vec::new()) };
}

pub fn minimize_targets(targets: impl Iterator<Item = (isize, [i16; 4])>) {
    MIN_RECTS.with_borrow_mut(|rects| {
        rects.clear();
        rects.extend(targets);
    });
}

// The shell passes a window handle followed by four signed *shorts* on Windows 11.
// Writing a Win32 RECT here would overwrite the end of the message.
#[repr(C)]
struct MinRect {
    window: isize,
    rect: [i16; 4],
}

fn answer_minimize(info: &mut MinRect) -> bool {
    MIN_RECTS.with_borrow(|rects| {
        let Some((_, rect)) = rects.iter().find(|(h, _)| *h == info.window) else { return false };
        info.rect = *rect;
        true
    })
}

unsafe fn minimize_request(l: LPARAM) -> LRESULT {
    // Only accept a synchronous request with the shell's temporary buffer on our own stack.
    let (mut low, mut high) = (0, 0);
    unsafe {
        if InSendMessageEx(None) != ISMEX_SEND {
            return LRESULT(0);
        }
        windows::Win32::System::Threading::GetCurrentThreadStackLimits(&mut low, &mut high);
        let ptr = l.0 as *mut MinRect;
        let start = low.max(std::ptr::addr_of!(l) as usize);
        if !ptr.is_aligned() || ptr.addr() <= start || ptr.addr() > high.saturating_sub(size_of::<MinRect>()) {
            return LRESULT(0);
        }
        LRESULT(answer_minimize(&mut *ptr) as isize)
    }
}

pub const WAKE: u32 = WM_APP + 1;
/// Callback of the reserved strips.
pub const STRIP: u32 = WM_APP + 2;

pub fn push(e: Ev) {
    QUEUE.with_borrow_mut(|q| {
        if let (Ev::Move(a, ..), Some(Ev::Move(b, ..))) = (&e, q.back()) {
            if a == b {
                q.pop_back();
            }
        }
        if matches!(e, Ev::Placed(_)) && q.back() == Some(&e) {
            return;
        }
        q.push_back(e);
    });
    // Many messages are sent, not posted, and `GetMessageW` handles those without returning. A
    // posted one makes it return, so that the event is not left until something else happens.
    if !CALLED.replace(true) {
        unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
}
pub fn next() -> Option<Ev> {
    let e = QUEUE.with_borrow_mut(|q| q.pop_front());
    if e.is_none() {
        CALLED.set(false);
    }
    e
}
/// The pointer over text: a text cursor.
pub fn text_cursor(on: bool) {
    if TEXT_CURSOR.replace(on) != on {
        unsafe {
            if let Ok(c) = LoadCursorW(None, if on { IDC_IBEAM } else { IDC_ARROW }) {
                SetCursor(Some(c));
            }
        }
    }
}

fn call_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("SmoothShellCall")) }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let me = id(h);
        let (x, y) = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
        let [shell, explorer, call] = IDS.get();
        let (desk, least) = DESK.get();
        // What Windows does with any window, it does with that one too.
        let plain = me == desk
            && match m {
                WM_SETCURSOR => l.0 & 0xffff != HTCLIENT as isize,
                WM_MOUSEACTIVATE | WM_SYSCOMMAND | WM_SYSKEYDOWN => true,
                _ => false,
            };
        if plain {
            return DefWindowProcW(h, m, w, l);
        }
        match m {
            WM_CLOSE if me == desk => push(Ev::Closed(me)),
            WM_SIZE | WM_MOVE if me == desk => push(Ev::Placed(me)),
            WM_GETMINMAXINFO if me == desk => (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: least.0, y: least.1 },
            WM_DPICHANGED if me == desk => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                push(Ev::Placed(me));
            }
            WM_MOUSEMOVE => {
                if WATCHED.replace(me) != me {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                push(Ev::Move(me, x, y));
            }
            // WM_MOUSELEAVE
            0x02A3 => {
                WATCHED.set(0);
                push(Ev::Leave(me));
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => push(Ev::Press(me, Button::Left, x, y)),
            WM_RBUTTONDOWN => push(Ev::Press(me, Button::Right, x, y)),
            WM_MBUTTONDOWN => push(Ev::Press(me, Button::Middle, x, y)),
            WM_LBUTTONUP => push(Ev::Release(me, Button::Left, x, y)),
            WM_RBUTTONUP => push(Ev::Release(me, Button::Right, x, y)),
            WM_MBUTTONUP => push(Ev::Release(me, Button::Middle, x, y)),
            WM_CAPTURECHANGED => push(Ev::Lost),
            WM_MOUSEWHEEL => {
                let mut p = POINT { x, y };
                let _ = ScreenToClient(h, &mut p);
                push(Ev::Wheel(me, (w.0 >> 16) as i16 as i32, p.x, p.y));
            }
            WM_SETCURSOR => {
                if let Ok(c) = LoadCursorW(None, if TEXT_CURSOR.get() { IDC_IBEAM } else { IDC_ARROW }) {
                    SetCursor(Some(c));
                }
                return LRESULT(1);
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // Keys consumed by an input method arrive as VK_PROCESSKEY; do not fire shell shortcuts for them.
                if w.0 as u16 != VK_PROCESSKEY.0 {
                    push(Ev::Key(w.0 as u16));
                }
                // Alt+F4 must reach nobody, F10 must not open a menu.
                if m == WM_KEYDOWN {
                    return LRESULT(0);
                }
            }
            WM_SYSCOMMAND | WM_CLOSE => return LRESULT(0),
            WM_IME_SETCONTEXT => {
                // We draw the composition string inline; keep only the candidate list window.
                let flags = l.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize);
                return DefWindowProcW(h, m, w, LPARAM(flags));
            }
            WM_IME_STARTCOMPOSITION => {}
            WM_IME_COMPOSITION => {
                let flags = l.0 as u32;
                let c = ImmGetContext(h);
                if !c.is_invalid() {
                    if flags & GCS_RESULTSTR.0 != 0 {
                        if let Some(s) = ime_string(c, GCS_RESULTSTR) {
                            push(Ev::Ime(Ime::Commit(s)));
                        }
                    }
                    if flags & GCS_COMPSTR.0 != 0 {
                        if let Some(s) = ime_string(c, GCS_COMPSTR) {
                            let cur = ime_cursor(c, &s);
                            push(Ev::Ime(Ime::Preedit(s, cur)));
                        }
                    } else if flags == 0 {
                        push(Ev::Ime(Ime::Preedit(String::new(), 0)));
                    }
                    let _ = ImmReleaseContext(h, c);
                }
            }
            WM_IME_ENDCOMPOSITION => push(Ev::Ime(Ime::End)),
            WM_CHAR => {
                let u = w.0 as u16;
                if (0xD800..0xDC00).contains(&u) {
                    HIGH.set(u);
                } else {
                    let pair = [HIGH.take(), u];
                    let s = if (0xDC00..0xE000).contains(&u) { &pair[..] } else { &pair[1..] };
                    if let Some(Ok(c)) = char::decode_utf16(s.iter().copied()).next() {
                        push(Ev::Char(c));
                    }
                }
            }
            WM_ACTIVATE => {
                push(Ev::Active(me, w.0 & 0xffff != WA_INACTIVE as usize));
                // This is what gives the window the keyboard.
                return DefWindowProcW(h, m, w, l);
            }
            WM_CLIPBOARDUPDATE => push(Ev::Clipboard),
            WM_SETTINGCHANGE => push(Ev::Settings(w.0 as u32)),
            WM_DISPLAYCHANGE | WM_DPICHANGED => push(Ev::Display),
            WM_POWERBROADCAST => match w.0 as u32 {
                PBT_APMRESUMEAUTOMATIC => push(Ev::Resumed),
                PBT_POWERSETTINGCHANGE => {
                    let s = &*(l.0 as *const POWERBROADCAST_SETTING);
                    if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && s.DataLength > 0 {
                        push(Ev::Visible(s.Data[0] != 0));
                    } else if s.PowerSetting == GUID_ACTIVE_POWERSCHEME {
                        push(Ev::Power);
                    } else if s.PowerSetting == GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS {
                        push(Ev::Light(s.Data[0].min(100) as f32 / 100.0));
                    }
                }
                _ => push(Ev::Power),
            },
            WM_WTSSESSION_CHANGE => match w.0 as u32 {
                WTS_SESSION_LOCK => push(Ev::Visible(false)),
                WTS_SESSION_UNLOCK => push(Ev::Visible(true)),
                _ => {}
            },
            WM_QUERYENDSESSION => {
                push(Ev::Ending);
                return LRESULT(1);
            }
            WM_ENDSESSION if w.0 != 0 => smooth_platform::taskbar::give_back(std::time::Duration::from_secs(2)),
            WM_GETOBJECT => {
                if let Some(r) = crate::uia::answer(h, w, l) {
                    return r;
                }
                return DefWindowProcW(h, m, w, l);
            }
            // ABN_FULLSCREENAPP and friends: look at the windows again.
            STRIP => push(Ev::Shell(4, 0)),
            _ if m == shell && shell != 0 && w.0 == HSHELL_GETMINRECT as usize => return minimize_request(l),
            _ if m == shell && shell != 0 => push(Ev::Shell(w.0 as u32, l.0)),
            _ if m == explorer && explorer != 0 => push(Ev::Explorer),
            _ if m == call && call != 0 => push(Ev::Call(if w.0 == Call::Quit as usize { Call::Quit } else { Call::Show })),
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

pub const CLASS: PCWSTR = w!("SmoothShell");
const HOST: PCWSTR = w!("SmoothShellHost");
const WINDOW: PCWSTR = w!("SmoothWindow");

pub fn register() -> Result<()> {
    unsafe {
        let hi = GetModuleHandleW(None)?;
        IDS.set([RegisterWindowMessageW(w!("SHELLHOOK")), RegisterWindowMessageW(w!("TaskbarCreated")), call_message()]);
        for name in [CLASS, HOST, WINDOW] {
            // The picture of the program itself, for its title bar.
            let icon = if name == WINDOW { LoadIconW(Some(hi.into()), PCWSTR(1 as _)).unwrap_or_default() } else { HICON::default() };
            let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: name, hCursor: LoadCursorW(None, IDC_ARROW)?, hIcon: icon, ..Default::default() };
            if RegisterClassW(&wc) == 0 {
                return Err(Error::from_thread());
            }
        }
        Ok(())
    }
}

/// Instances with different data are different programs.
fn home() -> HSTRING {
    smooth_platform::util::data_dir().as_os_str().into()
}
/// The window that hears about the system. Never shown.
pub fn host() -> Result<isize> {
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, HOST, &home(), WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None)?;
        let _ = RegisterShellHookWindow(h);
        for setting in [GUID_CONSOLE_DISPLAY_STATE, GUID_ACTIVE_POWERSCHEME, GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS] {
            let _ = RegisterPowerSettingNotification(h.into(), &setting, DEVICE_NOTIFY_WINDOW_HANDLE);
        }
        let _ = WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION);
        // Another instance may run without our rights, or with more; Explorer runs at medium
        // integrity and broadcasts TaskbarCreated when it restarts.
        let [shell, explorer, call] = IDS.get();
        let call = if call != 0 { call } else { call_message() };
        for msg in [shell, explorer, call] {
            if msg != 0 {
                let _ = ChangeWindowMessageFilterEx(h, msg, MSGFLT_ALLOW, None);
            }
        }
        smooth_platform::clipboard::watch(id(h));
        Ok(id(h))
    }
}

/// A pair of windows covering one screen: one that shows things and lets every click through,
/// and one that is invisible and takes the clicks, but only where something is shown.
pub fn pair(x: i32, y: i32, w: i32, h: i32) -> Result<(isize, isize)> {
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let common = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let show = CreateWindowExW(common | WS_EX_TRANSPARENT | WS_EX_LAYERED, CLASS, w!(""), WS_POPUP, x, y, w, h, None, None, Some(hi.into()), None)?;
        let _ = SetLayeredWindowAttributes(show, COLORREF(0), 255, LWA_ALPHA);
        let input = CreateWindowExW(common, CLASS, &HSTRING::from(smooth_core::APP), WS_POPUP, x, y, w, h, None, None, Some(hi.into()), None).inspect_err(|_| destroy(id(show)))?;
        // Explorer may send its messages about the reserved strips even if we run as administrator and it does not.
        for h in [show, input] {
            let _ = ChangeWindowMessageFilterEx(h, STRIP, MSGFLT_ALLOW, None);
        }
        SetWindowRgn(input, Some(CreateRectRgn(0, 0, 0, 0)), false);
        for h in [show, input] {
            // They cover the whole screen, but are not a program in full screen. Without this mark Windows takes them for one,
            // turns on "do not disturb" by itself, and notifications arrive without a sound.
            let _ = SetPropW(h, w!("NonRudeHWND"), Some(HANDLE(1 as _)));
            let on = BOOL(1);
            use windows::Win32::Graphics::Dwm::*;
            let _ = DwmSetWindowAttribute(h, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4);
            // Neither shows up in Win+Tab, and "show desktop" leaves them alone.
            let _ = DwmSetWindowAttribute(h, DWMWA_EXCLUDED_FROM_PEEK, &on as *const _ as _, 4);
        }
        Ok((id(show), id(input)))
    }
}
/// A window like those of other programs, `w`×`h` units large inside, in the middle of the monitor that
/// holds the point. `size`: how large a unit is there, apart from what the monitor says. Not shown yet.
pub fn desk(title: &str, (w, h): (f32, f32), size: f32, at: (i32, i32)) -> Result<isize> {
    use windows::Win32::UI::HiDpi::*;
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let m = MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut dpi, mut same) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let k = dpi as f32 / 96.0 * size;
        let (style, ex) = (WS_OVERLAPPEDWINDOW, WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW);
        let outer = |w: f32, h: f32| {
            let mut r = RECT { left: 0, top: 0, right: (w * k) as i32, bottom: (h * k) as i32 };
            let _ = AdjustWindowRectExForDpi(&mut r, style, false, ex, dpi);
            (r.right - r.left, r.bottom - r.top)
        };
        let room = (i.rcWork.right - i.rcWork.left, i.rcWork.bottom - i.rcWork.top);
        let (w, h) = outer(w, h);
        let (w, h) = (w.min(room.0 - 24), h.min(room.1 - 24));
        let least = outer(780.0, 420.0);
        let win = CreateWindowExW(ex, WINDOW, &HSTRING::from(title), style, i.rcWork.left + (room.0 - w) / 2, i.rcWork.top + (room.1 - h) / 2, w, h, None, None, Some(hi.into()), None)?;
        DESK.set((id(win), (least.0.min(w), least.1.min(h))));
        Ok(id(win))
    }
}
/// The part of it that is ours to paint, as if it were a screen: `None` while there is nothing to see of it.
pub fn inside(h: isize) -> Option<smooth_platform::util::Monitor> {
    unsafe {
        let w = hwnd(h);
        let (mut r, mut p) = (RECT::default(), POINT::default());
        GetClientRect(w, &mut r).ok()?;
        let _ = ClientToScreen(w, &mut p);
        let scale = windows::Win32::UI::HiDpi::GetDpiForWindow(w) as f32 / 96.0;
        (!IsIconic(w).as_bool() && r.right > 0 && r.bottom > 0).then(|| smooth_platform::util::Monitor { id: h, name: String::new(), x: p.x, y: p.y, w: r.right, h: r.bottom, scale, primary: false })
    }
}
/// Its title bar in the colour of what is below.
pub fn dye(h: isize, dark: bool, ground: smooth_core::color::Color) {
    use windows::Win32::Graphics::Dwm::*;
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let (dark, colour) = (BOOL(dark as i32), q(ground.r) | q(ground.g) << 8 | q(ground.b) << 16);
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd(h), DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd(h), DWMWA_CAPTION_COLOR, &colour as *const _ as _, 4);
    }
}
/// Bring it to the front, whatever state it is in; `keys`: with the keyboard.
pub fn present(h: isize, keys: bool) {
    unsafe {
        let _ = ShowWindow(hwnd(h), if IsIconic(hwnd(h)).as_bool() { SW_RESTORE } else { SW_SHOWNOACTIVATE });
    }
    if keys {
        focus(h);
    }
}

/// Let the window take clicks in these rounded boxes (`left, top, right, bottom, radius`) only.
pub fn region(input: isize, boxes: &[(i32, i32, i32, i32, i32)]) {
    unsafe {
        let all = CreateRectRgn(0, 0, 0, 0);
        for (l, t, r, b, q) in boxes {
            let one = CreateRoundRectRgn(*l, *t, *r + 1, *b + 1, *q * 2, *q * 2);
            CombineRgn(Some(all), Some(all), Some(one), RGN_OR);
            let _ = DeleteObject(one.into());
        }
        SetWindowRgn(hwnd(input), Some(all), false);
    }
}
pub fn visible(h: isize, on: bool) {
    unsafe {
        let _ = ShowWindow(hwnd(h), if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}
pub fn raise(h: isize) {
    unsafe {
        // The picture of what is being dragged stays above us. Behind one that is not topmost we would not be either.
        let top = |w: &HWND| IsWindowVisible(*w).as_bool() && GetWindowLongW(*w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let after = FindWindowW(w!("SysDragImage"), None).ok().filter(top).unwrap_or(HWND_TOPMOST);
        let _ = SetWindowPos(hwnd(h), Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}
pub fn destroy(h: isize) {
    unsafe {
        let _ = DestroyWindow(hwnd(h));
    }
}
/// Make the thread that owns a window look at the list of events.
pub fn nudge(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_NULL, WPARAM(0), LPARAM(0));
    }
}
/// Does one of our windows hold the mouse?
pub fn captured() -> bool {
    unsafe { !GetCapture().is_invalid() }
}
pub fn capture(h: Option<isize>) {
    unsafe {
        match h {
            Some(h) => {
                SetCapture(hwnd(h));
            }
            None => {
                let _ = ReleaseCapture();
            }
        }
    }
}
pub fn cursor_confined() -> bool {
    unsafe {
        let mut r = RECT::default();
        GetClipCursor(&mut r).is_ok() && (r.right - r.left < GetSystemMetrics(SM_CXVIRTUALSCREEN) || r.bottom - r.top < GetSystemMetrics(SM_CYVIRTUALSCREEN))
    }
}
pub fn release_cursor() {
    unsafe {
        let _ = ClipCursor(None);
        if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(Some(arrow));
        }
    }
}
/// Take the keyboard.
pub fn focus(h: isize) {
    unsafe {
        smooth_platform::util::foreground(hwnd(h));
        let _ = SetFocus(Some(hwnd(h)));
    }
}
pub fn held(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}
unsafe fn ime_string(c: HIMC, kind: IME_COMPOSITION_STRING) -> Option<String> {
    unsafe {
        let bytes = ImmGetCompositionStringW(c, kind, None, 0);
        if bytes < 0 {
            return None;
        }
        if bytes == 0 {
            return Some(String::new());
        }
        let mut buf = vec![0u16; bytes as usize / 2];
        let got = ImmGetCompositionStringW(c, kind, Some(buf.as_mut_ptr() as *mut _), bytes as u32);
        if got < 0 {
            return None;
        }
        buf.truncate(got as usize / 2);
        Some(String::from_utf16_lossy(&buf))
    }
}
fn utf16_to_char_offset(s: &str, utf16_pos: usize) -> usize {
    let mut units = 0;
    for (i, ch) in s.chars().enumerate() {
        if units >= utf16_pos {
            return i;
        }
        units += ch.len_utf16();
    }
    s.chars().count()
}
unsafe fn ime_cursor(c: HIMC, text: &str) -> usize {
    let pos = unsafe { ImmGetCompositionStringW(c, GCS_CURSORPOS, None, 0) };
    if pos <= 0 {
        0
    } else {
        utf16_to_char_offset(text, pos as usize)
    }
}
/// Tell the input method where the caret is, so its candidate window opens next to it.
pub fn caret(h: isize, x: i32, y: i32, height: i32) {
    unsafe {
        let c = ImmGetContext(hwnd(h));
        if !c.is_invalid() {
            let p = POINT { x, y };
            let _ = ImmSetCompositionWindow(c, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, rcArea: Default::default() });
            let _ = ImmSetCandidateWindow(c, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: p, rcArea: RECT { left: x, top: y, right: x + 1, bottom: y + height + 3 } });
            let _ = ImmReleaseContext(hwnd(h), c);
        }
    }
}
/// Cancel any active input-method composition on this window.
pub fn cancel_ime(h: isize) {
    unsafe {
        let c = ImmGetContext(hwnd(h));
        if !c.is_invalid() {
            let _ = ImmNotifyIME(c, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            let _ = ImmReleaseContext(hwnd(h), c);
        }
    }
}

/// Whether an instance is running and has come far enough to be spoken to.
pub fn there() -> bool {
    unsafe { FindWindowW(HOST, &home()).is_ok() }
}
/// Send a request to the instance that is already running.
pub fn call(c: Call) -> Option<u32> {
    unsafe {
        let h = FindWindowW(HOST, &home()).ok()?;
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        PostMessageW(Some(h), call_message(), WPARAM(c as usize), LPARAM(0)).ok().map(|_| pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_cursor_handles_cjk_and_surrogates() {
        assert_eq!(utf16_to_char_offset("hai'hao", 3), 3);
        assert_eq!(utf16_to_char_offset("明天下午", 2), 2);
        assert_eq!(utf16_to_char_offset("a😀b", 3), 2);
        assert_eq!(utf16_to_char_offset("a😀b", 4), 3);
        assert_eq!(utf16_to_char_offset("a😀b", 99), 3);
    }
}

#[cfg(test)]
mod minimize_tests {
    use super::*;

    #[test]
    fn only_answer_for_current_app_icons() {
        let mut info = MinRect { window: 20, rect: [1, 2, 3, 4] };
        let icon = [-640, 50, -610, 80];
        minimize_targets([(10, icon)].into_iter());
        assert!(!answer_minimize(&mut info));
        assert_eq!(info.rect, [1, 2, 3, 4]);
        info.window = 10;
        assert!(answer_minimize(&mut info));
        assert_eq!(info.rect, icon);
        minimize_targets(std::iter::empty());
        assert!(!answer_minimize(&mut info));
    }

    #[test]
    fn never_queue_the_temporary_minimize_buffer() {
        IDS.set([0xc123, 0, 0]);
        let result = unsafe { proc(HWND::default(), 0xc123, WPARAM(HSHELL_GETMINRECT as usize), LPARAM(0)) };
        IDS.set([0; 3]);
        assert_eq!(result.0, 0);
        assert_eq!(next(), None, "the buffer is valid only during the call");
    }
}
