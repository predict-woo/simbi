//! KaTeX's HTML, read into a tree.

pub(super) struct El {
    pub(super) name: String,
    pub(super) class: Vec<String>,
    style: Vec<(String, String)>,
    pub(super) attrs: Vec<(String, String)>,
    pub(super) kids: Vec<N>,
}

pub(super) enum N {
    El(El),
    Text(String),
}

impl El {
    pub(super) fn has(&self, c: &str) -> bool {
        self.class.iter().any(|x| x == c)
    }

    pub(super) fn any(&self, cs: &[&str]) -> bool {
        cs.iter().any(|c| self.has(c))
    }

    pub(super) fn style(&self, k: &str) -> Option<&str> {
        self.style.iter().rev().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }

    pub(super) fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }

    pub(super) fn els(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|k| if let N::El(e) = k { Some(e) } else { None })
    }

    pub(super) fn find(&self, c: &str) -> Option<&El> {
        if self.has(c) {
            return Some(self);
        }
        self.els().find_map(|e| e.find(c))
    }
}

pub(super) fn parse(html: &str) -> Option<El> {
    use quick_xml::events::{BytesStart, Event};
    let mut reader = quick_xml::Reader::from_str(html);
    reader.config_mut().trim_text(false);
    let new_el = |e: &BytesStart| -> El {
        let mut el = El {
            name: String::from_utf8_lossy(e.name().as_ref()).into_owned(),
            class: vec![],
            style: vec![],
            attrs: vec![],
            kids: vec![],
        };
        for a in e.attributes().flatten() {
            let k = String::from_utf8_lossy(a.key.as_ref()).into_owned();
            let v = a.unescape_value().map(|v| v.into_owned()).unwrap_or_default();
            match k.as_str() {
                // katex-rs prefixes generic class names (`katex-base`, ...).
                "class" => {
                    el.class = v
                        .split_whitespace()
                        .map(|c| match c.strip_prefix("katex-") {
                            Some(r) if !matches!(r, "html" | "display" | "mathml" | "version") => r.to_string(),
                            _ => c.to_string(),
                        })
                        .collect()
                }
                "style" => {
                    el.style = v
                        .split(';')
                        .filter_map(|d| d.split_once(':'))
                        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
                        .collect()
                }
                _ => el.attrs.push((k, v)),
            }
        }
        el
    };
    let mut stack = vec![El { name: "#root".into(), class: vec![], style: vec![], attrs: vec![], kids: vec![] }];
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => stack.push(new_el(&e)),
            Event::Empty(e) => {
                let el = new_el(&e);
                stack.last_mut()?.kids.push(N::El(el));
            }
            Event::End(_) => {
                let el = stack.pop()?;
                stack.last_mut()?.kids.push(N::El(el));
            }
            Event::Text(t) => {
                let s = t.unescape().ok()?.into_owned();
                stack.last_mut()?.kids.push(N::Text(s));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return None;
    }
    stack.pop()
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::rich_text::math::place::snap;
    use crate::rich_text::math::{FONT_PX, on_pixels};

    fn render_html(src: &str, display: bool) -> Option<String> {
        crate::rich_text::math::render_html(src, display).ok().flatten()
    }

    /// A fraction's bar (0.04em, half a pixel once snapped) is drawn whole device pixels thick
    /// wherever the equation sits: the numerator's height (`N`, `N^2`, `\sqrt{N}`, a fraction in it)
    /// moves it by any part of a pixel, and none of those may lose it.
    #[test]
    fn a_fraction_bar_is_always_on_a_pixel() {
        for src in [
            "\\frac{n}{2}",
            "\\frac{N}{2}",
            "\\frac{N^2}{2}",
            "\\frac{\\sqrt{N}}{2}",
            "\\frac{\\frac{N}{2}}{3}",
            "\\frac{A_1}{B}",
        ] {
            let root = parse(&render_html(src, false).unwrap()).unwrap();
            let bar = root.find("frac-line").unwrap_or_else(|| panic!("{src}: no bar"));
            assert_eq!(bar.style("border-bottom-width"), Some("0.04em"), "{src}");
        }
        let h = snap(0.04 * FONT_PX);
        assert_eq!(h, 0.5);
        for scale in [1., 1.5, 2., 3.] {
            for i in 0..400 {
                let y = 30. + i as f32 / 97.;
                let (a, b) = on_pixels(y, h, scale);
                let (da, db) = (a * scale, b * scale);
                assert!(
                    (da - da.round()).abs() < 1e-3 && (db - db.round()).abs() < 1e-3,
                    "{y} at {scale}x: {da}..{db}"
                );
                assert!(db - da >= 0.999, "{y} at {scale}x: {da}..{db}");
                // never more than half a device pixel from where it was laid out
                assert!((da - y * scale).abs() <= 0.5 + 1e-3, "{y} at {scale}x");
            }
        }
        // a wider rect keeps its length to within a device pixel
        let (a, b) = on_pixels(10.3, 7.4, 2.);
        assert!(((b - a) - 7.4).abs() <= 0.5);
    }
}
