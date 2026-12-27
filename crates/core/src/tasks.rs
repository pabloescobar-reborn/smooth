//! Which app buttons the bar shows, and matching windows to apps.

/// The app that is also the desktop.
pub const EXPLORER: &str = "Microsoft.Windows.Explorer";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub id: String,
    pub windows: Vec<isize>,
    pub pinned: bool,
}

/// `order` is the user's arrangement and survives between calls; new apps go to its end.
/// `windows` are `(window, app id)`, front to back.
pub fn arrange(order: &mut Vec<String>, pins: &[String], windows: &[(isize, String)], hidden: &[String]) -> Vec<Task> {
    let mut seen = std::collections::HashSet::new();
    order.retain(|id| (pins.contains(id) || windows.iter().any(|w| w.1 == *id)) && seen.insert(id.clone()));
    for p in pins {
        if !order.contains(p) {
            // After the pin before it, so that pins keep their order when nothing was moved.
            let i = pins.iter().position(|x| x == p).unwrap_or(0);
            let at = pins[..i].iter().rev().find_map(|q| order.iter().position(|o| o == q)).map_or(0, |x| x + 1);
            order.insert(at, p.clone());
        }
    }
    // Older windows are at the back.
    for (_, id) in windows.iter().rev() {
        if !order.contains(id) {
            order.push(id.clone());
        }
    }
    order.iter().filter(|id| !hidden.contains(id)).map(|id| Task { id: id.clone(), windows: windows.iter().filter(|w| w.1 == *id).map(|w| w.0).collect(), pinned: pins.contains(id) }).collect()
}

/// Apps that had no window and have one now.
pub fn opened<'a>(before: &'a [Task], now: &'a [Task]) -> impl Iterator<Item = &'a Task> {
    now.iter().filter(|t| !t.windows.is_empty() && !before.iter().any(|b| b.id == t.id && !b.windows.is_empty()))
}

/// The window of an app to bring forward when one of its messages is clicked: the one in use, or else the
/// one that was used last. `windows` are front to back.
pub fn to_show(windows: &[isize], active: isize) -> Option<isize> {
    windows.iter().find(|w| **w == active).or(windows.first()).copied()
}

/// Window `h` is in use now. `recent` are the windows by when they were used, the last one first.
pub fn used(recent: &mut Vec<isize>, h: isize) {
    if recent.first() != Some(&h) {
        recent.retain(|w| *w != h);
        recent.insert(0, h);
    }
}

/// The windows for Alt+Tab, the last used first. Stacking alone does not tell: a window that stays on top, such as a
/// video in a small window, is in front of the ones in use. `windows` are front to back, and those that were never used
/// keep that order at the end.
pub fn by_use(windows: &[isize], recent: &[isize]) -> Vec<isize> {
    let mut out = windows.to_vec();
    out.sort_by_key(|w| recent.iter().position(|r| r == w).unwrap_or(recent.len()));
    out
}

/// Remove a tile from both Alt+Tab lists. Keep the same window selected if it
/// survives, otherwise prefer the following window and fall back to the last.
pub fn remove_switch_window(all: &mut Vec<isize>, visible: &mut Vec<isize>, selected: &mut usize, hwnd: isize) -> bool {
    let Some(i) = visible.iter().position(|h| *h == hwnd) else { return false };
    visible.remove(i);
    all.retain(|h| *h != hwnd);
    if i < *selected {
        *selected -= 1;
    }
    *selected = (*selected).min(visible.len().saturating_sub(1));
    true
}

/// Whether this id or file is Windows Terminal, which takes a path on its command line as a program to run.
pub fn is_terminal(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("windowsterminal") || name.ends_with("\\wt.exe")
}
/// The arguments that open Windows Terminal in a folder, for the folder itself or a file in it.
pub fn terminal_arguments(path: &str, folder: bool) -> String {
    let at = if folder { path } else { path.rfind('\\').map_or(path, |i| &path[..=i]) };
    format!("-d {}", arguments("", &[at.to_string()]))
}

/// The arguments that make a program open files: its own come first, then every path in quotes.
pub fn arguments(own: &str, files: &[String]) -> String {
    let quoted = files.iter().map(|f| {
        // A backslash before the last quote would make that a part of the path, as in `"C:\"`.
        let end = f.len() - f.trim_end_matches('\\').len();
        format!("\"{f}{}\"", "\\".repeat(end))
    });
    let own = Some(own.trim().to_string()).filter(|o| !o.is_empty());
    own.into_iter().chain(quoted).collect::<Vec<_>>().join(" ")
}

/// What is left of `tasks` for a screen that shows only its own windows. `pins`: whether pinned apps stay without one.
pub fn only(tasks: &[Task], pins: bool, here: impl Fn(isize) -> bool) -> Vec<Task> {
    let own = tasks.iter().map(|t| Task { id: t.id.clone(), windows: t.windows.iter().copied().filter(|w| here(*w)).collect(), pinned: t.pinned });
    own.filter(|t| !t.windows.is_empty() || pins && t.pinned).collect()
}

/// Windows for the Alt+Tab switcher. When `this_screen_only` is set, keeps only those on `screen`,
/// falling back to all windows if that screen has none.
pub fn switch_windows(wins: &[(isize, isize)], screen: isize, this_screen_only: bool) -> Vec<isize> {
    if this_screen_only {
        let own: Vec<isize> = wins.iter().filter(|&&(_, m)| m == screen).map(|&(h, _)| h).collect();
        if !own.is_empty() {
            return own;
        }
    }
    wins.iter().map(|&(h, _)| h).collect()
}

/// Pins first and in their order, then the rest as it was. For when the pins become known after the open windows.
pub fn pins_first(order: &mut [String], pins: &[String]) {
    order.sort_by_key(|id| pins.iter().position(|p| p == id).unwrap_or(pins.len()));
}

/// First Start shortcut for each Steam manifest. Both lists supply (id, name).
pub fn steam_shortcuts<'a>(apps: impl Iterator<Item = (&'a str, &'a str)>, games: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<Option<usize>> {
    let mut games = games.peekable();
    if games.peek().is_none() {
        return vec![];
    }
    let mut ids = std::collections::HashMap::new();
    let mut names = std::collections::HashMap::new();
    for (i, (id, name)) in apps.enumerate() {
        if id.starts_with("steam://rungameid/") {
            ids.entry(id).or_insert(i);
        } else {
            names.entry(name).or_insert(i);
        }
    }
    // Either kind can match. Keep the earlier shortcut, as a scan in Start order would.
    games.map(|(id, name)| ids.get(id).into_iter().chain(names.get(name)).min().copied()).collect()
}

/// Finds the installed app a window belongs to. `apps` are `(id, program behind the shortcut)`.
pub fn match_app(aumid: &str, exe: &str, apps: &[(&str, &str)]) -> Option<usize> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if !aumid.is_empty() {
        if let Some(i) = apps.iter().position(|a| same(a.0, aumid)) {
            return Some(i);
        }
    }
    if exe.is_empty() {
        return None;
    }
    // Folder windows do not say whose they are.
    if exe.to_lowercase().ends_with("\\explorer.exe") {
        if let Some(i) = apps.iter().position(|a| same(a.0, EXPLORER)) {
            return Some(i);
        }
    }
    if let Some(i) = apps.iter().position(|a| same(a.1, exe)) {
        return Some(i);
    }
    // Launchers that update themselves: `…\Name\Update.exe` or `…\Name\Name.exe` starts `…\Name\app-1.2\Name.exe`.
    let split = |p: &str| p.rfind('\\').map(|i| (p[..=i].to_lowercase(), p[i + 1..].to_lowercase()));
    let (dir, name) = split(exe)?;
    let same_name = apps.iter().position(|a| split(a.1).is_some_and(|(d, n)| (n == "update.exe" || n == name) && dir.starts_with(&d)));
    // Games are below the folder of Steam, but they are not Steam.
    if same_name.is_some() || dir.contains("\\steamapps\\") {
        return same_name;
    }
    // Programs that leave their windows to a helper further down: `…\Steam.exe` to `…\bin\steamwebhelper.exe`,
    // `…\Name.Launcher.exe` to `…\v1.2\Name.Client.exe`.
    apps.iter().position(|a| {
        split(a.1).is_some_and(|(d, n)| {
            let own = own_name(&n);
            own.len() > 2 && name.starts_with(own) && dir.len() > d.len() && dir.starts_with(&d)
        })
    })
}

/// What a program calls itself: `name.launcher.exe` is `name`.
fn own_name(file: &str) -> &str {
    file.trim_end_matches(".exe").trim_end_matches("launcher").trim_end_matches(['.', '-', '_', ' '])
}

/// Finds the installed app a window belongs to, also where one program starts several apps and only the arguments tell
/// which, as Overwolf does. `shared` has the names of such apps, and an empty one for each of the others. The title says
/// which one it is. If it does not, the window stays with the app it `was` with, or goes to the one named like the
/// program. Otherwise it is nobody's, which is better than the name and the icon of another app.
pub fn match_window(aumid: &str, exe: &str, title: &str, was: &str, apps: &[(&str, &str)], shared: &[&str]) -> Option<usize> {
    let i = match_app(aumid, exe, apps)?;
    let is_shared = |i: usize| shared.get(i).is_some_and(|n| !n.is_empty());
    if !is_shared(i) || apps[i].0.eq_ignore_ascii_case(aumid) {
        return Some(i);
    }
    let words = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let has = |long: &str, short: &str| !short.is_empty() && format!(" {long} ").contains(&format!(" {short} "));
    let program = apps[i].1;
    let all = || (0..apps.len()).filter(|j| is_shared(*j) && apps[*j].1.eq_ignore_ascii_case(program));
    // As much of the name as possible, and then as little else as possible.
    let title = words(title);
    let alike = |j: &usize| {
        let name = words(shared[*j]);
        let (short, long) = (name.len().min(title.len()), name.len().max(title.len()));
        (has(&title, &name) || has(&name, &title)).then_some((short, std::cmp::Reverse(long)))
    };
    let file = program.rsplit('\\').next().unwrap_or_default().to_lowercase();
    let titled = all().filter(|j| alike(j).is_some()).max_by_key(alike);
    titled.or_else(|| all().find(|j| apps[*j].0 == was)).or_else(|| all().find(|j| words(shared[*j]) == words(own_name(&file))))
}

/// Which task owns a media session? Each window supplies (task, app id, executable).
/// Some players publish only a file name. Two browser profiles can share that file.
pub fn media_owner<'a>(source: &str, windows: impl Iterator<Item = (&'a str, &'a str, &'a str)> + Clone) -> Option<&'a str> {
    if source.is_empty() {
        return None;
    }
    let same = |s: &str| source.eq_ignore_ascii_case(s);
    let mut exact = windows.clone().filter_map(|(task, app, _)| (same(app) || same(task)).then_some(task));
    if let Some(first) = exact.next() {
        return exact.all(|id| id == first).then_some(first);
    }
    let file = source.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"));
    let mut by_exe = windows.filter_map(|(task, _, exe)| (same(exe) || file && exe.rsplit('\\').next().is_some_and(same)).then_some(task));
    let first = by_exe.next()?;
    by_exe.all(|id| id == first).then_some(first)
}

/// A media source uses an app id or an executable name. The mixer uses full
/// paths and reserves the empty path for system sounds. Never guess by activity.
pub fn media_audio<'a>(source: &str, sessions: impl Iterator<Item = &'a str>, apps: impl Iterator<Item = (&'a str, &'a str)> + Clone, package: &str) -> Option<&'a str> {
    if source.is_empty() {
        return None;
    }
    let file = source.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"));
    let in_package = |exe: &str| !package.is_empty() && exe.split_at_checked(package.len()).is_some_and(|(dir, rest)| dir.eq_ignore_ascii_case(package) && rest.starts_with('\\'));
    let mut matches = sessions.filter(|exe| !exe.is_empty()).filter(|exe| {
        source.eq_ignore_ascii_case(exe)
            || file && exe.rsplit('\\').next().is_some_and(|name| source.eq_ignore_ascii_case(name))
            || apps.clone().any(|(id, path)| source.eq_ignore_ascii_case(id) && exe.eq_ignore_ascii_case(path))
            || in_package(exe)
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Something pinned to the Windows taskbar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shortcut {
    pub id: String,
    /// What it starts, if that is all it does. With arguments it can be anything the program does, such as a web
    /// page in a window of its own or one profile of a browser.
    pub program: String,
    /// The file of the shortcut.
    pub file: String,
}

/// The pins, with those that cannot be started exchanged for the app they stand for. That is a helper pinned
/// from its window, or a name that only the shortcut on the taskbar uses. If the program is in no list of apps, it
/// goes by its path, and if there is more to it than the program, by the shortcut. A pin that nobody recognises
/// stays as it is. `shared` as in `match_window`.
pub fn mend(pins: &[String], shortcuts: &[Shortcut], apps: &[(&str, &str)], shared: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in pins {
        let known = apps.iter().any(|a| a.0 == p);
        let shortcut = shortcuts.iter().find(|s| s.id == *p);
        let exe = if p.contains(":\\") { p } else { shortcut.map_or("", |s| &s.program) };
        let app = if known { None } else { match_window("", exe, "", "", apps, shared) };
        let id = match app {
            Some(i) => apps[i].0,
            None if known || apps.is_empty() => p,
            None if exe.is_empty() => shortcut.map_or(p, |s| &s.file),
            None => exe,
        };
        let id = id.to_string();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// A window that names itself like a shortcut on the taskbar belongs to that one: it is how the profiles of a browser
/// stay apart. Apps in the list keep their own names.
pub fn own_shortcut<'a>(aumid: &str, shortcuts: &'a [Shortcut], apps: &[(&str, &str)]) -> Option<&'a str> {
    let s = shortcuts.iter().find(|s| !aumid.is_empty() && s.id.eq_ignore_ascii_case(aumid))?;
    (s.program.is_empty() && !s.file.is_empty() && !apps.iter().any(|a| a.0.eq_ignore_ascii_case(aumid))).then_some(&s.file)
}

/// Is `aumid` a per-profile relaunch id of the app `id`? A browser gives the windows of a secondary profile an
/// id of the app's own, with a dotted suffix: `Brave` becomes `Brave.Profile 2`. The default profile keeps the
/// app's id whole, so it is not one of these.
fn is_profile(id: &str, aumid: &str) -> bool {
    let n = id.len();
    aumid.len() > n && aumid.is_char_boundary(n) && aumid[..n].eq_ignore_ascii_case(id) && aumid.as_bytes()[n] == b'.'
}

/// The bar button a window belongs to. `apps` are `(id, program behind the shortcut)`; `aumid` and `exe` may be
/// empty. Windows of one app share a button, with one exception: each browser profile keeps its own. A window
/// whose relaunch id is the app's id with a dotted profile suffix is grouped under that whole id, so profiles stay
/// apart even when none of them is pinned, while windows of the same profile share the same id and stay together.
/// `app` is the one `match_window` found. A profile pinned as its own shortcut still wins, and a program in no app list goes by its path as before.
pub fn group_id(aumid: &str, exe: &str, app: Option<usize>, shortcuts: &[Shortcut], apps: &[(&str, &str)]) -> String {
    if let Some(file) = own_shortcut(aumid, shortcuts, apps) {
        return file.to_string();
    }
    if let Some(i) = app {
        let id = apps[i].0;
        return if is_profile(id, aumid) { aumid } else { id }.to_string();
    }
    if exe.is_empty() { aumid } else { exe }.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }
    fn ids(t: &[Task]) -> String {
        t.iter().map(|t| t.id.as_str()).collect()
    }
    #[test]
    fn closing_filtered_windows_preserves_the_selection() {
        let mut all = vec![1, 2, 3, 4, 5, 6];
        let mut visible = vec![1, 3, 4, 6];
        let mut selected = 1;
        assert!(remove_switch_window(&mut all, &mut visible, &mut selected, 1));
        assert_eq!(visible[selected], 3);
        assert!(!remove_switch_window(&mut all, &mut visible, &mut selected, 1));
        assert!(remove_switch_window(&mut all, &mut visible, &mut selected, 3));
        assert_eq!(visible[selected], 4);
        selected = 1;
        assert!(remove_switch_window(&mut all, &mut visible, &mut selected, 6));
        assert_eq!(visible[selected], 4);
        assert!(remove_switch_window(&mut all, &mut visible, &mut selected, 4));
        assert!(visible.is_empty());
        assert_eq!(selected, 0);
        assert_eq!(all, [2, 5]);
    }

    #[test]
    fn steam_shortcuts_match_by_id_or_by_name_for_ordinary_links() {
        let id = "steam://rungameid/10";
        let other = "steam://rungameid/20";
        let apps = [(id, "Game"), ("Shortcut", "Other")];
        let games = [(id, "Game "), (id, "Game: Edition"), (other, "Game"), (other, "Other"), (other, "Missing")];
        assert_eq!(steam_shortcuts(apps.into_iter(), games.into_iter()), [Some(0), Some(0), None, Some(1), None]);
    }
    #[test]
    fn the_first_matching_shortcut_wins() {
        let id = "steam://rungameid/10";
        let game = (id, "Game");
        let link = ("Shortcut", "Game");
        for apps in [[link, game, game], [game, link, link], [link, link, game], [game, game, link]] {
            assert_eq!(steam_shortcuts(apps.into_iter(), std::iter::once(game)), [Some(0)]);
        }
    }
    #[test]
    fn a_message_shows_the_window_in_use() {
        assert_eq!(to_show(&[], 7), None);
        assert_eq!(to_show(&[1, 2], 7), Some(1));
        // Already in front: that one stays, instead of the next one coming or it being put away.
        assert_eq!(to_show(&[1], 1), Some(1));
        assert_eq!(to_show(&[1, 2], 2), Some(2));
    }
    #[test]
    fn a_window_on_top_does_not_take_the_place_of_the_last_used_one() {
        let (video, browser, game, notes) = (1, 2, 3, 4);
        let mut recent = vec![];
        for h in [notes, game, browser] {
            used(&mut recent, h);
        }
        // The video stays in front of everything, but nobody went to it.
        assert_eq!(by_use(&[video, browser, game, notes], &recent), [browser, game, notes, video]);
        // Back and forth between two windows.
        used(&mut recent, game);
        assert_eq!(by_use(&[video, game, browser, notes], &recent), [game, browser, notes, video]);
        // Once it was clicked it counts like any other.
        used(&mut recent, video);
        used(&mut recent, game);
        assert_eq!(by_use(&[video, game, browser, notes], &recent), [game, video, browser, notes]);
    }
    #[test]
    fn windows_that_were_never_used_keep_their_order() {
        assert_eq!(by_use(&[5, 6, 7], &[]), [5, 6, 7]);
        // One that is not in the list, such as the desktop, or a window on another virtual desktop, changes nothing.
        assert_eq!(by_use(&[5, 6, 7], &[9, 7]), [7, 5, 6]);
        assert_eq!(by_use(&[], &[9]), [0; 0]);
    }
    #[test]
    fn a_window_is_remembered_once() {
        let mut recent = vec![];
        for h in [1, 1, 2, 1] {
            used(&mut recent, h);
        }
        assert_eq!(recent, [1, 2]);
    }
    #[test]
    fn apps_that_were_opened() {
        let t = |id: &str, windows: &[isize]| Task { id: id.into(), windows: windows.to_vec(), pinned: false };
        let before = [t("a", &[]), t("b", &[1]), t("c", &[2])];
        let now = [t("a", &[3]), t("b", &[1, 4]), t("c", &[]), t("d", &[5]), t("e", &[])];
        assert_eq!(opened(&before, &now).map(|t| t.id.as_str()).collect::<String>(), "ad");
        assert_eq!(opened(&now, &now).count(), 0);
    }
    #[test]
    fn a_terminal_opens_the_folder_and_runs_nothing() {
        assert!(is_terminal("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App") && is_terminal(r"C:\Program Files\WindowsTerminal\WindowsTerminal.exe"));
        assert!(!is_terminal(r"C:\Apps\newt.exe") && !is_terminal(""));
        assert_eq!(terminal_arguments(r"C:\a b\run.exe", false), r#"-d "C:\a b\\""#);
        assert_eq!(terminal_arguments(r"C:\a b", true), r#"-d "C:\a b""#);
    }
    #[test]
    fn files_are_handed_over_in_quotes() {
        assert_eq!(arguments("", &s(&[r"C:\a b\c.txt"])), r#""C:\a b\c.txt""#);
        assert_eq!(arguments(" --profile=\"One Two\" ", &s(&[r"C:\a.txt", r"D:\b.txt"])), r#"--profile="One Two" "C:\a.txt" "D:\b.txt""#);
        assert_eq!(arguments("", &s(&[r"C:\", r"D:\x"])), r#""C:\\" "D:\x""#, "a disk keeps its quote");
    }
    #[test]
    fn pins_first_then_open_ones() {
        let mut o = vec![];
        let w = [(1, "x".to_string()), (2, "b".into()), (3, "y".into()), (4, "x".into())];
        let t = arrange(&mut o, &s(&["a", "b"]), &w, &[]);
        assert_eq!(ids(&t), "abxy");
        assert_eq!((t[2].windows.as_slice(), t[2].pinned, t[0].windows.len()), (&[1, 4][..], false, 0));
        // Moved by the user: the arrangement holds, a closed app leaves, a new pin finds its place.
        o = s(&["x", "a", "b", "y"]);
        let t = arrange(&mut o, &s(&["a", "c", "b"]), &w[..2], &[]);
        assert_eq!(ids(&t), "xacb");
        assert_eq!(ids(&arrange(&mut o, &s(&["a"]), &w, &s(&["x"]))), "aby");
    }
    #[test]
    fn a_screen_with_only_its_own_windows() {
        let w = [(1, "x".to_string()), (2, "b".into()), (3, "y".into()), (4, "x".into())];
        let all = arrange(&mut vec![], &s(&["a", "b"]), &w, &[]);
        let there = only(&all, false, |h| h == 3 || h == 4);
        assert_eq!(ids(&there), "xy");
        assert_eq!(there[0].windows, [4], "not the one on the other screen");
        let main = only(&all, true, |h| h == 1);
        assert_eq!((ids(&main).as_str(), main[1].windows.len()), ("abx", 0), "pins stay, without a mark");
    }
    #[test]
    fn switch_windows_filters_by_screen_with_fallback() {
        let wins = [(10, 1), (20, 2), (30, 1), (40, 2)];
        assert_eq!(switch_windows(&wins, 1, false), [10, 20, 30, 40]);
        assert_eq!(switch_windows(&wins, 1, true), [10, 30]);
        assert_eq!(switch_windows(&wins, 2, true), [20, 40]);
        assert_eq!(switch_windows(&wins, 3, true), [10, 20, 30, 40]);
        assert!(switch_windows(&[], 1, false).is_empty());
        assert!(switch_windows(&[], 1, true).is_empty());
    }
    #[test]
    fn a_helper_belongs_to_its_app() {
        let apps = [("Steam", r"C:\Steam\steam.exe"), ("Vpn", r"C:\P\Vpn\Vpn.Launcher.exe"), ("Go", r"C:\P\go.exe")];
        assert_eq!(match_app("", r"C:\Steam\bin\cef\steamwebhelper.exe", &apps), Some(0));
        assert_eq!(match_app("", r"C:\P\Vpn\v5.1\Vpn.Client.exe", &apps), Some(1));
        assert_eq!(match_app("", r"C:\Steam\steamapps\common\World\steamworld.exe", &apps), None, "a game is not Steam");
        assert_eq!(match_app("", r"C:\Steam\steamreport.exe", &apps), None, "next to the app, not below it");
        assert_eq!(match_app("", r"C:\P\Other\gopher.exe", &apps), None, "too short a name to go by");
    }
    #[test]
    fn apps_with_the_same_launcher_stay_apart() {
        let (launcher, window) = (r"C:\Overwolf\OverwolfLauncher.exe", r"C:\Overwolf\0.300\OverwolfBrowser.exe");
        let apps = [("Meta", launcher), ("Notes", r"C:\Notes\notes.exe"), ("Guide", launcher), ("Maps", launcher)];
        let shared = ["MetaTFT", "", "Travel Guide - Genshin", "Travel Guide"];
        let of = |title: &str, was: &str| match_window("", window, title, was, &apps, &shared).map(|i| apps[i].0);
        assert_eq!(of("MetaTFT", ""), Some("Meta"));
        assert_eq!(of("Travel Guide - Genshin", ""), Some("Guide"), "not the first one, and the longer name");
        assert_eq!(of("travel guide | Home", ""), Some("Maps"));
        assert_eq!(of("Genshin", ""), Some("Guide"), "a part of the name");
        // A title that says nothing.
        assert_eq!(of("Loading", ""), None, "nobody's, rather than somebody else's");
        assert_eq!(of("MetaTFTs", ""), None, "whole words only");
        assert_eq!(of("", ""), None);
        assert_eq!(of("Loading", "Guide"), Some("Guide"), "it was known before");
        assert_eq!(of("MetaTFT", "Guide"), Some("Meta"), "the title knows better");
        assert_eq!(of("Loading", "Notes"), None, "another program");
        // A name of its own decides, and other programs are as before.
        assert_eq!(match_window("guide", window, "MetaTFT", "", &apps, &shared), Some(2));
        assert_eq!(match_window("", r"C:\Notes\notes.exe", "MetaTFT", "", &apps, &shared), Some(1));
        assert_eq!(match_window("", window, "Loading", "", &apps, &[]), Some(0));
        // Pinned from such a window, it does not become the first app either.
        assert_eq!(mend(&s(&[window, "Guide"]), &[], &apps, &shared), s(&[window, "Guide"]));
    }
    #[test]
    fn an_app_with_a_second_shortcut_keeps_its_windows() {
        let apps = [("Safe", r"C:\Paint\Paint.exe"), ("Paint", r"C:\Paint\Paint.exe")];
        let shared = ["Paint (safe mode)", "Paint"];
        let of = |title: &str| match_window("", apps[0].1, title, "", &apps, &shared).map(|i| apps[i].0);
        assert_eq!(of("cat.png"), Some("Paint"), "named like the program");
        assert_eq!(of("cat.png - Paint"), Some("Paint"));
        assert_eq!(mend(&s(&[apps[0].1]), &[], &apps, &shared), s(&["Paint"]));
    }
    #[test]
    fn pins_that_cannot_be_started_are_exchanged() {
        let apps = [("Edge", r"C:\Edge\msedge.exe"), ("Steam", r"C:\Steam\steam.exe"), ("Vpn", r"C:\P\Vpn\Vpn.Launcher.exe")];
        let shortcuts = [("Vpn.Taskbar", r"C:\P\Vpn\Vpn.Launcher.exe"), ("Only.Pinned", r"D:\only.exe"), ("Edge", r"C:\old.exe")];
        let shortcuts = shortcuts.map(|(id, exe)| Shortcut { id: id.into(), program: exe.into(), file: format!(r"C:\Pins\{id}.lnk") });
        let pins = s(&["Edge", r"C:\Steam\bin\cef\steamwebhelper.exe", "Vpn.Taskbar", "Gone", r"C:\other.exe", "Steam", "Only.Pinned"]);
        let good = mend(&pins, &shortcuts, &apps, &[]);
        assert_eq!(good, s(&["Edge", "Steam", "Vpn", "Gone", r"C:\other.exe", r"D:\only.exe"]));
        assert_eq!(mend(&good, &shortcuts, &apps, &[]), good);
        assert_eq!(mend(&pins, &shortcuts, &[], &[]), pins, "before the apps are known");
    }
    #[test]
    fn profiles_of_a_browser_stay_apart() {
        let apps = [("Browser", r"C:\B\browser.exe")];
        let own = |n: u8| Shortcut { id: format!("Browser.UserData.Profile{n}"), program: String::new(), file: format!(r"C:\Pins\{n}\Browser.lnk") };
        let shortcuts = [own(1), own(2), Shortcut { id: "Browser".into(), program: String::new(), file: r"C:\Pins\Browser.lnk".into() }];
        let pins = s(&["Browser.UserData.Profile1", "Browser", "Browser.UserData.Profile2"]);
        assert_eq!(mend(&pins, &shortcuts, &apps, &[]), s(&[r"C:\Pins\1\Browser.lnk", "Browser", r"C:\Pins\2\Browser.lnk"]));
        assert_eq!(own_shortcut("Browser.UserData.Profile2", &shortcuts, &apps), Some(r"C:\Pins\2\Browser.lnk"));
        assert_eq!(own_shortcut("Browser", &shortcuts, &apps), None, "an app of its own");
        assert_eq!(own_shortcut("", &shortcuts, &apps), None);
        assert_eq!(own_shortcut("Browser.UserData.Profile3", &shortcuts, &apps), None);
    }
    #[test]
    fn browser_profiles_are_their_own_button() {
        let apps = [("Brave", r"C:\Brave\brave.exe"), ("Discord.Discord", r"C:\L\Discord\Update.exe")];
        let gid = |aumid, exe| group_id(aumid, exe, match_app(aumid, exe, &apps), &[], &apps);
        // The default profile keeps the browser's own id; a secondary one is grouped under its full relaunch id.
        assert_eq!(gid("Brave", r"C:\Brave\brave.exe"), "Brave");
        assert_eq!(gid("Brave.Profile 2", r"C:\Brave\brave.exe"), "Brave.Profile 2");
        // Two windows of the same profile share one button; two profiles get two.
        assert_ne!(gid("Brave.Profile 2", r"C:\Brave\brave.exe"), gid("Brave.Profile 3", r"C:\Brave\brave.exe"));
        assert_eq!(gid("Brave.Profile 2", r"C:\Brave\brave.exe"), gid("Brave.Profile 2", r"C:\Brave\brave.exe"));
        // A browser with no relaunch id (one profile, or the id did not come through) stays whole, not split.
        assert_eq!(gid("", r"C:\Brave\brave.exe"), "Brave");
        // Other apps are untouched: a helper that belongs to its app does not look like a profile of it.
        assert_eq!(gid("", r"C:\L\Discord\app-1.0\Discord.exe"), "Discord.Discord");
        // A program in no app list still goes by its path, or its id when it has no path.
        assert_eq!(gid("", r"C:\other.exe"), r"C:\other.exe");
        assert_eq!(gid("Some.Store.App", ""), "Some.Store.App");
    }
    #[test]
    fn a_pinned_profile_still_wins() {
        let apps = [("Browser", r"C:\B\browser.exe")];
        let shortcuts = [Shortcut { id: "Browser.UserData.Profile2".into(), program: String::new(), file: r"C:\Pins\2\Browser.lnk".into() }];
        // With a per-profile pin the window belongs to that shortcut, as before; without one it falls back to the
        // relaunch id so it is still kept apart.
        assert_eq!(group_id("Browser.UserData.Profile2", r"C:\B\browser.exe", Some(0), &shortcuts, &apps), r"C:\Pins\2\Browser.lnk");
        assert_eq!(group_id("Browser.UserData.Profile3", r"C:\B\browser.exe", Some(0), &shortcuts, &apps), "Browser.UserData.Profile3");
    }
    #[test]
    fn a_profile_suffix_needs_a_dot() {
        // Only a dotted suffix is a profile; a longer name that merely starts the same is a different app.
        assert!(is_profile("Brave", "Brave.Profile 2"));
        assert!(is_profile("Brave", "Brave.Default"));
        assert!(!is_profile("Brave", "Brave"));
        assert!(!is_profile("Chrome", "ChromeBeta"), "another install, not a profile");
        assert!(!is_profile("Chrome", "ChromeBeta.Profile 1"), "the prefix must be the whole id");
        assert!(!is_profile("Brave", ""));
    }
    #[test]
    fn pins_that_come_late_still_lead() {
        let w = [(1, "c".to_string()), (2, "x".into()), (3, "a".into())];
        let mut o = vec![];
        arrange(&mut o, &[], &w, &[]);
        let pins = s(&["a", "b", "c"]);
        pins_first(&mut o, &pins);
        assert_eq!(ids(&arrange(&mut o, &pins, &w, &[])), "abcx");
    }
    #[test]
    fn media_owner_needs_one_task_even_with_several_windows() {
        let work = ("work.lnk", "Browser.Work", r"C:\Apps\Browser.exe");
        let home = ("home.lnk", "Browser.Home", work.2);
        let windows = [work, home, work];
        assert_eq!(media_owner("browser.WORK", windows.into_iter()), Some("work.lnk"));
        assert_eq!(media_owner("browser.exe", windows.into_iter()), None);
        assert_eq!(media_owner(work.2, windows.into_iter()), None);
        assert_eq!(media_owner("BROWSER.exe", [work, work].into_iter()), Some("work.lnk"));
        assert_eq!(media_owner("", [("task", "", "")].into_iter()), None);
    }

    #[test]
    fn music_volume_only_targets_an_unambiguous_app() {
        let player = r"C:\Apps\Player.exe";
        let other = r"D:\Tools\Player.exe";
        let paths = ["", player, other, r"C:\Apps2\Game.exe"];
        let apps = [("Music.App", player), ("Browser", other)];
        let find = |id, dir| media_audio(id, paths.into_iter(), apps.into_iter(), dir);
        assert_eq!(find("music.app", ""), Some(player));
        assert_eq!(find(other, ""), Some(other));
        assert_eq!(find("Store!Music", r"C:\Apps"), Some(player));
        assert_eq!(find("player.exe", ""), None);
        assert_eq!(find("", ""), None);
        assert_eq!(find("Unknown", ""), None);
        assert_eq!(media_audio("PLAYER.EXE", ["", player].into_iter(), apps.into_iter(), ""), Some(player));
        assert_eq!(media_audio("Music.App", [""].into_iter(), [("Music.App", "")].into_iter(), ""), None);
        assert_eq!(media_audio("Store!Music", [player, r"C:\Apps\Other.exe"].into_iter(), apps.into_iter(), r"C:\Apps"), None);
    }

    #[test]
    fn whose_window() {
        let apps = [
            ("Brave", r"C:\Brave\brave.exe"),
            ("Discord.Discord", r"C:\L\Discord\Update.exe"),
            ("Edge", r"C:\Edge\msedge.exe"),
            ("Kit", r"C:\Windows\explorer.exe"),
            ("Microsoft.Windows.Explorer", ""),
        ];
        assert_eq!(match_app("", r"C:\Windows\Explorer.EXE", &apps), Some(4));
        assert_eq!(match_app("brave", r"C:\other.exe", &apps), Some(0));
        assert_eq!(match_app("", r"c:\edge\MSEDGE.exe", &apps), Some(2));
        assert_eq!(match_app("", r"C:\L\Discord\app-1.0\Discord.exe", &apps), Some(1));
        let apps = [("Discord.Discord", r"C:\L\Discord\Discord.exe")];
        assert_eq!(match_app("", r"C:\L\discord\app-1.0\Discord.exe", &apps), Some(0));
        assert_eq!(match_app("", r"C:\L\Discord\app-1.0\Tool.exe", &apps), None);
        assert_eq!(match_app("Unknown", r"C:\L\tool.exe", &apps), None);
        assert_eq!(match_app("", "", &[("a", "")]), None);
    }
}
