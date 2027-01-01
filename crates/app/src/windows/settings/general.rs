//! Where the notes are, and new versions.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::{App, ParentElement as _, Styled as _, Window};
use simbi_core::updates::{UpdateChannel, UpdateMode};
use simbi_core::{Home, relaunch_after_quit};

use super::switch;
use crate::app::Simbi;
use crate::ui::{OpensPopup as _, abbreviated, choice_menu, pick_folder};
use crate::updates::{Updates, app_name};

pub fn page(cx: &App) -> SettingPage {
    let folder = abbreviated(Simbi::global(cx).home.root());
    let folder = SettingItem::new(folder, folder_field()).description("Every note is a folder with plain files in it.");
    SettingPage::new("General")
        .icon(IconName::Settings)
        .group(SettingGroup::new().title("Notes folder").item(folder))
        .group(menu_bar())
        .group(updates(cx))
}

fn menu_bar() -> SettingGroup {
    let stay = SettingItem::new("Stay in the menu bar", switch(|settings| &mut settings.stays_in_menu_bar))
        .description("Simbi keeps running there after you close its last window. Press ⌘Q to quit.");
    SettingGroup::new().title("Background").item(stay)
}

fn updates(cx: &App) -> SettingGroup {
    let updates = Simbi::global(cx).updates.read(cx);
    let is_off = !updates.is_supported();
    let check = SettingField::render(move |_, _, cx| {
        let updates = Simbi::global(cx).updates.clone();
        Button::new("check-for-updates")
            .outline()
            .small()
            .label("Check now")
            .disabled(is_off)
            .on_click(move |_, _, cx| updates.update(cx, Updates::check))
    });
    let version = SettingItem::new(app_name(), check).description(updates.summary());
    let mode = SettingField::render(move |_, _, cx| {
        let button = Button::new("mode").outline().small().disabled(is_off);
        let chosen = Simbi::global(cx).updates.read(cx).mode();
        choice_menu(
            button,
            "New versions",
            chosen,
            UpdateMode::ALL.to_vec(),
            |mode| mode.title().into(),
            |mode, cx| {
                Simbi::global(cx).updates.clone().update(cx, |updates, cx| updates.set_mode(mode, cx));
            },
        )
    });
    let channel = SettingField::render(move |_, _, cx| {
        let button = Button::new("channel").outline().small().disabled(is_off);
        let chosen = Simbi::global(cx).updates.read(cx).channel();
        choice_menu(
            button,
            "Channel",
            chosen,
            UpdateChannel::ALL.to_vec(),
            |channel| channel.title().into(),
            |channel, cx| {
                Simbi::global(cx).updates.clone().update(cx, |updates, cx| updates.set_channel(channel, cx));
            },
        )
    });
    SettingGroup::new().title("Updates").items([
        version,
        SettingItem::new("New versions", mode).disabled(is_off),
        SettingItem::new("Channel", channel)
            .description("Beta versions come earlier and may have rough edges.")
            .disabled(is_off),
    ])
}

fn folder_field() -> SettingField<gpui_kit::SharedString> {
    SettingField::render(|_, _, _| {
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
    })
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
