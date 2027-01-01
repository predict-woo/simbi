//! Static menu data: slash items with their search keywords, turn-into
//! targets, code languages and callout emoji.

use crate::model::BlockKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlashKind {
    Text,
    Heading(u8),
    Ordered,
    Bullet,
    Code,
    Quote,
    Divider,
    Link,
    Todo,
    Image,
    Table,
    Callout,
    Formula,
    /// `[[12:34]]`, the moment the app is at.
    Timestamp,
}

pub(crate) struct SlashItem {
    pub(crate) kind: SlashKind,
    pub(crate) label: &'static str,
    pub(crate) icon: &'static str,
    /// Slash-menu icons are tinted per block family.
    pub(crate) color: u32,
    pub(crate) group: usize,
    pub(crate) keywords: &'static [&'static str],
}

pub(crate) struct SlashGroup {
    pub(crate) title: &'static str,
}

/// Icons per row in the basic group's icon grid.
pub(crate) const GRID_COLS: usize = 6;
pub(crate) const GROUPS: [SlashGroup; 2] = [SlashGroup { title: "Basic" }, SlashGroup { title: "Common" }];

pub(crate) const BLUE: u32 = 0x336df4;
pub(crate) const INDIGO: u32 = 0x5b65f5;
pub(crate) const GREEN: u32 = 0x35bd4b;
pub(crate) const ORANGE: u32 = 0xff811a;
pub(crate) const YELLOW: u32 = 0xffc60a;
pub(crate) const TEAL: u32 = 0x2dbeab;
pub(crate) const NEUTRAL: u32 = 0x2b2f36;

pub(crate) const SLASH_ITEMS: &[SlashItem] = &[
    SlashItem { kind: SlashKind::Text, label: "Text", icon: "type", color: BLUE, group: 0, keywords: &[] },
    SlashItem {
        kind: SlashKind::Heading(1),
        label: "Heading 1",
        icon: "heading-1",
        color: BLUE,
        group: 0,
        keywords: &["heading1", "header1", "h1"],
    },
    SlashItem {
        kind: SlashKind::Heading(2),
        label: "Heading 2",
        icon: "heading-2",
        color: BLUE,
        group: 0,
        keywords: &["heading2", "header2", "h2"],
    },
    SlashItem {
        kind: SlashKind::Heading(3),
        label: "Heading 3",
        icon: "heading-3",
        color: BLUE,
        group: 0,
        keywords: &["heading3", "header3", "h3"],
    },
    SlashItem {
        kind: SlashKind::Heading(4),
        label: "Heading 4",
        icon: "heading-4",
        color: BLUE,
        group: 0,
        keywords: &["heading4", "header4", "h4"],
    },
    SlashItem {
        kind: SlashKind::Heading(5),
        label: "Heading 5",
        icon: "heading-5",
        color: BLUE,
        group: 0,
        keywords: &["heading5", "header5", "h5"],
    },
    SlashItem {
        kind: SlashKind::Ordered,
        label: "Numbered list",
        icon: "list-ordered",
        color: INDIGO,
        group: 0,
        keywords: &["numbered", "ordered", "list"],
    },
    SlashItem {
        kind: SlashKind::Bullet,
        label: "Bulleted list",
        icon: "list",
        color: INDIGO,
        group: 0,
        keywords: &["bullet", "unordered", "list"],
    },
    SlashItem { kind: SlashKind::Todo, label: "Task", icon: "todo", color: INDIGO, group: 0, keywords: &["todo"] },
    SlashItem {
        kind: SlashKind::Code,
        label: "Code block",
        icon: "braces",
        color: GREEN,
        group: 0,
        keywords: &["code"],
    },
    SlashItem { kind: SlashKind::Quote, label: "Quote", icon: "quote", color: BLUE, group: 0, keywords: &["cite"] },
    SlashItem {
        kind: SlashKind::Callout,
        label: "Callout",
        icon: "callout",
        color: ORANGE,
        group: 0,
        keywords: &["highlight"],
    },
    SlashItem {
        kind: SlashKind::Divider,
        label: "Divider",
        icon: "divider",
        color: ORANGE,
        group: 0,
        keywords: &["line"],
    },
    SlashItem {
        kind: SlashKind::Link,
        label: "Link",
        icon: "link",
        color: BLUE,
        group: 0,
        keywords: &["url", "hyperlink"],
    },
    SlashItem {
        kind: SlashKind::Timestamp,
        label: "Timestamp",
        icon: "clock",
        color: BLUE,
        group: 1,
        keywords: &["time", "moment", "now", "recording"],
    },
    SlashItem { kind: SlashKind::Todo, label: "Task", icon: "todo", color: INDIGO, group: 1, keywords: &["todo"] },
    SlashItem { kind: SlashKind::Image, label: "Image", icon: "image", color: YELLOW, group: 1, keywords: &[] },
    SlashItem { kind: SlashKind::Table, label: "Table", icon: "table", color: TEAL, group: 1, keywords: &[] },
    SlashItem {
        kind: SlashKind::Callout,
        label: "Callout",
        icon: "callout",
        color: ORANGE,
        group: 1,
        keywords: &["highlight"],
    },
    SlashItem {
        kind: SlashKind::Formula,
        label: "Equation",
        icon: "sigma",
        color: NEUTRAL,
        group: 1,
        keywords: &["latex", "formula", "math"],
    },
];

/// Whether a basic-group item shows in the icon grid. Text shows only where
/// the new block isn't already a text line (Add below, "/" after text), and
/// Task takes its place on an empty line; Task and callout also sit in Common, so
/// a filtered list keeps just those copies.
pub(crate) fn basic_visible(kind: SlashKind, grid: bool, with_text: bool) -> bool {
    match kind {
        SlashKind::Text => !grid || with_text,
        SlashKind::Todo => grid && !with_text,
        SlashKind::Callout => grid,
        _ => true,
    }
}

/// Shortcut and Markdown hint for a basic item's grid tooltip.
pub(crate) fn basic_tip(kind: SlashKind) -> (Option<&'static str>, Option<&'static str>) {
    let turn = |label: &str| TURN_ITEMS.iter().find(|t| t.label == label).map(|t| (t.keys, t.md));
    match kind {
        SlashKind::Text => turn("Text"),
        SlashKind::Heading(l) => {
            turn(["Heading 1", "Heading 2", "Heading 3", "Heading 4", "Heading 5"][(l.clamp(1, 5) - 1) as usize])
        }
        SlashKind::Ordered => turn("Numbered list"),
        SlashKind::Bullet => turn("Bulleted list"),
        SlashKind::Code => turn("Code block"),
        SlashKind::Quote => turn("Quote"),
        SlashKind::Divider => Some((Some("⌘ + ⌥ + S"), Some("---"))),
        SlashKind::Link => Some((Some("⌘ + K"), None)),
        _ => None,
    }
    .unwrap_or((None, None))
}

/// Rank: item prefix > group prefix > item contains > group contains; ties
/// keep table order. Returns indices into `SLASH_ITEMS`.
pub(crate) fn filter_slash(query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..SLASH_ITEMS.len()).collect();
    }
    let prefix = |words: &[&str]| words.iter().any(|w| w.to_lowercase().starts_with(&q));
    let contains = |words: &[&str]| words.iter().any(|w| w.to_lowercase().contains(&q));
    let mut ranked: Vec<(u8, usize)> = vec![];
    for (i, it) in SLASH_ITEMS.iter().enumerate() {
        let item_words: Vec<&str> = [it.label].into_iter().chain(it.keywords.iter().copied()).collect();
        let group_words = &[GROUPS[it.group].title];
        let rank = if prefix(&item_words) {
            0
        } else if prefix(group_words) {
            1
        } else if contains(&item_words) {
            2
        } else if contains(group_words) {
            3
        } else {
            continue;
        };
        ranked.push((rank, i));
    }
    ranked.sort_by_key(|(r, _)| *r);
    ranked.into_iter().map(|(_, i)| i).collect()
}

/// Turn-into grid of the block menu, in order, with the shortcut shown in tooltips.
pub(crate) struct TurnItem {
    pub(crate) label: &'static str,
    /// The action its shortcut runs (for the hint once the user rebinds it).
    pub(crate) action: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) keys: Option<&'static str>,
    /// Tooltip: "Name (keys)" and a "Markdown: …" line.
    pub(crate) tip: &'static str,
    pub(crate) md: Option<&'static str>,
    pub(crate) kind: fn() -> BlockKind,
}

pub(crate) const TURN_ITEMS: &[TurnItem] = &[
    TurnItem {
        label: "Text",
        action: "editor::TurnText",
        icon: "type",
        keys: Some("⌘ + ⌥ + 0"),
        tip: "Text",
        md: None,
        kind: || BlockKind::Text,
    },
    TurnItem {
        label: "Heading 1",
        action: "editor::TurnH1",
        icon: "heading-1",
        keys: Some("⌘ + ⌥ + 1"),
        tip: "Heading 1",
        md: Some("# Space"),
        kind: || heading(1),
    },
    TurnItem {
        label: "Heading 2",
        action: "editor::TurnH2",
        icon: "heading-2",
        keys: Some("⌘ + ⌥ + 2"),
        tip: "Heading 2",
        md: Some("## Space"),
        kind: || heading(2),
    },
    TurnItem {
        label: "Heading 3",
        action: "editor::TurnH3",
        icon: "heading-3",
        keys: Some("⌘ + ⌥ + 3"),
        tip: "Heading 3",
        md: Some("### Space"),
        kind: || heading(3),
    },
    TurnItem {
        label: "Heading 4",
        action: "editor::TurnH4",
        icon: "heading-4",
        keys: Some("⌘ + ⌥ + 4"),
        tip: "Heading 4",
        md: Some("#### Space"),
        kind: || heading(4),
    },
    TurnItem {
        label: "Heading 5",
        action: "editor::TurnH5",
        icon: "heading-5",
        keys: Some("⌘ + ⌥ + 5"),
        tip: "Heading 5",
        md: Some("##### Space"),
        kind: || heading(5),
    },
    TurnItem {
        label: "Numbered list",
        action: "editor::TurnOrdered",
        icon: "list-ordered",
        keys: Some("⌘ + Shift + 7"),
        tip: "Numbered list",
        md: Some("1. Space"),
        kind: || BlockKind::Ordered { seq: None },
    },
    TurnItem {
        label: "Bulleted list",
        action: "editor::TurnBullet",
        icon: "list",
        keys: Some("⌘ + Shift + 8"),
        tip: "Bulleted list",
        md: Some("- Space or * Space"),
        kind: || BlockKind::Bullet,
    },
    TurnItem {
        label: "Task",
        action: "editor::TurnTodo",
        icon: "todo",
        keys: Some("⌘ + ⌥ + T"),
        tip: "To-do list",
        md: Some("[] Space"),
        kind: || BlockKind::Todo { done: false },
    },
    TurnItem {
        label: "Code block",
        action: "editor::TurnCode",
        icon: "braces",
        keys: Some("⌘ + ⌥ + C"),
        tip: "Code block",
        md: Some("``` Space or ``` language Space"),
        kind: || code_block("Plain Text"),
    },
    TurnItem {
        label: "Quote",
        action: "editor::TurnQuote",
        icon: "quote",
        keys: Some("⌘ + Shift + >"),
        tip: "Quote",
        md: Some("> Space"),
        kind: || BlockKind::Quote,
    },
    TurnItem {
        label: "Callout",
        action: "",
        icon: "callout",
        keys: None,
        tip: "Callout",
        md: None,
        kind: || callout(None),
    },
];

/// Which variant of the handle menu a block gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MenuShape {
    /// Text, headings, lists, todos, quotes: full grid, Indent and align, Color.
    Text,
    /// Code blocks: grid without callout, indent only.
    Code,
    /// Callouts: grid acts on the content (no Code block / Quote), indent only.
    Callout,
    /// Dividers, images, grids…: indent only.
    Other,
}

impl MenuShape {
    pub(crate) fn of(kind: &BlockKind) -> Self {
        match kind {
            BlockKind::Text
            | BlockKind::Heading { .. }
            | BlockKind::Ordered { .. }
            | BlockKind::Bullet
            | BlockKind::Todo { .. }
            | BlockKind::Quote => MenuShape::Text,
            BlockKind::Code { .. } => MenuShape::Code,
            BlockKind::Callout { .. } => MenuShape::Callout,
            _ => MenuShape::Other,
        }
    }

    pub(crate) fn turn_items(self) -> Vec<&'static TurnItem> {
        let keep = |t: &&TurnItem| match self {
            MenuShape::Text => true,
            MenuShape::Code => t.label != "Callout",
            MenuShape::Callout => !matches!(t.label, "Code block" | "Quote"),
            MenuShape::Other => false,
        };
        TURN_ITEMS.iter().filter(keep).collect()
    }
}

pub(crate) fn heading(level: u8) -> BlockKind {
    BlockKind::Heading { level, seq_auto: false }
}

pub(crate) fn code_block(lang: &str) -> BlockKind {
    BlockKind::code(lang)
}

pub(crate) fn callout(emoji: Option<&str>) -> BlockKind {
    BlockKind::Callout {
        emoji: emoji.map(str::to_string).unwrap_or_else(random_emoji),
        bg: Some(crate::model::ColorName("light-orange".into())),
        border: Some(crate::model::ColorName("orange".into())),
        text_color: None,
        md: None,
    }
}

/// True when `kind` is the same turn-into target as `current` (for the active state).
pub(crate) fn same_kind(a: &BlockKind, b: &BlockKind) -> bool {
    match (a, b) {
        (BlockKind::Heading { level: x, .. }, BlockKind::Heading { level: y, .. }) => x == y,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

pub(crate) const CALLOUT_EMOJI: [&str; 30] = [
    "💡", "👍", "🌟", "🎉", "📌", "📚", "✏️", "✍️", "❤️", "📍", "🥖", "⚽", "🎹", "🎼", "⛱️", "🎨", "🥇", "🏆", "🎁",
    "🌅", "🏕️", "🏖️", "🏝️", "🚅", "🥛", "🌰", "🍰", "🍞", "🦄", "🐵",
];

pub(crate) fn random_index(n: usize) -> usize {
    let r = uuid::Uuid::new_v4().as_u128();
    (r % n as u128) as usize
}

pub(crate) fn random_emoji() -> String {
    CALLOUT_EMOJI[random_index(CALLOUT_EMOJI.len())].to_string()
}

use crate::lang::LANGS;

pub(crate) fn filter_languages(q: &str) -> Vec<&'static str> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return LANGS.iter().map(|l| l.0).collect();
    }
    let names = || LANGS.iter().map(|l| l.0);
    let mut prefix: Vec<&str> = names().filter(|l| l.to_lowercase().starts_with(&q)).collect();
    let rest = names().filter(|l| !l.to_lowercase().starts_with(&q) && l.to_lowercase().contains(&q));
    prefix.extend(rest);
    prefix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_finds_its_items_best_first() {
        let found = |query: &str| filter_slash(query).into_iter().map(|i| SLASH_ITEMS[i].label).collect::<Vec<_>>();
        assert_eq!(found("tab"), ["Table"]);
        assert_eq!(found("list"), ["Numbered list", "Bulleted list"], "a search word counts like the name");
        assert_eq!(found("H2"), ["Heading 2"], "whatever the case");
        assert!(filter_slash("common").iter().all(|i| SLASH_ITEMS[*i].group == 1), "a group's name finds the group");
        assert!(found("zzz").is_empty());
        assert_eq!(filter_slash("  ").len(), SLASH_ITEMS.len());
    }
}
