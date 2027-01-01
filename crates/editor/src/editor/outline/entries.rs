//! The headings an outline lists.

use crate::editor::core::TITLE;
use crate::editor::rows::flattens;
use crate::model::{Block, BlockId, BlockKind, Document, InlineKind, Marks, RichText};
use gpui::*;

/// One catalogue row.
#[derive(Clone, Debug)]
pub(crate) struct CatEntry {
    pub(crate) id: BlockId,
    /// The label as text: inline objects read as their words, formulas as
    /// `$source$` (the tooltip of a row that draws them).
    pub(crate) text: SharedString,
    /// Set when the label holds an inline formula: the row draws it with the
    /// editor's rich-text element, other inline objects as their words.
    pub(crate) rich: Option<RichText>,
    /// A rich label's drawn width, normal and semibold (`update_catalogue`).
    pub(crate) w: (f32, f32),
    /// 1 for the title and the top heading level present.
    pub(crate) level: usize,
    pub(crate) h1: bool,
    /// The page list item showing it (or the one hiding it).
    pub(crate) item: usize,
}

/// A heading's outline label: newlines become spaces, a file, button,
/// reminder, mention or footnote its words, and an inline formula stays a
/// formula in the rich label (`None` when there is none).
pub(super) fn label(text: &RichText) -> (String, Option<RichText>) {
    let (mut plain, mut rich, mut math) = (String::new(), RichText::default(), false);
    for (range, marks) in text.spans() {
        let Some(obj) = marks.inline.as_ref() else {
            let s = text.text[range].replace('\n', " ");
            plain.push_str(&s);
            rich.push(&s, Marks::default());
            continue;
        };
        if let Some(src) = obj.equation() {
            math = true;
            plain.push_str(&format!("${src}$"));
            rich.push(&text.text[range], Marks { inline: Some(obj.clone()), ..Marks::default() });
            continue;
        }
        let words = match &obj.kind {
            InlineKind::Footnote(id) => format!("[^{id}]"),
            _ => crate::docxml::raw_summary(&obj.xml).0.replace('\n', " "),
        };
        plain.push_str(&words);
        rich.push(&words, Marks::default());
    }
    (plain, math.then_some(rich))
}

/// The title plus every heading outside tables and callouts, in page order.
/// Levels are ranks among the heading levels present, so a document of h2
/// and h4 indents only once.
pub(crate) fn entries(doc: &Document, name: &SharedString) -> Vec<CatEntry> {
    let raw = headings(doc);
    if raw.is_empty() {
        return vec![];
    }
    // Numbered headings read "1.2 Title".
    let orders = crate::editor::core::heading_orders(&doc.blocks);
    let mut levels: Vec<u8> = raw.iter().map(|r| r.2).collect();
    levels.sort();
    levels.dedup();
    let mut out =
        vec![CatEntry { id: TITLE, text: name.clone(), rich: None, w: (0., 0.), level: 1, h1: false, item: 0 }];
    out.extend(raw.into_iter().map(|(id, text, l, item)| {
        let (text, rich) = lead(orders.get(&id).map(|o| o.to_string()), label(text));
        CatEntry {
            id,
            text: text.into(),
            rich,
            w: (0., 0.),
            level: levels.iter().position(|x| *x == l).unwrap_or(0) + 1,
            h1: l == 1,
            item,
        }
    }));
    out
}

/// The headings `entries` lists: id, text, level and the page list item showing it (or hiding it).
pub(super) fn headings(doc: &Document) -> Vec<(BlockId, &RichText, u8, usize)> {
    // which blocks are rows as `visible_with_gaps` has them, without their gaps (half the time, in a million characters)
    fn walk<'a>(list: &'a [Block], item: &mut usize, shown: bool, raw: &mut Vec<(BlockId, &'a RichText, u8, usize)>) {
        let mut hide_below: Option<u8> = None;
        for b in list {
            let hidden =
                hide_below.is_some_and(|level| !matches!(b.kind, BlockKind::Heading { level: l, .. } if l <= level));
            if !hidden {
                hide_below = match b.kind {
                    BlockKind::Heading { level, .. } if b.folded => Some(level),
                    _ => None,
                };
            }
            let row = shown && !hidden;
            if row {
                *item += 1;
            }
            if let BlockKind::Heading { level, .. } = b.kind {
                raw.push((b.id, &b.text, level, *item));
            }
            match b.kind {
                BlockKind::Table(_) | BlockKind::Callout { .. } => {}
                _ => walk(&b.children, item, row && flattens(b), raw),
            }
        }
    }
    let mut raw = vec![];
    walk(&doc.blocks, &mut 0, true, &mut raw);
    raw
}

/// A number before a label.
fn lead(s: Option<String>, (text, rich): (String, Option<RichText>)) -> (String, Option<RichText>) {
    match s {
        Some(s) => (
            format!("{s} {text}"),
            rich.map(|r| {
                let mut t = RichText::plain(format!("{s} "));
                t.append(&r);
                t
            }),
        ),
        None => (text, rich),
    }
}

/// `entries` after only the text of `ids` changed since they were listed, or blocks other than headings
/// (`Core::changes_since`): the same headings, these relabelled.
pub(super) fn relabel(
    entries: &mut [CatEntry],
    blocks: &[Block],
    ids: &[BlockId],
    heading: impl Fn(BlockId) -> Option<RichText>,
) {
    let mut orders = None;
    for id in ids {
        let Some(e) = entries.iter_mut().find(|e| e.id == *id) else { continue };
        let Some(t) = heading(*id) else { continue };
        let orders = orders.get_or_insert_with(|| crate::editor::core::heading_orders(blocks));
        let (text, rich) = lead(orders.get(id).map(|o| o.to_string()), label(&t));
        if e.text.as_ref() != text || e.rich != rich {
            (e.text, e.rich, e.w) = (text.into(), rich, (0., 0.))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::entries;

    use crate::model::{Block, BlockKind, Document, Inline, InlineKind, Marks, RichText};

    #[test]
    fn outline_labels_keep_inline_formulas() {
        let mut heading = RichText::plain("Energy ");
        heading.push(
            "\u{fffc}",
            Marks {
                inline: Some(Inline { kind: InlineKind::Equation("E=mc^2".into()), xml: "E=mc^2".into() }),
                ..Marks::default()
            },
        );
        heading.push(" flow", Marks::default());
        let blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, heading)];
        let doc = Document { blocks, ..Default::default() };
        let rows = entries(&doc, &"Doc".into());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].text, "Energy $E=mc^2$ flow");
        let rich = rows[1].rich.as_ref().unwrap();
        assert_eq!(rich.text, "Energy \u{fffc} flow");
        assert!(rich.runs.iter().any(|r| r.marks.inline.as_ref().and_then(Inline::equation) == Some("E=mc^2")));
        assert!(rows[0].rich.is_none());
    }

    #[test]
    fn kept_inline_objects_show_their_words() {
        let mut heading = RichText::plain("By ");
        heading.push(
            "\u{fffc}",
            Marks {
                inline: Some(Inline {
                    kind: InlineKind::Other { tag: "cite".into() },
                    xml: "<cite type=\"user\">R&amp;D <b>张三</b></cite>".into(),
                }),
                ..Marks::default()
            },
        );
        let blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, heading)];
        let doc = Document { blocks, ..Default::default() };
        let rows = entries(&doc, &"Doc".into());
        // Words only: a plain row, with its ellipsis and tooltip.
        assert_eq!(rows[1].text, "By R&D 张三");
        assert!(rows[1].rich.is_none());
    }
}

#[cfg(test)]
mod unpinned_tests {

    use crate::editor::outline::CatMode;
    use crate::editor::view::Editor;
    use crate::model::{Block, BlockKind, Document, RichText};
    use gpui::{AppContext, Modifiers, TestAppContext, px, size};

    /// The folded outline's button draws, and the pointer on it shows its tooltip: it took two hover
    /// listeners (its own, clearing the block's handle, and its tooltip's), which GPUI refuses, so a
    /// build with debug assertions panicked on opening any page with headings and the outline folded
    ///; a release build dropped the first.
    #[gpui::test]
    fn the_folded_outline_draws_and_its_button_takes_the_pointer(cx: &mut TestAppContext) {
        let blocks = vec![
            Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain("One")),
            Block::new(BlockKind::Text, RichText::plain("text")),
            Block::new(BlockKind::Heading { level: 2, seq_auto: false }, RichText::plain("Two")),
        ];
        let doc = Document { title: RichText::plain("outline"), blocks, ..Default::default() };
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| {
            cx.new(|cx| Editor::new(doc, std::env::temp_dir(), window, cx))
        });
        vcx.simulate_resize(size(px(1300.), px(900.)));
        editor.update(&mut vcx, |ed, cx| ed.set_cat_pinned(false, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            let a = window.draw(cx);
            a.clear(cx);
        });
        let pin = vcx.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(e.layout.cat, CatMode::Unpinned);
            e.cat_pin_rect.get()
        });
        let pin = pin.expect("the folded outline's button is drawn");
        vcx.simulate_mouse_move(pin.center(), None, Modifiers::default());
        vcx.run_until_parked();
        assert!(vcx.update(|_, cx| editor.read(cx).hover.is_none()), "no block's handle under the button");
    }
}
