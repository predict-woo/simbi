//! What Codex does for notes, with which models, and what it is told.

use gpui_kit::App;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::{ParentElement as _, Styled as _, Window};
use simbi_core::{AgentRole, Instructions, write_atomically};

use super::page::{Group, Item, Page};
use crate::app::Simbi;
use crate::settings::{ModelPicker, change};
use crate::ui::OpensPopup as _;
use crate::windows::{ShownText, show_text};

pub fn page(cx: &App) -> Page {
    let has_models = Simbi::global(cx).codex.read(cx).models().is_none_or(|models| !models.is_empty());
    let trouble = (!has_models).then_some("Codex doesn't say which models it has. Is ChatGPT installed and signed in?");
    let groups = vec![
        features(),
        Group::new("Models", AgentRole::ALL.map(|role| model_item(role, cx))).description(trouble),
        Group::new("Instructions", Instructions::ALL.map(instructions_item)),
    ];
    Page { title: "Codex", icon: IconName::Sparkles, groups }
}

fn features() -> Group {
    let items = [
        Item::switch("Write AI notes", |settings| &mut settings.ai_notes_enabled)
            .description("A summary made from the transcript and your own notes."),
        Item::switch("Suggest a title", |settings| &mut settings.note_title_enabled)
            .description("Only for notes that you haven't named."),
        Item::switch("Correct the transcript", |settings| &mut settings.transcript_fixer_enabled)
            .description("Fixes names and misheard words, already while you record."),
    ];
    Group::new("After a recording", items)
}

fn model_item(role: AgentRole, cx: &App) -> Item {
    let Simbi { settings, codex, .. } = Simbi::global(cx);
    let choice = settings.read(cx).current().models[role].clone();
    let models = codex.read(cx).models().unwrap_or_default();
    let picker = ModelPicker::new(role, choice, models, move |choice, cx| {
        change(cx, |settings| settings.models[role] = choice.clone());
    });
    Item::new(role.title(), picker)
}

fn instructions_item(instructions: Instructions) -> Item {
    let more = Button::new(("more", instructions as usize))
        .ghost()
        .small()
        .icon(Icon::new(IconName::Ellipsis))
        .accessibility_label(format!("More for {}", instructions.title()))
        .opens_popup()
        .dropdown_menu(move |menu, _, _| {
            menu.item(PopupMenuItem::new("Reveal in Finder").on_click(move |_, _, cx| {
                restore_missing(instructions, cx);
                cx.reveal_path(&instructions.path(&Simbi::global(cx).home));
            }))
            .item(PopupMenuItem::new("Reset…").on_click(move |_, window, cx| ask_to_reset(instructions, window, cx)))
        });
    let edit = Button::new(("edit", instructions as usize))
        .outline()
        .small()
        .label("Edit")
        .accessibility_label(format!("Edit {}", instructions.title()))
        .on_click(move |_, _, cx| edit_instructions(instructions, cx));
    Item::new(instructions.title(), h_flex().gap_1().child(more).child(edit))
}

fn edit_instructions(instructions: Instructions, cx: &mut App) {
    restore_missing(instructions, cx);
    let variables: Vec<_> = instructions.variables().iter().map(|name| format!("{{{{ {name} }}}}")).collect();
    let hint = if variables.is_empty() {
        "Simbi fills nothing in here.".into()
    } else {
        format!("Simbi fills in {}.", variables.join(", "))
    };
    let text = ShownText {
        path: instructions.path(&Simbi::global(cx).home),
        title: format!("Instructions: {}", instructions.title()).into(),
        hint: Some(hint.into()),
    };
    show_text(text, cx);
}

/// Someone who deletes the file wants the default back.
fn restore_missing(instructions: Instructions, cx: &App) {
    if !instructions.path(&Simbi::global(cx).home).exists() {
        write_default(instructions, cx);
    }
}

/// An open editor follows the file.
fn write_default(instructions: Instructions, cx: &App) {
    let path = instructions.path(&Simbi::global(cx).home);
    if let Err(error) = write_atomically(&path, instructions.default_text()) {
        tracing::error!("writing {} failed: {error}", path.display());
    }
}

fn ask_to_reset(instructions: Instructions, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(format!("Reset the instructions for {}?", instructions.title()))
            .description(format!("What you wrote in {} is lost.", instructions.file_name()))
            .confirm()
            .ok_text("Reset")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                write_default(instructions, cx);
                true
            })
    });
}
