//! Sizes, spacing and colors of a document.

use gpui_kit::{component::ActiveTheme as _, *};

use crate::{outline::Role, text::TextStyle};

/// The widest a line of text gets. Longer ones are hard to follow back.
pub const COLUMN_WIDTH: Pixels = px(720.);
/// Space on either side of the column when the pane is narrower than it.
pub const PAGE_INSET: Pixels = px(28.);
pub(crate) const PAGE_TOP: Pixels = px(20.);
/// Room below the last line, so that typing never happens at the very edge.
pub(crate) const PAGE_BOTTOM: Pixels = px(120.);
/// The width of a list marker, and how far each level of a list moves in.
pub(crate) const INDENT: Pixels = px(24.);
pub(crate) const QUOTE_INDENT: Pixels = px(16.);

const BODY: (f32, f32) = (15., 24.);
const CODE: (f32, f32) = (13., 20.);

/// The space above a line, given what is above it.
pub(crate) fn gap(above: Option<&Role>, role: &Role) -> Pixels {
    let Some(above) = above else { return px(0.) };
    let list = |role: &Role| match role {
        Role::Bullet { .. } => Some(0),
        Role::Numbered(_) => Some(1),
        Role::Task { .. } => Some(2),
        _ => None,
    };
    px(match (above, role) {
        (_, Role::TableRow { row: 1.., .. }) => 0.,
        (Role::Heading(_), Role::Heading(_)) => 10.,
        (_, Role::Heading(1)) => 26.,
        (_, Role::Heading(2)) => 22.,
        (_, Role::Heading(_)) => 18.,
        (Role::Heading(_), _) => 6.,
        (above, role) if list(above).is_some() && list(above) == list(role) => 3.,
        (_, Role::Code | Role::TableRow { .. } | Role::Image | Role::Divider) => 12.,
        (Role::Code | Role::TableRow { .. } | Role::Image | Role::Divider, _) => 12.,
        _ => 8.,
    })
}

/// About how tall a line with so many bytes of Markdown is, with the gap above it.
pub(crate) fn typical_height(length: usize) -> Pixels {
    const BYTES_PER_ROW: usize = 95;
    px(BODY.1 * length.div_ceil(BYTES_PER_ROW).max(1) as f32 + 8.)
}

/// How the text of a line is set.
pub(crate) fn text_style(role: &Role, cx: &App) -> TextStyle {
    let theme = cx.theme();
    let ((size, line_height), weight) = match role {
        Role::Heading(1) => ((22., 30.), FontWeight::BOLD),
        Role::Heading(2) => ((18., 26.), FontWeight::BOLD),
        Role::Heading(3) => ((16., 24.), FontWeight::SEMIBOLD),
        Role::Heading(_) | Role::TableHeader => (BODY, FontWeight::SEMIBOLD),
        Role::Code | Role::Other => (CODE, FontWeight::NORMAL),
        _ => (BODY, FontWeight::NORMAL),
    };
    let done = matches!(role, Role::Task { done: true });
    TextStyle {
        font: Font { weight, ..font(theme.font_family.clone()) },
        mono: font(theme.mono_font_family.clone()),
        size: px(size),
        line_height: px(line_height),
        color: if done { theme.muted_foreground } else { theme.foreground },
        link: theme.link,
        chip: theme.muted,
        accent_chip: theme.link.opacity(0.12),
        mistake: theme.danger,
        strike: done,
    }
}
