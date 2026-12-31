//! Where the notes are.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{Icon, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::{App, ParentElement as _, Styled as _, Window};
use simbi_core::{Home, relaunch_after_quit};

use crate::app::Simbi;
use crate::ui::{abbreviated, pick_folder};

pub fn page(cx: &App) -> SettingPage {
    let folder = abbreviated(Simbi::global(cx).home.root());
    SettingPage::new("General").icon(IconName::Settings).group(
        SettingGroup::new().title("Notes folder").item(
            SettingItem::new(folder, folder_field()).description("Every note is a folder with plain files in it."),
        ),
    )
}

fn folder_field() -> SettingField<gpui_kit::SharedString> {
    SettingField::render(|_, _, _| {
        let more = Button::new("more")
            .ghost()
            .small()
            .icon(Icon::new(IconName::Ellipsis))
            .accessibility_label("More")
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
            .on_ok(move |_, _, cx| {
                switch_to(&folder, cx);
                true
            })
    });
}

fn switch_to(folder: &Path, cx: &mut App) {
    let relaunched = cx.app_path().and_then(|bundle| Ok(relaunch_after_quit(&bundle)?));
    match relaunched {
        Ok(()) => {
            Home::choose_root(folder, &Simbi::global(cx).defaults);
            cx.quit();
        }
        Err(error) => tracing::error!("Simbi can't relaunch: {error:?}"),
    }
}
