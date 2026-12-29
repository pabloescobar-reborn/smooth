//! Ranking for Start and Alt+Tab: accent-blind, forgiving, and fast enough to run on every key.

pub fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'ą' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ă' => 'a',
        'ć' | 'ç' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'ę' | 'é' | 'è' | 'ê' | 'ë' | 'ě' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ł' | 'ľ' | 'ĺ' => 'l',
        'ń' | 'ñ' | 'ň' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ő' => 'o',
        'ř' | 'ŕ' => 'r',
        'ś' | 'š' | 'ß' | 'ș' | 'ş' => 's',
        'ť' | 'ț' | 'ţ' => 't',
        'ú' | 'ù' | 'û' | 'ü' | 'ů' | 'ű' => 'u',
        'ź' | 'ż' | 'ž' => 'z',
        'ý' | 'ÿ' => 'y',
        '’' => '\'',
        c => c,
    }
}

/// A text the way it is compared: small letters without accents.
pub fn plain(text: &str) -> String {
    text.chars().flat_map(|c| fold(c).to_lowercase()).collect()
}

/// Higher is better; `None` when `query` does not match. Every query word must match somewhere.
pub fn score(query: &str, name: &str) -> Option<i32> {
    let name: Vec<char> = name.chars().collect();
    let low: Vec<char> = name.iter().map(|&c| fold(c)).collect();
    let start = |i: usize| i == 0 || !low[i - 1].is_alphanumeric() || (name[i].is_uppercase() && name[i - 1].is_lowercase()) || (low[i].is_ascii_digit() && !low[i - 1].is_ascii_digit());
    let mut total = 0;
    let mut any = false;
    for word in query.split_whitespace() {
        any = true;
        let q: Vec<char> = word.chars().map(fold).collect();
        total += word_score(&q, &low, &start)?;
    }
    any.then_some(total - (low.len() as i32) / 4)
}

fn word_score(q: &[char], low: &[char], start: &dyn Fn(usize) -> bool) -> Option<i32> {
    let n = q.len();
    if n > low.len() {
        return None;
    }
    let mut best: Option<i32> = None;
    for i in 0..=low.len() - n {
        if low[i..i + n] == *q {
            let s = if i == 0 && n == low.len() {
                1000
            } else if i == 0 {
                800
            } else if start(i) {
                600
            } else {
                300 - i.min(40) as i32
            };
            best = best.max(Some(s + n as i32 * 4));
        }
    }
    if best.is_some() {
        return best;
    }
    // Initials: "vsc" finds Visual Studio Code.
    let initials: Vec<char> = (0..low.len()).filter(|&i| low[i].is_alphanumeric() && start(i)).map(|i| low[i]).collect();
    if n >= 2 && initials.starts_with(q) {
        return Some(500 + n as i32 * 4);
    }
    // Letters in order, starting at a word, without big holes.
    if n < 3 {
        return None;
    }
    (0..low.len())
        .filter(|&i| low[i] == q[0] && start(i))
        .filter_map(|s| {
            let (mut at, mut gaps) = (s, 0i32);
            for &c in &q[1..] {
                let next = low[at + 1..].iter().position(|&x| x == c)?;
                gaps += next as i32;
                at += next + 1;
            }
            (gaps <= n as i32).then_some(200 - gaps * 15)
        })
        .max()
        // A slip of the fingers, below everything that was typed right.
        .or_else(|| (n >= 4 && (0..low.len()).any(|i| low[i] == q[0] && start(i) && slip(&q[1..], &low[i + 1..], true))).then_some(80))
}

/// Whether `q` begins `name` but for one slip, if there is one to `spare`: a wrong letter, one too many,
/// one left out, or two the wrong way round.
fn slip(q: &[char], name: &[char], spare: bool) -> bool {
    match (q, name) {
        ([], _) => true,
        ([_], []) => spare,
        (_, []) => false,
        ([a, q @ ..], [b, name @ ..]) if a == b => slip(q, name, spare),
        _ if !spare => false,
        _ => {
            slip(&q[1..], &name[1..], false)
                || slip(&q[1..], name, false)
                || slip(q, &name[1..], false)
                || (q.len() > 1 && name.len() > 1 && q[0] == name[1] && q[1] == name[0] && slip(&q[2..], &name[2..], false))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Volume,
    Brightness,
}

/// A bare command previews the current level. Only a valid percentage can change it.
pub fn level(query: &str) -> Option<(Level, Option<u8>)> {
    let mut words = query.split_whitespace();
    let kind = match words.next()?.to_ascii_lowercase().as_str() {
        "vol" => Level::Volume,
        "br" | "brightness" => Level::Brightness,
        _ => return None,
    };
    let Some(arg) = words.next() else { return Some((kind, None)) };
    let n = arg.strip_suffix('%').unwrap_or(arg);
    let value = n.parse::<u8>().ok()?;
    (n.bytes().all(|b| b.is_ascii_digit()) && value <= 100 && words.next().is_none()).then_some((kind, Some(value)))
}

/// Executable name behind a shortcut (`C:\Windows\System32\cmd.exe` → `"cmd"`), ignoring generic wrappers.
pub fn target_name(path: &str) -> Option<&str> {
    let file = path.rsplit(['\\', '/']).next().filter(|f| !f.is_empty())?;
    let (stem, ext) = file.rsplit_once('.')?;
    if stem.is_empty() || !matches!(ext.to_ascii_lowercase().as_str(), "exe" | "msc" | "cpl") {
        return None;
    }
    const WRAPPERS: [&str; 10] = ["update", "launcher", "rundll32", "msiexec", "javaw", "java", "wscript", "cscript", "conhost", "cmdow"];
    (!WRAPPERS.contains(&stem.to_ascii_lowercase().as_str())).then_some(stem)
}

/// Something Windows can be set to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub name: String,
    /// What else people call it, ready to be compared: see `words`.
    pub words: String,
    /// The page it is on, or the `{…}` of a task of the control panel.
    pub page: String,
    /// This is the page, not one thing on it.
    pub whole: bool,
}
/// The list of settings that Windows keeps for its own search (XML). Names and words are still references to its texts.
/// What only the control panel has is left out; it comes with an address nobody else can open.
pub fn settings(xml: &str) -> Vec<Setting> {
    fn tag<'a>(s: &'a str, open: &str) -> Option<&'a str> {
        let s = &s[s.find(open)? + open.len()..];
        Some(s[..s.find('<')?].trim())
    }
    let part = |s: &str| ["<GroupID>", "<SettingID>", "Type=\"Group\"", "Type=\"Setting\""].iter().any(|t| s.contains(t));
    let one = |s: &str| {
        let page = tag(s, "<PageID>").or_else(|| tag(s, "<Node Type=\"Page\">")).filter(|_| !s.contains("<DeepLink>"))?;
        let text = |t| tag(s, t).unwrap_or_default().to_string();
        Some(Setting { name: text("<Description>"), words: text("<HighKeywords>"), page: page.into(), whole: !part(s) })
    };
    xml.split("</SearchableContent>").filter_map(one).collect()
}
/// `PC info;About my PC` in the form `setting_score` compares.
pub fn words(list: &str) -> String {
    list.split(';').map(str::trim).filter(|w| !w.is_empty()).flat_map(|w| std::iter::once(';').chain(w.chars().map(fold))).collect()
}
/// There are more than a thousand of them with long names, so letters here and there in a name do not count.
pub fn setting_score(query: &str, s: &Setting) -> Option<i32> {
    let less = if s.whole { 50 } else { 65 };
    let n = query.split_whitespace().count() as i32;
    let named = score(query, &s.name).filter(|x| *x >= 500 * n);
    let called = || {
        let q = words(query);
        let mut parts = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).peekable();
        if q.chars().count() < 4 || parts.peek().is_none() {
            None
        } else if s.words.contains(&q) {
            Some(300)
        } else {
            // "name of the pc" for "name of your pc".
            parts.all(|w| s.words.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(w))).then_some(200)
        }
    };
    named.or_else(called).map(|x| x - less)
}

/// `yt lofi` and friends. Returns the label and the address.
pub fn shortcut(query: &str) -> Option<(&'static str, String)> {
    let (key, rest) = query.trim().split_once(' ')?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let (name, base) = match key.to_lowercase().as_str() {
        "yt" => ("YouTube", "https://www.youtube.com/results?search_query="),
        "gh" => ("GitHub", "https://github.com/search?q="),
        "wiki" | "w" => return Some(("Wikipedia", wikipedia(crate::i18n::language_code(), rest))),
        "maps" => ("Google Maps", "https://www.google.com/maps/search/"),
        "so" => ("Stack Overflow", "https://stackoverflow.com/search?q="),
        "crates" => ("crates.io", "https://crates.io/search?q="),
        _ => return None,
    };
    Some((name, format!("{base}{}", encode(rest))))
}

/// The one in the language on the screen. Both kinds of Chinese share one.
fn wikipedia(code: &str, what: &str) -> String {
    let language = code.split('-').next().unwrap_or(code);
    format!("https://{language}.wikipedia.org/w/index.php?search={}", encode(what))
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// `example.com/x`, `localhost:3000` or `192.168.1.1` typed into search is an address, `file.txt` is not.
pub fn as_url(q: &str) -> Option<String> {
    let q = q.trim();
    if q.contains(char::is_whitespace) {
        return None;
    }
    for scheme in ["https://", "http://"] {
        if q.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme)) {
            // A local host can be just one letter. A path or query alone is not a host.
            let authority = q[scheme.len()..].split(['/', '?', '#']).next()?;
            let host = authority.rsplit('@').next()?;
            return (!host.is_empty() && !host.starts_with(':')).then(|| q.to_string());
        }
    }
    let host = q.split(['/', '?', '#']).next()?;
    let (host, port) = host.split_once(':').unwrap_or((host, "443"));
    port.parse::<u16>().ok()?;
    // Things on this PC or in the house seldom have a certificate.
    if host.eq_ignore_ascii_case("localhost") {
        return Some(format!("http://{q}"));
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        let near = ip.is_loopback() || ip.is_private() || ip.is_link_local();
        return Some(format!("{}://{q}", if near { "http" } else { "https" }));
    }
    let tld = host.rsplit('.').next()?.to_ascii_lowercase();
    // Besides these the countries that speak a language of the interface, but not `py` and `do`: those are files.
    let known = [
        "com", "org", "net", "io", "dev", "pl", "eu", "de", "uk", "app", "ai", "gg", "tv", "me", "co", "gov", "edu", "xyz", "rs", "ar", "at", "bo", "br", "by", "ch", "cl", "cn", "cr", "cu", "cz",
        "ec", "es", "fr", "gt", "hk", "hn", "hu", "it", "jp", "kr", "kz", "mx", "ni", "pa", "pe", "pt", "ru", "sv", "tr", "tw", "uy", "ve", "vn",
    ];
    (host.contains('.') && !host.starts_with('.') && !host.contains('@') && known.contains(&tld.as_str())).then(|| format!("https://{q}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levels_are_absolute_percentages() {
        assert_eq!(level("vol 0"), Some((Level::Volume, Some(0))));
        assert_eq!(level("BR 100%"), Some((Level::Brightness, Some(100))));
        assert_eq!(level("brightness 35"), level("br 35"));
        assert_eq!(level("vol"), Some((Level::Volume, None)));
        for q in ["br -1", "vol 101", "vol +2", "br 33.3", "vol 50 foo", "browser"] {
            assert_eq!(level(q), None);
        }
    }
    fn best<'a>(q: &str, names: &[&'a str]) -> Option<&'a str> {
        names.iter().filter_map(|n| score(q, n).map(|s| (s, *n))).max_by_key(|x| x.0).map(|x| x.1)
    }
    #[test]
    fn ranks() {
        let apps = ["Visual Studio Code", "Discord", "Disk Cleanup", "Microsoft Edge", "Settings", "Źródło", "Paint 3D", "Notepad++", "Steam"];
        assert_eq!(best("disc", &apps), Some("Discord"));
        assert_eq!(best("vsc", &apps), Some("Visual Studio Code"));
        assert_eq!(best("code", &apps), Some("Visual Studio Code"));
        assert_eq!(best("zrodlo", &apps), Some("Źródło"));
        assert_eq!(best("edge mic", &apps), Some("Microsoft Edge"));
        assert_eq!(best("dscrd", &apps), Some("Discord"));
        assert_eq!(best("qqq", &apps), None);
        assert_eq!(best("", &apps), None);
        assert!(score("steam", "Steam") > score("steam", "Steam Support Center"));
    }
    #[test]
    fn reads_the_settings_of_windows() {
        // Two ways of writing it down, and one entry of the control panel.
        let xml = r#"<PCSettings>
  <SearchableContent><SettingIdentity><SettingPaths><Path><PageID>SettingsPageAbout</PageID></Path></SettingPaths></SettingIdentity>
    <SettingInformation><Description>@{a}</Description><HighKeywords>@{b}</HighKeywords></SettingInformation></SearchableContent>
  <SearchableContent><SettingIdentity><SettingPaths><Path><Node Type="Page">SettingsPageAbout</Node><Node Type="Setting">Rename</Node></Path>
    <Path><Node Type="Page">Other</Node></Path></SettingPaths></SettingIdentity><SettingInformation><Description>@{c}</Description></SettingInformation></SearchableContent>
  <SearchableContent><PageID>{1}</PageID><DeepLink>x.exe</DeepLink><Description>@{d}</Description></SearchableContent>
</PCSettings>"#;
        let s = |name: &str, words: &str, whole| Setting { name: name.into(), words: words.into(), page: "SettingsPageAbout".into(), whole };
        assert_eq!(settings(xml), [s("@{a}", "@{b}", true), s("@{c}", "", false)]);
        assert!(settings("<PageID>").is_empty());
    }
    #[test]
    fn settings_are_found_by_name_and_by_what_people_call_them() {
        let s = Setting { name: "À propos de votre PC".into(), words: words("infos système; PC info;Nom de l’ordinateur; à propos du PC"), whole: true, ..Default::default() };
        for q in ["à propos de votre pc", "a propos", "infos systeme", "pc inf", "nom de l'ordi", "nom ordinateur", "infos du systeme pc"] {
            assert!(setting_score(q, &s).is_some(), "{q}");
        }
        for q in ["ropos", "aopvp", "info", "ordinateur bleu", "pc", ";", ";;;;", ""] {
            assert_eq!(setting_score(q, &s).is_some(), q == "pc" || q == "info", "{q}");
        }
        assert!(setting_score("à propos de votre pc", &s) > setting_score("pc info", &s));
    }
    #[test]
    fn accents_need_not_be_typed() {
        for (typed, name) in
            [("priklad", "Příklad"), ("tazky", "Ťažký"), ("dabel", "Ďábel"), ("lubica", "Ľubica"), ("erzsebet furdo", "Erzsébet Fürdő"), ("stiri tari", "Știri Țări"), ("dorde", "Đorđe")]
        {
            assert!(score(typed, name).is_some(), "{typed}");
            assert_eq!(score(typed, name), score(name, name), "{typed}");
        }
    }
    #[test]
    fn a_slip_of_the_fingers_still_finds_it() {
        let apps = ["Google Chrome", "Discord", "Spotify", "Notepad", "Visual Studio Code"];
        // Two the wrong way round, a wrong one, one too many, one left out.
        for typed in ["chorme", "chrime", "chroome", "chome"] {
            assert_eq!(best(typed, &apps), Some("Google Chrome"), "{typed}");
        }
        assert_eq!(best("sptify", &apps), Some("Spotify"));
        assert_eq!(best("studoi", &apps), Some("Visual Studio Code"));
        // Typed right always wins, two slips are one too many, and short words are taken at their word.
        assert!(score("note", "Notepad") > score("nite", "Notepad"));
        assert_eq!((best("chorem", &apps), best("dsi", &apps), best("xhrome", &apps)), (None, None, None));
    }
    #[test]
    fn explicit_urls_need_a_host_instead_of_a_minimum_length() {
        for q in ["http://pi", "HTTPS://nas", "http://x/a", "https://[::1]:8443/"] {
            assert_eq!(as_url(q).as_deref(), Some(q));
        }
        for q in ["http:///folder", "https://?query", "http://#anchor", "http://:8080", "https://user@/path"] {
            assert_eq!(as_url(q), None, "{q}");
        }
    }
    #[test]
    fn wikipedia_speaks_the_language_of_the_interface() {
        assert_eq!(wikipedia("es", ""), "https://es.wikipedia.org/w/index.php?search=");
        assert_eq!(wikipedia("zh-tw", ""), wikipedia("zh-cn", ""));
        assert!(shortcut("wiki rust").unwrap().1.ends_with(".wikipedia.org/w/index.php?search=rust"));
    }
    #[test]
    fn urls_and_shortcuts() {
        assert_eq!(as_url("github.com/x").as_deref(), Some("https://github.com/x"));
        assert_eq!(as_url("notes.txt"), None);
        for q in ["localhost", "LocalHost:3000/app", "127.0.0.1:8080", "192.168.1.1", "10.0.0.2/admin"] {
            assert_eq!(as_url(q), Some(format!("http://{q}")), "{q}");
        }
        assert_eq!(as_url("1.1.1.1").as_deref(), Some("https://1.1.1.1"));
        for q in ["1.2.3", "300.1.1.1", "192.168.1.1:x", "localhost.txt"] {
            assert_eq!(as_url(q), None, "{q}");
        }
        assert_eq!(as_url("hello world.com"), None);
        for q in ["GITHUB.COM", "example.com:8443/x", "example.com?q=a.b", "example.com#top"] {
            assert_eq!(as_url(q), Some(format!("https://{q}")));
        }
        assert_eq!(as_url("HTTPS://Example.com").as_deref(), Some("HTTPS://Example.com"));
        for q in ["ola@example.com", "example.com:x", "example.com:", "example.com:99999", "notes.txt?a.com", ".com:80", "https://"] {
            assert_eq!(as_url(q), None, "{q}");
        }
        assert_eq!(["en", "pl", "zh-tw"].map(|l| wikipedia(l, "a b")), ["en", "pl", "zh"].map(|l| format!("https://{l}.wikipedia.org/w/index.php?search=a%20b")));
        for q in ["sat.gob.mx", "mercadolibre.com.mx/ofertas", "rae.es", "allegro.cz", "www.gov.br"] {
            assert_eq!(as_url(q), Some(format!("https://{q}")));
        }
        for q in ["main.py", "run.sh", "README.md", "a.mxl"] {
            assert_eq!(as_url(q), None, "{q}");
        }
        assert_eq!(shortcut("yt lo fi").unwrap().1, "https://www.youtube.com/results?search_query=lo%20fi");
        assert_eq!(encode("zażółć"), "za%C5%BC%C3%B3%C5%82%C4%87");
    }
    #[test]
    fn target_names() {
        assert_eq!(target_name(r"C:\Windows\System32\cmd.exe"), Some("cmd"));
        assert_eq!(target_name(r"C:\Windows\System32\services.msc"), Some("services"));
        assert_eq!(target_name(r"C:\Users\me\AppData\Local\Discord\Update.exe"), None);
        assert_eq!(target_name(r"C:\Windows\System32\rundll32.exe"), None);
        assert_eq!(target_name(r"C:\Docs\notes.txt"), None);
        assert_eq!(target_name(""), None);
    }
}
