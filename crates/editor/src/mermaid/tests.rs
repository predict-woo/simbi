// Not `super::*`: that brings in gpui's own `test` attribute.
use super::{Frame, cold, key, pixel_scale, sized};

#[test]
fn pixels_go_once_no_window_has_drawn_them_for_a_while() {
    // shown in a window's last frame: kept, however long that window has been still
    assert!(!cold(1_000, &[900, 50_000], 200_000));
    assert!(!cold(1_000, &[1_000], 200_000), "drawn in the frame that began the same millisecond");
    // no window drew it since: kept for 30 s, then let go
    assert!(!cold(1_000, &[5_000], 30_999));
    assert!(cold(1_000, &[5_000], 31_000));
    // its window closed: no frames left to show it
    assert!(cold(1_000, &[], 31_000));
}

fn renderer() -> gpui::SvgRenderer {
    gpui::SvgRenderer::new(std::sync::Arc::new(crate::assets::Assets))
}
fn frame() -> Frame {
    Frame { width: 680., today: 1_780_000_000_000. }
}

#[test]
fn keys_follow_source_look_and_frame() {
    let (light, dark) = (crate::theme::with_dark(false, super::style), crate::theme::with_dark(true, super::style));
    let src = "flowchart LR\n  A --> B";
    let f = frame();
    assert_eq!(key(src, &light, f), key(src, &light, f));
    assert_ne!(key(src, &light, f), key(src, &dark, f), "light and dark draw differently");
    assert_ne!(key(src, &light, f), key("flowchart LR\n  A --> C", &light, f));
    assert_ne!(key(src, &light, f), key(src, &light, Frame { width: 400., ..f }), "a narrower column may lay out anew");
    assert_ne!(
        key(src, &light, f),
        key(src, &light, Frame { today: f.today + 86_400_000., ..f }),
        "gantt's today moves"
    );
    // Widths within one step share a drawing; days share theirs.
    assert_eq!(Frame::new(681.).width, Frame::new(719.).width);
    assert_eq!(Frame::new(681.).width, 680.);
    assert_eq!(Frame::new(3.).width, 40.);
    assert_eq!(Frame::new(500.).today % 86_400_000., 0.);
}

#[test]
fn roots_are_sized_in_pixels() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" class="pele" viewBox="0 0 180.5 87" width="180.5" height="87" style="max-width:100%"><g/></svg>"#;
    let d = sized(svg, (180.5, 87.), 2., "\"Helvetica Neue\", sans-serif").unwrap();
    assert_eq!(
        d,
        r#"<svg xmlns="http://www.w3.org/2000/svg" class="pele" viewBox="0 0 180.5 87" style="max-width:100%" width="361" height="174" font-family="&quot;Helvetica Neue&quot;, sans-serif"><g/></svg>"#
    );
    assert_eq!(sized("not svg", (1., 1.), 2., "x"), None);
    // Twice the size it shows: shrunk to the column, and within PIXELS.
    assert_eq!(pixel_scale((400., 300.), 680.), 2.);
    assert_eq!(pixel_scale((1360., 300.), 680.), 1.);
    let s = pixel_scale((568., 43924.), 680.);
    assert!(s < 1. && (568. * s) * (43924. * s) <= super::PIXELS + 1., "{s}");
}

/// One of each supported type: parsed, laid out, drawable by resvg, in both looks.
#[test]
fn every_type_draws() {
    let r = renderer();
    for (name, src) in SAMPLES {
        for dark in [false, true] {
            let style = crate::theme::with_dark(dark, super::style);
            let d = super::draw(src, &style, frame(), &r).unwrap_or_else(|e| panic!("{name}: {e}"));
            let svg = std::str::from_utf8(&d.image.bytes).unwrap();
            assert!(!svg.contains("var("), "{name}: resvg reads no CSS variables");
            assert!(!svg.contains("<foreignObject"), "{name}: resvg can't draw HTML labels");
            assert!(svg.contains(&style.palette.fg) || svg.contains(&style.palette.line), "{name}: Theme colours");
            assert!(d.size.0 > 20. && d.size.1 > 20., "{name}: {:?}", d.size);
            r.parse_svg(svg.as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}

/// Every sample cut at each line and with a line dropped: an error or a
/// drawing, never a panic (the app aborts on one).
#[test]
fn broken_sources_never_panic() {
    let r = renderer();
    let style = super::style();
    let noise = ["-->", "[", "{{", "%%{init: {}}%%", "\u{2028}", ":::", "\"", "((", "|x|", "end"];
    for (_, src) in SAMPLES {
        let lines: Vec<&str> = src.lines().collect();
        for n in 0..=lines.len() {
            let _ = super::draw(&lines[..n].join("\n"), &style, frame(), &r);
            let mut skip = lines.clone();
            if n < skip.len() {
                skip.remove(n);
            }
            let _ = super::draw(&skip.join("\n"), &style, frame(), &r);
            for z in noise {
                let mut l = lines.clone();
                l.insert(n.min(l.len()), z);
                let _ = super::draw(&l.join("\n"), &style, frame(), &r);
            }
        }
    }
}

/// Colours come from the Theme tokens, so light and dark differ.
#[test]
fn styles_follow_the_theme() {
    let (light, dark) = (crate::theme::with_dark(false, super::style), crate::theme::with_dark(true, super::style));
    assert_ne!(light, dark);
    assert_ne!(light.palette.bg, dark.palette.bg);
    let r = renderer();
    let src = SAMPLES[0].1;
    let (a, b) = (super::draw(src, &light, frame(), &r).unwrap(), super::draw(src, &dark, frame(), &r).unwrap());
    assert_ne!(a.image.bytes, b.image.bytes);
    let svg = std::str::from_utf8(&b.image.bytes).unwrap();
    assert!(svg.contains(&dark.palette.fg), "dark text colour is written out");
}

/// A flowchart running across turns to run down in a narrow column.
#[test]
fn narrow_columns_turn_wide_flowcharts() {
    let r = renderer();
    let style = super::style();
    let src = "flowchart LR\n  A[One step] --> B[Another step] --> C[A third step] --> D[And the last step]";
    let wide = super::draw(src, &style, Frame { width: 1200., ..frame() }, &r).unwrap();
    let narrow = super::draw(src, &style, Frame { width: 320., ..frame() }, &r).unwrap();
    assert!(wide.size.0 > wide.size.1, "{:?}", wide.size);
    assert!(narrow.size.1 > narrow.size.0, "{:?}", narrow.size);
    // Quiet's usual column is over Pele's 640 pt breakpoint: a chain far
    // too wide for it turns too, one a little too wide only shrinks.
    let long = "flowchart LR\n  a[rect] --> b(round) --> c([stadium]) --> d[[subroutine]] --> e[(database)] --> f((circle)) --> g>asymmetric] --> h{rhombus} --> i{{hexagon}} --> j[/parallelogram/]";
    let d = super::draw(long, &style, Frame { width: 680., ..frame() }, &r).unwrap();
    assert!(d.size.1 > d.size.0, "{:?}", d.size);
    let d = super::draw(
        "flowchart LR\n  A[One step] --> B[Another step] --> C[A third step] --> D[And the last step]",
        &style,
        Frame { width: 680., ..frame() },
        &r,
    )
    .unwrap();
    assert!(d.size.0 > d.size.1, "{:?}", d.size);
}

#[test]
fn emoji_sequences_come_apart() {
    use super::one_glyph_emoji as o;
    assert!(matches!(o("flowchart LR\n  A[服务器] --> B"), std::borrow::Cow::Borrowed(_)));
    assert_eq!(o("🖥️ 服务器 ❤️"), "🖥 服务器 ❤");
    assert_eq!(o("👨‍👩‍👧 家庭 👍🏽 1️⃣ #️⃣"), "👨👩👧 家庭 👍 1 #");
    assert_eq!(o("🇨🇳 中国 🏴󠁧󠁢󠁳󠁣󠁴󠁿"), "CN 中国 🏴");
    // A ZWJ in a Devanagari word and a lone combining keycap stay.
    assert_eq!(o("क्‍ष a⃣"), "क्‍ष a⃣");
}

#[test]
fn syntax_errors_say_where() {
    let r = renderer();
    let style = super::style();
    let e = super::draw("flowchart TD\n  A --> B[[[ oops\n", &style, frame(), &r).err().unwrap();
    assert!(e.starts_with("2:"), "{e}");
    assert!(e.contains('^'), "{e}");
    assert_eq!(super::draw("hello there", &style, frame(), &r).err().unwrap(), "Not a Mermaid diagram");
    assert_eq!(
        super::draw("sankey-beta\n  A,B,10", &style, frame(), &r).err().unwrap(),
        "This kind of diagram isn't supported yet"
    );
    assert!(super::draw("sequenceDiagram\n  A->>", &style, frame(), &r).is_err());
    // Token names become plain words.
    let first = |s: &str| super::draw(s, &style, frame(), &r).err().unwrap().lines().next().unwrap().to_string();
    assert_eq!(first("flowchart TD\n  A --> B[[[ oops\n"), "2:12: Unexpected “[”");
    assert_eq!(first("flowchart LR\n  subgraph one\n    A --> B"), "3:12: Missing end");
    assert_eq!(first("stateDiagram-v2\n  state A {\n    [*] --> B"), "3:14: Missing }");
    assert_eq!(first("sequenceDiagram\n  A->>"), "2:7: This line is unfinished");
    assert_eq!(first("pie\n  \"A\" :"), "2:8: This line is unfinished");
    assert_eq!(first("flowchart SIDEWAYS\n  A --> B"), "1:10: Unexpected “SIDEWAYS”");
    // Readable messages stay; a header alone is empty, not an error in the grammar.
    assert!(first("gitGraph\n  commit\n  checkout nowhere").contains("not yet created"), "kept");
    for s in
        ["flowchart TD", "classDiagram\n", "%% note\nsequenceDiagram", "---\ntitle: x\n---\nmindmap", "xychart-beta"]
    {
        assert_eq!(super::draw(s, &style, frame(), &r).err().unwrap(), "The diagram is empty", "{s}");
    }
    assert!(super::draw("graph TD;A-->B", &style, frame(), &r).is_ok());
    assert!(super::draw("pie title Only a title", &style, frame(), &r).is_ok());
}

/// tests/fixtures/mermaid/<type>/*.mmd, 15–30 per type: those named
/// `error-*` (mermaid.js 12.2 rejects them) must fail with a message,
/// the rest draw in both looks; none may panic or take over 5 s.
#[test]
fn fixtures_conform() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mermaid");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|k| k.unwrap().path())
        .filter(|k| k.is_dir())
        .flat_map(|k| std::fs::read_dir(k).unwrap())
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "mmd"))
        .collect();
    files.sort();
    assert!(files.len() > 13 * 15, "{}", files.len());
    let mut bad = Vec::new();
    for dark in [false, true] {
        let style = crate::theme::with_dark(dark, super::style);
        for f in &files {
            let name = format!(
                "{}/{}",
                f.parent().unwrap().file_name().unwrap().to_string_lossy(),
                f.file_stem().unwrap().to_string_lossy()
            );
            let src = std::fs::read_to_string(f).unwrap();
            let (r, ms) = draw_guarded(&src, &style, frame());
            let look = if dark { "dark" } else { "light" };
            let (result, note) = match &r {
                Err(e) if e.starts_with("PANIC") || e.starts_with("TIMEOUT") => {
                    (e.split(':').next().unwrap(), e.clone())
                }
                Err(e) => ("error", e.lines().next().unwrap_or("").to_string()),
                Ok(d) => ("ok", check_svg(&d.image.bytes).err().unwrap_or_default()),
            };
            // An empty diagram may draw nothing or say why it can't.
            let (want_error, either) = (name.contains("-error-"), name.ends_with("-empty-body"));
            let fine = match &r {
                Ok(_) => (either || !want_error) && note.is_empty(),
                Err(e) => {
                    (either || want_error)
                        && !e.starts_with("PANIC")
                        && !e.starts_with("TIMEOUT")
                        && !e.trim().is_empty()
                }
            };
            if !fine || ms > 5000 {
                bad.push(format!("{name} ({look}): {result} {ms} ms {note}"));
            }
        }
    }
    assert!(bad.is_empty(), "{} of {} cases:\n{}", bad.len(), files.len() * 2, bad.join("\n"));
}

/// `draw` on its own thread: a panic or a hang becomes an `Err`.
fn draw_guarded(src: &str, style: &super::Style, frame: Frame) -> (Result<super::Diagram, String>, u128) {
    let (src, style, r) = (src.to_string(), style.clone(), renderer());
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::time::Instant::now();
    std::thread::spawn(move || {
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::draw(&src, &style, frame, &r)));
        let _ = tx.send(out.unwrap_or_else(|p| {
            Err(format!(
                "PANIC: {}",
                p.downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default()
            ))
        }));
    });
    let r = rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or_else(|_| Err("TIMEOUT: over 20 s".into()));
    (r, t.elapsed().as_millis())
}

/// What a drawable SVG must be: no CSS variables or HTML for resvg to
/// miss, and parsed by resvg.
fn check_svg(svg: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(svg).map_err(|e| e.to_string())?;
    if text.contains("var(") {
        return Err("var() in SVG".into());
    }
    if text.contains("<foreignObject") {
        return Err("foreignObject in SVG".into());
    }
    renderer().parse_svg(svg).map_err(|e| format!("resvg: {e}"))?;
    Ok(())
}

/// A diagram of type `kind` with about `n` parts (nodes, messages, tasks…).
fn big(kind: &str, n: usize) -> String {
    let mut s = String::new();
    let mut line = |l: String| {
        s.push_str("  ");
        s.push_str(&l);
        s.push('\n');
    };
    let head = match kind {
        "flowchart" => {
            for i in 1..n {
                line(format!("N{i}[Step {i}] --> N{}", i / 2));
                if i % 5 == 0 {
                    line(format!("N{i} --> N{}", i - 3));
                }
            }
            "flowchart TD"
        }
        "sequence" => {
            for i in 0..n {
                line(format!("P{}->>P{}: message {i}", i % 10, (i * 3 + 1) % 10));
            }
            "sequenceDiagram"
        }
        "class" => {
            for i in 1..n {
                line(format!("C{} <|-- C{i}", i / 3));
            }
            "classDiagram"
        }
        "state" => {
            line("[*] --> S0".into());
            for i in 1..n {
                line(format!("S{} --> S{i} : go {i}", i / 2));
            }
            "stateDiagram-v2"
        }
        "er" => {
            for i in 1..n {
                line(format!("E{} ||--o{{ E{i} : has", i / 2));
            }
            "erDiagram"
        }
        "gantt" => {
            line("dateFormat YYYY-MM-DD".into());
            for i in 0..n {
                if i % 20 == 0 {
                    line(format!("section S{i}"));
                }
                line(if i == 0 {
                    "t0 : t0, 2026-01-01, 2d".into()
                } else {
                    format!("t{i} : t{i}, after t{}, 1d", i - 1)
                });
            }
            "gantt"
        }
        "gitGraph" => {
            for i in 0..n {
                if i % 20 == 10 {
                    line(format!("branch b{i}"));
                }
                line("commit".into());
                if i % 20 == 19 {
                    line("checkout main".into());
                    line(format!("merge b{}", i - 9));
                }
            }
            "gitGraph"
        }
        "mindmap" => {
            line("root".into());
            for i in 0..n {
                line(format!("{}n{i}", " ".repeat(2 + 2 * (1 + (i % 3 != 0) as usize))));
            }
            "mindmap"
        }
        "pie" => {
            for i in 0..n {
                line(format!("\"s{i}\" : {}", 1 + i % 7));
            }
            "pie"
        }
        "timeline" => {
            for i in 0..n {
                line(format!("{} : event {i}", 1900 + i));
            }
            "timeline"
        }
        "journey" => {
            line("section S".into());
            for i in 0..n {
                line(format!("Task {i}: {}: Me", 1 + i % 5));
            }
            "journey"
        }
        "quadrant" => {
            for i in 0..n {
                line(format!("p{i}: [{:.2}, {:.2}]", (i * 37 % 100) as f64 / 100., (i * 61 % 100) as f64 / 100.));
            }
            "quadrantChart"
        }
        "xychart" => {
            line(format!("line [{}]", (0..n).map(|i| (i * 7 % 50).to_string()).collect::<Vec<_>>().join(", ")));
            "xychart-beta"
        }
        _ => unreachable!(),
    };
    format!("{head}\n{s}")
}

/// Big diagrams (a few hundred parts each type) draw, in reasonable time.
#[test]
fn big_diagrams_draw() {
    let style = super::style();
    let n = 200;
    for kind in [
        "flowchart",
        "sequence",
        "class",
        "state",
        "er",
        "gantt",
        "gitGraph",
        "mindmap",
        "pie",
        "timeline",
        "journey",
        "quadrant",
        "xychart",
    ] {
        let src = big(kind, n);
        let (d, ms) = draw_guarded(&src, &style, frame());
        let d = d.unwrap_or_else(|e| panic!("{kind} {n}: {e}"));
        let px = resvg::usvg::Tree::from_data(&d.image.bytes, &resvg::usvg::Options::default()).unwrap().size();
        assert!(
            (px.width() * px.height()) as f64 <= super::PIXELS * 1.01 && px.width() <= 2. * 680. + 1.,
            "{kind} {n}: {px:?}"
        );
        // Generous for a debug build; a release draws these in well under a second.
        assert!(ms < 15_000, "{kind} {n}: {ms} ms");
    }
}

pub(super) const SAMPLES: &[(&str, &str)] = &[
    ("flowchart", "flowchart LR\n  A[开始] --> B{检查}\n  B -- 是 --> C[完成]\n  B -- 否 --> D[重试] --> B"),
    (
        "sequence",
        "sequenceDiagram\n  participant U as 用户\n  U->>App: 打开\n  alt 命中\n    App-->>U: 304\n  else\n    App-->>U: 200\n  end\n  Note over U,App: 同步\n  loop 每 30 秒\n    App->>App: 心跳\n  end",
    ),
    (
        "class",
        "classDiagram\n  class Animal {\n    +String name\n    +eat() void\n  }\n  Animal <|-- Dog\n  Animal <|-- Cat",
    ),
    (
        "state",
        "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running : start\n  Running --> Idle : stop\n  Running --> [*]",
    ),
    ("er", "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  CUSTOMER {\n    string name\n  }"),
    (
        "gantt",
        "gantt\n  title 计划\n  dateFormat YYYY-MM-DD\n  section 开发\n  解析 :a1, 2026-01-01, 7d\n  布局 :after a1, 10d",
    ),
    ("pie", "pie title 时间\n  \"写作\" : 45\n  \"阅读\" : 30\n  \"整理\" : 25"),
    ("mindmap", "mindmap\n  root((Quiet))\n    编辑\n      块\n    导出\n      PDF"),
    ("journey", "journey\n  title 写笔记\n  section 开始\n    打开应用: 5: 我\n    输入: 3: 我"),
    ("timeline", "timeline\n  title 历史\n  2024 : 原型\n  2025 : 公测 : 插件"),
    ("gitGraph", "gitGraph\n  commit\n  branch dev\n  commit\n  checkout main\n  merge dev"),
    (
        "quadrantChart",
        "quadrantChart\n  title Reach\n  x-axis Low --> High\n  y-axis Low --> High\n  A: [0.3, 0.6]\n  B: [0.45, 0.23]",
    ),
    (
        "xychart",
        "xychart-beta\n  title \"Sales\"\n  x-axis [jan, feb, mar]\n  y-axis \"Revenue\" 0 --> 100\n  bar [30, 60, 90]\n  line [20, 50, 80]",
    ),
];
