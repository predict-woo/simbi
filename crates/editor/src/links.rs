//! Links in a note's text: which text is one (the URL rules, after Feishu's), how one typed is kept,
//! and opening one that leaves the page.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use fdl_core::paste::{REFUSED_SCHEMES as REFUSED, windows_drive};
use gpui::App;
use regex::Regex;

/// The scheme the engine gives a `[[target]]` link.
pub(crate) const NOTE_SCHEME: &str = "quiet-wiki:";

/// Where `[[inside]]` leads and what it says, which differ in `[[target|shown]]`.
pub(crate) fn target_and_shown(inside: &str) -> (&str, &str) {
    inside.split_once('|').unwrap_or((inside, inside))
}

/// The target of a `[[target]]` link, such as the `12:34` of a moment in a recording.
pub(crate) fn note_target(link: &str) -> Option<&str> {
    link.strip_prefix(NOTE_SCHEME).map(|inside| target_and_shown(inside).0)
}

// ---- which text is a link
//
// Ported from the docx bundle; `{1,256}`-style repeats are `+` here (same
// language for any sane input, without blowing up the automaton) and the
// email rule's `(?!data:)` is checked by hand.

const PROTO: &str = "(?:https?|s?ftp|ftps|nfs|vscode|svn|git)";
const PCT: &str = "%[0-9a-f]{2}";
const PORT: &str = "(?::[0-9]{2,5})?";
const TLD: &str = "[a-z\\-]{2,15}";
const IPV4: &str =
    r"(?:(?:[0-9]|[1-9][0-9]|1[0-9]{2}|2[0-4][0-9]|25[0-5])\.){3}(?:2[0-4][0-9]|25[0-5]|1[0-9]{2}|[1-9][0-9]|[0-9])";
const LABELS: &str = r"(?:[\-A-Z0-9_+~#@]+\.)+";
const HOST: &str = r"[\-A-Z0-9_+#@]+";
const EMAIL: &str = r"[0-9A-Za-z_.!#$%&'*+,\-./=?^`{|}~]+@[A-Za-z0-9_.\-]+\.";
const EMAIL_TLDS: &str = "com|org|net|int|edu|gov|mil|ac|ad|ae|af|ag|ai|al|am|an|ao|aq|ar|as|at|au|aw|ax|az|ba|bb|bd|be|bf|bg|bh|bi|bj|bm|bn|bo|br|bs|bt|bv|bw|by|bz|ca|cc|cf|cg|ch|ci|ck|cl|cm|cn|co|cr|cu|cv|cw|cx|cy|cz|de|dj|dk|dm|do|dz|ec|ee|eg|eh|er|es|et|eu|fi|fj|fk|fm|fo|fr|ga|gb|gd|ge|gf|gh|gi|gl|gm|gn|gp|gr|gs|gt|gu|gw|gy|hk|hm|hn|hr|ht|hu|id|ie|il|im|in|io|iq|ir|is|it|jm|jo|jp|ke|kg|kh|ki|km|kn|kp|kr|kw|ky|kz|la|lb|lc|li|lk|lr|ls|lt|lu|lv|ly|ma|mc|md|me|mf|mg|mh|mk|ml|mm|mn|mo|mp|mq|mr|ms|mt|mu|mv|mw|mx|my|mz|na|nc|ne|nf|ng|ni|nl|no|np|nr|nu|nz|om|pa|pe|pf|pg|ph|pk|pl|pm|pn|pr|ps|pt|pw|py|qa|re|ro|rs|ru|rw|sa|sb|sc|sd|se|sg|sh|si|sj|sk|sl|sm|sn|so|sr|ss|st|su|sv|sx|sy|sz|tc|td|tf|tg|th|tj|tk|tl|tm|tn|to|tp|tr|tt|tv|tw|tz|ua|ug|uk|um|us|uy|uz|va|vc|ve|vg|vi|vn|vu|wf|ws|ye|yt|za|zm|zw|site|top|wtf|xxx|xyz|cloud|engineering|help|one";

/// Path / query / fragment (`c`).
fn tail() -> String {
    format!(r"(?:[/#?](?:[\-A-Z0-9@:_+.~#?&'/=;$,!*\[\](){{}}^|<>]|{PCT})*(?:[\-A-Z0-9&@#/=~()_|]|{PCT})?)?")
}

/// The URL alternatives of the input rule (`p|u|v|_`) and the
/// contains-a-URL rule (`g|u|v|_`).
fn url_rules(lenient_host: bool) -> String {
    let c = tail();
    let l = format!(r"(?-u:\b){c}");
    let u = format!(r"(?:(?:{PROTO}://)?localhost{PORT}|{PROTO}://{IPV4}{PORT}){l}");
    let host = if lenient_host {
        // p: any dotted name, protocol optional.
        format!(r"(?:{PROTO}://)?{LABELS}{TLD}{PORT}{l}")
    } else {
        // g: a protocol, or one of the common TLDs.
        format!(r"(?:{PROTO}://{LABELS}{TLD}|{LABELS}(?:com|cn|tk|de|net|org|uk|info|nl|ru|hk)){PORT}{l}")
    };
    let v = format!(r"{PROTO}://{HOST}{PORT}{c}");
    let w = format!(r"{PROTO}://{HOST}{PORT}{l}");
    format!("{host}|{u}|{v}|{w}")
}

/// `b`: an email address (or `mailto:`), anchored at the start.
static EMAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)^(?:mailto:{EMAIL}{TLD}|{EMAIL}(?:{EMAIL_TLDS}))(?-u:\b)")).unwrap());
static EMAIL_FULL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)^(?:mailto:{EMAIL}{TLD}|{EMAIL}(?:{EMAIL_TLDS}))(?-u:\b)$")).unwrap());
static INPUT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i)^(?:{})$", url_rules(true))).unwrap());
static CONTAINS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){}", url_rules(false))).unwrap());
static SCHEME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i)^(?:{PROTO}|mailto):")).unwrap());

pub(crate) fn is_data(s: &str) -> bool {
    s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:"))
}

pub(crate) fn is_email(s: &str) -> bool {
    !is_data(s) && EMAIL_RE.is_match(s)
}

/// `lU(e, true, true)`: the whole input is a link (enables Confirm).
pub(crate) fn is_link_input(s: &str) -> bool {
    (!is_data(s) && EMAIL_FULL.is_match(s)) || INPUT_RE.is_match(s)
}

/// `#heading`: a link to a heading of this page.
pub(crate) fn is_anchor_input(s: &str) -> bool {
    s.len() > 1 && s.starts_with('#')
}

/// `gU`: the text contains something URL-like.
pub(crate) fn contains_url(s: &str) -> bool {
    is_email(s) || CONTAINS_RE.is_match(s)
}

/// `zE(e, false)`: add the scheme a bare address lacks.
pub(crate) fn normalize(s: &str) -> String {
    if SCHEME_RE.is_match(s) {
        s.to_string()
    } else if is_email(s) {
        format!("mailto:{s}")
    } else {
        let host = s.split(['/', ':']).next().unwrap_or(s);
        // A server on this desk has no certificate.
        let is_near = host == "localhost" || host.parse::<std::net::Ipv4Addr>().is_ok();
        format!("{}://{s}", if is_near { "http" } else { "https" })
    }
}

/// A web page or a mail address opens in its own app; another scheme a link is recognized by
/// (`PROTO`: ftp, git …) stays a link but is not opened, nor is one that holds a control character.
fn openable(url: &str) -> bool {
    url.split_once(':')
        .is_some_and(|(scheme, _)| ["http", "https", "mailto"].iter().any(|s| s.eq_ignore_ascii_case(scheme)))
        && !url.chars().any(char::is_control)
}

/// Opens a web address. False when it is not one that opens.
pub(crate) fn open(cx: &mut App, url: &str) -> bool {
    let url = normalize(url);
    if !openable(&url) {
        return false;
    }
    cx.open_url(&url);
    true
}

// ---- a file, a folder or another app
//
// A link can come from anyone (a note someone sent, a synced folder), so the editor opens none of
// these itself: it hands them to the app around it, and refuses the schemes that run scripts or
// reach the system's own handlers (`javascript:`, `ms-msdt:`, `shell:` …) outright.

/// A path to a file or folder on this computer as a link can write it, or `None`.
pub(crate) fn local_path(url: &str) -> Option<PathBuf> {
    let url = url.trim();
    if url.chars().any(char::is_control) {
        return None;
    }
    if let Some(rest) = url.get(..7).filter(|p| p.eq_ignore_ascii_case("file://")).map(|_| &url[7..]) {
        // `file:///Users/…`, `file://localhost/…`; `file://server/share` a share
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let path = fdl_core::paths::percent_decode(rest);
        if path.is_empty() {
            return None;
        }
        if !path.starts_with('/') {
            return Some(PathBuf::from(format!("//{path}")));
        }
        if windows_drive(&path[1..]) {
            return Some(PathBuf::from(&path[1..]));
        }
        return Some(PathBuf::from(path));
    }
    if url == "~" || url.starts_with("~/") {
        let home = dirs::home_dir()?;
        return Some(if url == "~" { home } else { home.join(&url[2..]) });
    }
    if (url.starts_with('/') && !url.starts_with("//")) || windows_drive(url) || url.starts_with("\\\\") {
        return Some(PathBuf::from(url));
    }
    None
}

/// The file or folder that a link written in a file of `folder` leads to.
pub(crate) fn linked_file(link: &str, folder: &Path) -> PathBuf {
    local_path(link).unwrap_or_else(|| {
        let path = link.split(['?', '#']).next().unwrap_or("");
        fdl_core::paths::lexical(&folder.join(fdl_core::paths::percent_decode(path)))
    })
}

/// How a file of `folder` links to `file`. It still does after both have moved together.
pub(crate) fn relative_link(folder: &Path, file: &Path) -> String {
    encode(&fdl_core::paths::relative(&folder.to_string_lossy(), &file.to_string_lossy()))
}

/// Another app's link (`fdl_core::paste::app_link`): its scheme, lowercased.
pub(crate) fn app_scheme(url: &str) -> Option<String> {
    fdl_core::paste::app_link(url)
}

/// A link typed into the link panel that this module opens: kept as typed (`file://` for a path).
pub(crate) fn link_input(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some(p) = local_path(s) {
        return (!s.contains('\n')).then(|| {
            if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://")) { s.to_string() } else { file_url(&p) }
        });
    }
    let scheme = app_scheme(s)?;
    (!REFUSED.contains(&scheme.as_str())).then(|| s.to_string())
}

/// `file:///…` for a path, encoded as a Markdown link needs it (a space, brackets, `%`, `#`, `?`).
pub(crate) fn file_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    // `C:/…` → `file:///C:/…`; a share's `//server/…` → `file://server/…`
    let s = if windows_drive(&s) {
        format!("/{s}")
    } else if let Some(share) = s.strip_prefix("//") {
        share.to_string()
    } else {
        s
    };
    format!("file://{}", encode(&s))
}

fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            c => out.push(c),
        }
    }
    out
}

/// What the hover card shows for a link: a path as the system writes it, the rest as it is.
pub(crate) fn shown(url: &str) -> String {
    match local_path(url) {
        Some(p) => {
            let s = p.to_string_lossy().into_owned();
            match dirs::home_dir().and_then(|h| p.strip_prefix(&h).ok().map(Path::to_path_buf)) {
                Some(rest) => format!("~/{}", rest.to_string_lossy()),
                _ => s,
            }
        }
        None => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        app_scheme, file_url, is_link_input, link_input, linked_file, local_path, normalize, openable, relative_link,
        shown,
    };
    use std::path::{Path, PathBuf};

    #[test]
    fn a_link_to_another_note_leads_back_to_its_file() {
        let (from, to) = (Path::new("/Notes/Work/Plan"), Path::new("/Notes/회의 #2 (100%)/note.md"));
        let link = relative_link(from, to);
        assert_eq!(link, "../../회의%20%232%20%28100%25%29/note.md");
        assert_eq!(linked_file(&link, from), to);
        assert_eq!(linked_file(&format!("{link}#Goals"), from), to);
        assert_eq!(linked_file("file:///tmp/a%20b.txt", from), Path::new("/tmp/a b.txt"));
    }

    #[test]
    fn scripts_and_system_handlers_never_open() {
        for u in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,x",
            "vbscript:x",
            "ms-msdt:/id x",
            "search-ms:query=x",
            "shell:startup",
            "ms-officecmd:x",
            "file:///a\u{0}b",
            "whatsapp://a\u{7}",
        ] {
            assert_eq!(link_input(u), None, "{u}");
        }
    }

    #[test]
    fn opens_only_web_and_mail_schemes() {
        for ok in ["https://example.com/a?b", "HTTP://X.CN", "mailto:a@b.cn"] {
            assert!(openable(ok), "{ok}");
        }
        // Recognized as links, not opened.
        for scheme in ["ftp", "sftp", "ftps", "nfs", "svn", "git", "vscode"] {
            let u = format!("{scheme}://host/x");
            assert!(is_link_input(&u) && !openable(&u), "{u}");
        }
        for bad in [
            "javascript:alert(1)",
            "JavaScript:x",
            "file:///etc/passwd",
            "FILE:/Applications/Calculator.app",
            "data:text/html,x",
            "x-apple.systempreferences:",
            "smb://host/share",
            " https://x",
            "https://x\n-a",
            "https://x\u{7f}",
            "https://x\u{0}",
            "/etc/passwd",
            "\\\\host\\share",
        ] {
            assert!(!openable(bad), "{bad:?}");
        }
        // A bare address gets a web page's scheme, whatever it looks like.
        assert!(normalize("javascript:alert(1)").starts_with("https://"));
        assert!(normalize("file:///etc/passwd").starts_with("https://"));
    }

    #[test]
    fn a_bare_address_is_looked_up_securely_unless_it_is_near() {
        assert_eq!(normalize("getsimbi.app"), "https://getsimbi.app");
        assert_eq!(normalize("localhost:8080/a"), "http://localhost:8080/a");
        assert_eq!(normalize("192.168.1.4"), "http://192.168.1.4");
    }

    #[test]
    fn a_path_is_read_from_every_way_to_write_it() {
        for (link, path) in [
            ("file:///Users/a/%E6%8A%A5%E5%91%8A%20v2.pdf", "/Users/a/报告 v2.pdf"),
            ("file://localhost/etc/hosts", "/etc/hosts"),
            ("file://server/share/a.pdf", "//server/share/a.pdf"),
            ("/Users/a/项目", "/Users/a/项目"),
        ] {
            assert_eq!(local_path(link), Some(PathBuf::from(path)), "{link}");
        }
        for web in ["https://quiet.md", "mailto:a@b.co", "whatsapp://send?phone=123"] {
            assert_eq!(local_path(web), None, "{web}");
        }
    }

    #[test]
    fn web_addresses_are_not_app_links() {
        for u in ["localhost:8080", "example.com:443/x", "a.b:c", "x:", "C:\\a", "c:/a", "TODO: fix", "a:b c"] {
            assert_eq!(app_scheme(u), None, "{u}");
        }
        assert_eq!(app_scheme("TODO:fix").as_deref(), Some("todo"));
    }

    #[test]
    fn typed_paths_become_file_links() {
        assert_eq!(link_input("/Users/a/报告 (终稿).pdf").as_deref(), Some("file:///Users/a/报告%20%28终稿%29.pdf"));
        assert_eq!(link_input("C:\\Users\\a\\x y.pdf").as_deref(), Some("file:///C:/Users/a/x%20y.pdf"));
        assert_eq!(link_input("file:///kept%20as%20typed").as_deref(), Some("file:///kept%20as%20typed"));
        assert_eq!(link_input("whatsapp://send?phone=1").as_deref(), Some("whatsapp://send?phone=1"));
        assert_eq!(link_input("quiet.md"), None);
        // the file link reads back as the path it was made from
        for p in ["/Users/a/报告 (终稿) #2?.pdf", "/tmp/100%.txt"] {
            assert_eq!(local_path(&file_url(Path::new(p))), Some(PathBuf::from(p)), "{p}");
        }
    }

    #[test]
    fn paths_show_from_home() {
        let Some(home) = dirs::home_dir() else { return };
        assert_eq!(shown(&file_url(&home.join("文稿/a b.pdf"))), "~/文稿/a b.pdf");
        assert_eq!(shown("whatsapp://send"), "whatsapp://send");
    }
}
