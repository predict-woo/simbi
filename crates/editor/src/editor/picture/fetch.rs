//! Downloading a picture.

use crate::editor::picture::remote::looks_svg;
use crate::pictures::svg::svg_size;
use std::path::Path;
use std::time::Instant;

// The image crate can encode AVIF without having an AVIF decoder. Prefer formats
// both fetch paths can display when a CDN negotiates the response.
pub(super) const IMAGE_ACCEPT: &str = "image/webp,image/png,image/jpeg,image/gif,image/svg+xml,*/*;q=0.1";

const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// The longest one picture takes, every Referer and retry together: each try had a minute of its own, and
/// curl waits as long as a busy host's Retry-After says, so a few pictures spun on and the rest waited behind them.
/// Past it a picture is Couldn't load, with its Retry.
pub(super) const FETCH_FOR: std::time::Duration = std::time::Duration::from_secs(90);

/// `url` into `dest`, with each of `refs` in turn until one works or `within` is over.
pub(super) fn fetch(url: &str, dest: &Path, refs: &[Option<String>], within: std::time::Duration) -> bool {
    let until = Instant::now() + within;
    if refs.iter().any(|r| Instant::now() < until && download(url, dest, r.as_deref(), until)) {
        return true;
    }
    // (curl can fail where the browser didn't, as with a system proxy it doesn't read, so in-process
    // once more)
    refs.iter().any(|r| Instant::now() < until && download_before(url, dest, r.as_deref(), until))
}

/// Fetch without curl.
fn download_before(url: &str, dest: &Path, referer: Option<&str>, until: Instant) -> bool {
    if !url.starts_with("https://") {
        return false;
    }
    let Some(dir) = dest.parent() else { return false };
    let Some(assets) = dir.parent() else { return false };
    if !assets.symlink_metadata().is_ok_and(|m| m.is_dir())
        || std::fs::create_dir_all(dir).is_err()
        || !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
        return false;
    }
    let mut headers =
        vec![("User-Agent".to_string(), BROWSER_UA.to_string()), ("Accept".to_string(), IMAGE_ACCEPT.to_string())];
    if let Some(r) = referer {
        headers.push(("Referer".into(), r.into()))
    }
    let Ok(res) = fdl_core::remote::UreqHttp::new(None).get_before(url, headers, until) else { return false };
    if !(200..300).contains(&res.status) || !downloaded_picture(&res.body) {
        return false;
    }
    let tmp = dest.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
    let ok = std::fs::write(&tmp, &res.body).is_ok() && std::fs::rename(&tmp, dest).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
    ok
}

#[cfg(test)]
pub(super) fn download_in_process(url: &str, dest: &Path, referer: Option<&str>) -> bool {
    download_before(url, dest, referer, Instant::now() + FETCH_FOR)
}

/// Bytes that read as a picture we show: a size from the header, or an SVG with one.
pub(super) fn downloaded_picture(b: &[u8]) -> bool {
    image::ImageReader::new(std::io::Cursor::new(b))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .is_some()
        || looks_svg(b) && svg_size(b).is_some()
}

/// Waits for `child`, ended once `until` is past; whether it did its work.
fn finished(mut child: std::process::Child, until: Instant) -> bool {
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

pub(super) fn download(url: &str, dest: &Path, referer: Option<&str>, until: Instant) -> bool {
    let Some(dir) = dest.parent() else { return false };
    let Some(assets) = dir.parent() else { return false };
    if !assets.symlink_metadata().is_ok_and(|m| m.is_dir())
        || std::fs::create_dir_all(dir).is_err()
        || !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
        return false;
    }
    let tmp = dest.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
    let Ok(file) = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) else { return false };
    let mut curl = std::process::Command::new("curl");
    curl.args([
        "-q",
        "-gfsSL",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--connect-timeout",
        "15",
        "--max-time",
        "60",
        "--speed-time",
        "20",
        "--speed-limit",
        "1",
        "--retry",
        "2",
        "--retry-delay",
        "1",
        "-A",
        BROWSER_UA,
    ])
    .arg("-H")
    .arg(format!("Accept: {IMAGE_ACCEPT}"))
    .args(referer.map(|r| ["-e", r]).into_iter().flatten())
    .arg("--")
    .arg(url)
    .stdin(std::process::Stdio::null())
    .stdout(file)
    .stderr(std::process::Stdio::null());
    let fetched = curl.spawn().is_ok_and(|c| finished(c, until));
    drop(curl);
    let ok = fetched
        && (image::ImageReader::open(&tmp)
            .ok()
            .and_then(|r| r.with_guessed_format().ok())
            .and_then(|r| r.into_dimensions().ok())
            .is_some()
            || std::fs::read(&tmp).is_ok_and(|b| looks_svg(&b) && svg_size(&b).is_some()))
        && std::fs::rename(&tmp, dest).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::{FETCH_FOR, IMAGE_ACCEPT, download, download_in_process, downloaded_picture, fetch};

    use crate::editor::picture::remote::pasted_remote;

    use crate::model::{Block, BlockKind, RichText};

    fn img(src: &str) -> Block {
        Block::new(
            BlockKind::Image {
                src_kind: "src".into(),
                src: src.into(),
                width: None,
                height: None,
                caption: None,
                crop: None,
                share: None,
            },
            RichText::default(),
        )
    }

    fn photo(dir: &std::path::Path, w: u32, h: u32) -> std::path::PathBuf {
        let p = dir.join(format!("{w}x{h}.jpg"));
        let im = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8])
        });
        image::DynamicImage::ImageRgb8(im).save_with_format(&p, image::ImageFormat::Jpeg).unwrap();
        p
    }

    /// a host that never answers, or says to come back in ten minutes, fails in time; nothing is left behind.
    #[test]
    fn a_picture_that_never_comes_fails_in_time() {
        use std::io::{Read, Write};
        for reply in ["", "HTTP/1.1 503 Busy\r\nRetry-After: 600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"] {
            let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/a.png", host.local_addr().unwrap());
            std::thread::spawn(move || {
                let mut held = vec![];
                for c in host.incoming().flatten() {
                    let mut c = c;
                    let _ = c.read(&mut [0; 1024]);
                    let _ = c.write_all(reply.as_bytes());
                    if reply.is_empty() {
                        held.push(c)
                    }
                }
            });
            let dir = fdl_core::vfs::TestDir::new("quiet-fetch");
            let cache = dir.join("cache");
            let start = std::time::Instant::now();
            assert!(!fetch(
                &url,
                &cache.join("a.png"),
                &[Some("http://a.b/".into()), None],
                std::time::Duration::from_secs(2)
            ));
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}", start.elapsed());
            assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0, "no part left");
        }
    }

    /// the in-process fallback keeps only a picture, and takes no plain http.
    #[test]
    fn in_process_fetch_keeps_only_pictures() {
        let mut png = vec![];
        image::DynamicImage::new_rgba8(3, 2)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(downloaded_picture(&png));
        assert!(downloaded_picture(b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>"));
        assert!(!downloaded_picture(b"<html><body>404 Not Found</body></html>"));
        let dir = fdl_core::vfs::TestDir::new("quiet-fetch-ip");
        assert!(!download_in_process("http://127.0.0.1:9/a.png", &dir.join("c/a"), None));
    }

    /// pasted web images to fetch, nested ones too, each once; local and inline ones stay out.
    #[test]
    fn finds_pasted_remote_images() {
        let mut quote = Block::text("q");
        quote.children = vec![img("https://f.cn/a?code=1"), img("/tmp/x.png")];
        let blocks =
            vec![img("http://e.com/b.png"), quote, img("data:image/png;base64,AAAA"), img("https://f.cn/a?code=1")];
        assert_eq!(pasted_remote(&blocks), ["http://e.com/b.png", "https://f.cn/a?code=1"]);
    }

    /// Hosts that refuse non-browser agents (zhimg.com answers `curl/8.x`
    /// with 403) must see a browser's User-Agent on the fetch; a served
    /// picture comes back and lands in the cache.
    #[test]
    fn downloads_go_out_with_a_browser_user_agent() {
        use std::io::{Read, Write};
        let dir = fdl_core::vfs::TestDir::new("qmd-img-dl");
        std::fs::create_dir_all(&dir).unwrap();
        let body = std::fs::read(photo(&dir, 8, 8)).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut req = [0u8; 2048];
            let n = s.read(&mut req).unwrap_or(0);
            let req = String::from_utf8_lossy(&req[..n]).to_ascii_lowercase();
            let ua = req.lines().find(|l| l.starts_with("user-agent:")).unwrap_or_default().trim().to_string();
            let accept = req.lines().find_map(|l| l.strip_prefix("accept: ")).unwrap_or_default();
            let _ = tx.send((ua, accept.to_owned()));
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        });
        let dest = dir.join("out");
        assert!(download(&format!("http://127.0.0.1:{port}/x"), &dest, None, std::time::Instant::now() + FETCH_FOR));
        let (ua, accept) = rx.recv().unwrap();
        assert_eq!(accept, IMAGE_ACCEPT);
        assert!(!accept.contains("avif"));
        assert!(ua.starts_with("user-agent: mozilla/5.0"), "got: {ua:?}");
        assert!(dest.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
