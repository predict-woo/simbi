//! How the text editors behave.

use gpui_kit::assets::IconName;

use super::page::{Group, Item, Page};

pub fn page() -> Page {
    let checks = [
        Item::switch("Check spelling", |settings| &mut settings.spell_check_enabled)
            .description("Underlines words that may be misspelled. Right-click one for suggestions."),
        Item::switch("Check grammar", |settings| &mut settings.writing.grammar_check)
            .description("Underlines sentences that may be wrong."),
    ];
    let typing = [
        Item::switch("Markdown shortcuts", |settings| &mut settings.writing.markdown_shortcuts).description(
            "Typing #, -, > or ``` and a space makes a heading, list, quote or code block. **bold** and `code` take \
             their style.",
        ),
        Item::switch("Pair brackets and quotes", |settings| &mut settings.writing.auto_pair)
            .description("An opening one adds its closing one. With text selected, they go around it."),
        Item::switch("Smart punctuation", |settings| &mut settings.writing.smart_punctuation)
            .description("Straight quotes become curly, two hyphens a dash, and three dots an ellipsis."),
        Item::switch("Work out sums", |settings| &mut settings.writing.calculate)
            .description("Typing = after a sum adds its answer, as in 3.14*2.5+144^0.5="),
        Item::switch("Paste web addresses as links", |settings| &mut settings.writing.paste_url_as_link)
            .description("Pasted over selected words, an address makes them a link instead of replacing them."),
    ];
    let focus = [
        Item::switch("Typewriter mode", |settings| &mut settings.writing.typewriter)
            .description("Keeps the line you write in the middle of the page."),
        Item::switch("Paragraph focus", |settings| &mut settings.writing.paragraph_focus)
            .description("Fades everything but the paragraph you are in."),
        Item::switch("Smooth caret", |settings| &mut settings.writing.smooth_caret)
            .description("The caret glides to its next place."),
    ];
    let more = [
        Item::switch("Vim mode", |settings| &mut settings.writing.vim)
            .description("Normal, Insert and Visual modes in the text. Esc returns to Normal."),
        Item::switch("Pictures from the web", |settings| &mut settings.writing.remote_pictures)
            .description("Shows pictures that a note links to. Their websites can tell when you look at them."),
    ];
    let groups = vec![
        Group::new("Corrections", checks),
        Group::new("Typing", typing),
        Group::new("Focus", focus),
        Group::new("More", more),
    ];
    Page { title: "Writing", icon: IconName::PenLine, groups }
}
