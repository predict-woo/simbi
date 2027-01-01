//! The colors of the app.

use gpui_kit::assets::IconName;
use gpui_kit::base::{Radio, RadioGroup};
use gpui_kit::component::setting::{SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Axis, Div, Hsla, InteractiveElement as _, ParentElement as _, Rems, Styled as _, div, rems};
use simbi_core::ColorTheme;

use crate::app::Simbi;
use crate::settings::change;
use crate::theme::Palette;

pub fn page() -> SettingPage {
    let themes = SettingGroup::new()
        .title("Theme")
        .description("Each has a light and a dark look, and follows your Mac between them.")
        .item(SettingItem::render(|_, _, cx| themes(cx)));
    SettingPage::new("Appearance").icon(IconName::Palette).group(themes)
}

fn themes(cx: &App) -> RadioGroup {
    let chosen = Simbi::global(cx).settings.read(cx).current().color_theme;
    let count = ColorTheme::ALL.len();
    let cards = ColorTheme::ALL.into_iter().enumerate();
    RadioGroup::new("themes")
        .axis(Axis::Horizontal)
        .flex()
        .flex_wrap()
        .gap_2()
        .children(cards.map(|(index, theme)| card(theme, theme == chosen, cx).set_position(index + 1, count)))
}

fn card(theme: ColorTheme, is_chosen: bool, cx: &App) -> Radio {
    let colors = cx.theme();
    Radio::new(theme.title())
        .accessibility_label(theme.title())
        .checked(is_chosen)
        .on_change(move |_, _, _, cx| change(cx, |settings| settings.color_theme = theme))
        .v_flex()
        .items_center()
        .gap_1()
        .p_1()
        .rounded(colors.radius_lg)
        .border_2()
        .border_color(if is_chosen { colors.primary } else { colors.transparent })
        .when(!is_chosen, |card| card.hover(|card| card.bg(colors.secondary_hover)))
        .focus_visible(|card| card.bg(colors.secondary_active))
        .text_sm()
        .text_color(if is_chosen { colors.foreground } else { colors.muted_foreground })
        .child(preview(&Palette::new(theme, colors.is_dark())).rounded(colors.radius))
        .child(theme.title())
}

/// A tiny window in the colors of a theme: a sidebar with a chosen note, and a page with a link.
fn preview(palette: &Palette) -> Div {
    let line = |width: Rems, color: Hsla| div().w(width).h(rems(0.25)).rounded_full().bg(color);
    let note = |color: Hsla| div().p_1().rounded_sm().bg(color).child(line(rems(1.25), palette.quiet_ink.opacity(0.6)));
    let nothing = palette.desk.opacity(0.);
    let sidebar = v_flex().p_1().bg(palette.desk).children([nothing, palette.pressed, nothing].map(note));
    let page = v_flex()
        .flex_1()
        .p_2()
        .gap_1p5()
        .bg(palette.paper)
        .border_l_1()
        .border_color(palette.line)
        .child(line(rems(2.25), palette.ink))
        .child(line(rems(3.5), palette.quiet_ink))
        .child(line(rems(3.), palette.quiet_ink))
        .child(line(rems(1.5), palette.accent));
    h_flex()
        .items_stretch()
        .w(rems(7.))
        .h(rems(4.))
        .overflow_hidden()
        .border_1()
        .border_color(palette.line)
        .child(sidebar)
        .child(page)
}
