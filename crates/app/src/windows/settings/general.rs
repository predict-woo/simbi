//! Where the notes are, how they are written, and new versions.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, Styled as _, Window};
use simbi_core::updates::{UpdateChannel, UpdateMode};
use simbi_core::{Home, relaunch_after_quit};

use super::page::{Group, Item, Page};
use crate::app::Simbi;
use crate::ui::{OpensPopup as _, abbreviated, choice_menu, pick_folder};
use crate::updates::{Updates, app_name};

pub fn page(cx: &App) -> Page {
    let folder = Item::new(abbreviated(Simbi::global(cx).home.root()), folder_control())
        .description("Every note is a folder with plain files in it.");
    let spell_check = Item::switch("Check spelling", |settings| &mut settings.spell_check_enabled)
        .description("Underlines words that may be misspelled. Right-click one for suggestions.");
    let groups = vec![Group::new("Notes folder", [folder]), Group::new("Writing", [spell_check]), updates(cx)];
    Page { title: "General", icon: IconName::Settings, groups }
}

fn updates(cx: &App) -> Group {
    let updates = Simbi::global(cx).updates.read(cx);
    let is_off = !updates.is_supported();
    let check = Button::new("check-for-updates")
        .outline()
        .small()
        .label("Check now")
        .disabled(is_off)
        .on_click(|_, _, cx| Simbi::global(cx).updates.clone().update(cx, Updates::check));
    let mode = choice_menu(
        Button::new("mode").outline().small().disabled(is_off),
        "New versions",
        updates.mode(),
        UpdateMode::ALL.to_vec(),
        |mode| mode.title().into(),
        |mode, cx| Simbi::global(cx).updates.clone().update(cx, |updates, cx| updates.set_mode(mode, cx)),
    );
    let channel = choice_menu(
        Button::new("channel").outline().small().disabled(is_off),
        "Channel",
        updates.channel(),
        UpdateChannel::ALL.to_vec(),
        |channel| channel.title().into(),
        |channel, cx| Simbi::global(cx).updates.clone().update(cx, |updates, cx| updates.set_channel(channel, cx)),
    );
    let items = [
        Item::new(app_name(), check).description(updates.summary()),
        Item::new("New versions", mode).disabled(is_off),
        Item::new("Channel", channel)
            .description("Beta versions come earlier and may have rough edges.")
            .disabled(is_off),
    ];
    Group::new("Updates", items)
}

fn folder_control() -> impl IntoElement {
    let more = Button::new("more")
        .ghost()
        .small()
        .icon(Icon::new(IconName::Ellipsis))
        .accessibility_label("More")
        .opens_popup()
        .dropdown_menu(|menu, _, cx| folder_items(menu, cx));
    let change = Button::new("change").outline().small().label("Change…").on_click(|_, window, cx| {
        let current = Simbi::global(cx).home.root().to_owned();
        pick_folder(window, cx, move |picked, window, cx| {
            if picked != current {
                ask_to_relaunch(picked, window, cx);
            }
        });
    });
    h_flex().gap_1().child(more).child(change)
}

fn folder_items(menu: PopupMenu, cx: &App) -> PopupMenu {
    let Simbi { home, defaults, .. } = Simbi::global(cx).clone();
    let show = PopupMenuItem::new("Show in Finder").on_click(move |_, _, cx| cx.reveal_path(home.root()));
    let reset = PopupMenuItem::new("Go back to ~/Simbi…")
        .disabled(Home::custom_root(&defaults).is_none())
        .on_click(|_, window, cx| ask_to_relaunch(Home::default_root(), window, cx));
    menu.item(show).item(reset)
}

/// Recordings and everything else that is open stay with the folder they started in, so another
/// one takes a fresh start.
fn ask_to_relaunch(folder: PathBuf, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let folder = folder.clone();
        alert
            .title("Relaunch Simbi to switch the notes folder?")
            .description(format!("It will use {}. Your notes stay where they are.", abbreviated(&folder)))
            .confirm()
            .ok_text("Relaunch")
            .on_ok(move |_, window, cx| {
                switch_to(&folder, window, cx);
                true
            })
    });
}

fn switch_to(folder: &Path, window: &mut Window, cx: &mut App) {
    let relaunched = cx.app_path().and_then(|bundle| Ok(relaunch_after_quit(&bundle)?));
    match relaunched {
        Ok(()) => {
            Home::choose_root(folder, &Simbi::global(cx).defaults);
            cx.quit();
        }
        Err(error) => {
            tracing::error!("Simbi can't relaunch: {error:?}");
            window.open_alert_dialog(cx, |alert, _, _| {
                alert.title("Simbi can't relaunch").description("The notes folder stays as it is.")
            });
        }
    }
}
