//! What is on the paper while no note is open.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, FontWeight, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, rems, text,
};
use simbi_codex::SetupState;
use simbi_core::tree::NodeKind;
use simbi_core::{FileName, Home};

use crate::app::{Foundation, Simbi};
use crate::menus::NewNote;
use crate::ui::abbreviated;
use crate::windows::TAGLINE;

pub fn render(cx: &App) -> AnyElement {
    let library = Simbi::global(cx).library.read(cx);
    let wants_welcome = Foundation::global(cx).flags.preview.as_ref().is_some_and(|preview| preview.welcome);
    if library.is_unavailable() {
        unavailable(library.home(), cx)
    } else if let Some(node) = library.open_node().filter(|node| matches!(node.kind, NodeKind::File)) {
        loose_file(&node.path, cx)
    } else if wants_welcome || !library.tree().contains_note() {
        welcome(cx)
    } else {
        page(IconName::NotebookPen, "No note is open", "Pick one on the left, or press ⌘N for a new one.", cx)
            .into_any_element()
    }
}

/// An icon, a title and a sentence in the middle of the paper.
fn page(icon: IconName, title: impl Into<SharedString>, text: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_1()
        .px_6()
        .text_center()
        .child(div().pb_2().child(Icon::new(icon).large().text_color(theme.muted_foreground)))
        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(text!(title)))
        .child(div().max_w(rems(26.)).text_sm().text_color(theme.muted_foreground).child(text!(text)))
}

fn welcome(cx: &App) -> AnyElement {
    let codex = Simbi::global(cx).codex.clone();
    let setup = codex.read(cx).setup();
    let new_note = Button::new("first-note")
        .label("Create your first note")
        .on_click(|_, window, cx| window.dispatch_action(Box::new(NewNote), cx));
    let (hint, label) = match setup {
        SetupState::Connected => {
            let page = page(IconName::AudioLines, "Welcome to Simbi", TAGLINE, cx);
            return page.child(div().pt_4().child(new_note.primary())).into_any_element();
        }
        SetupState::NotInstalled => ("Simbi uses the ChatGPT app to transcribe and to think.", "Get ChatGPT"),
        SetupState::SignedOut => ("Sign in to the ChatGPT app, and Simbi connects by itself.", "Open ChatGPT"),
    };
    let connect =
        Button::new("connect").primary().label(label).on_click(move |_, _, cx| codex.read(cx).continue_setup(cx));
    page(IconName::AudioLines, "Welcome to Simbi", TAGLINE, cx)
        .child(div().pt_4().text_sm().child(text!(hint)))
        .child(h_flex().pt_2().gap_2().child(connect).child(new_note.outline()))
        .into_any_element()
}

fn unavailable(home: &Home, cx: &App) -> AnyElement {
    let text = format!("Simbi can't open {}. Is its disk connected?", abbreviated(home.root()));
    let retry = Button::new("retry").outline().label("Try again").on_click(|_, _, cx| {
        Simbi::global(cx).clone().open_home(cx);
    });
    page(IconName::FolderX, "The notes folder isn't there", text, cx)
        .child(div().pt_4().child(retry))
        .into_any_element()
}

/// A file in the notes folder that belongs to no note. Simbi only shows that it is there.
fn loose_file(path: &Path, cx: &App) -> AnyElement {
    let button = |id: &'static str, label: &'static str, action: fn(&App, &Path)| {
        let path = path.to_owned();
        Button::new(id).label(label).on_click(move |_, _, cx| action(cx, &path))
    };
    page(IconName::File, FileName::of(path).as_str().to_owned(), "This file isn't part of a note.", cx)
        .child(
            h_flex()
                .pt_4()
                .gap_2()
                .child(button("open", "Open", |cx, path| cx.open_with_system(path)).outline())
                .child(button("reveal", "Reveal in Finder", |cx, path| cx.reveal_path(path)).ghost()),
        )
        .into_any_element()
}
