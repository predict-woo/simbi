//! The menu a typed `/` opens, to insert or turn into another kind of block.

use fdl_core::{
    editor::core::{Core, Pos, Selection},
    model::{Block, BlockId, BlockKind, Table, TableCell},
};
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex},
    prelude::*,
    *,
};

use super::{Editor, movement::Direction};
use crate::actions::TurnInto;

/// An open menu. What is typed after the slash filters it.
pub(super) struct InsertMenu {
    block: BlockId,
    /// Where the slash is.
    slash: usize,
    choices: Vec<&'static Choice>,
    selected: usize,
}

struct Choice {
    label: &'static str,
    /// Other words a person might look for it by.
    keywords: &'static str,
    icon: IconName,
    insert: Insert,
}

#[derive(Clone, Copy)]
enum Insert {
    Turn(TurnInto),
    Table,
    Equation,
    Divider,
}

const CHOICES: &[Choice] = &[
    choice("Text", "paragraph plain", IconName::Type, Insert::Turn(TurnInto::Paragraph)),
    choice("Heading 1", "title h1", IconName::Heading1, Insert::Turn(TurnInto::Heading(1))),
    choice("Heading 2", "title h2", IconName::Heading2, Insert::Turn(TurnInto::Heading(2))),
    choice("Heading 3", "title h3", IconName::Heading3, Insert::Turn(TurnInto::Heading(3))),
    choice("Bullet list", "unordered", IconName::List, Insert::Turn(TurnInto::BulletList)),
    choice("Numbered list", "ordered", IconName::ListOrdered, Insert::Turn(TurnInto::NumberedList)),
    choice("Task list", "todo checkbox", IconName::ListTodo, Insert::Turn(TurnInto::TaskList)),
    choice("Quote", "blockquote", IconName::TextQuote, Insert::Turn(TurnInto::Quote)),
    choice("Code", "snippet block", IconName::Code, Insert::Turn(TurnInto::Code)),
    choice("Table", "grid rows columns", IconName::Table, Insert::Table),
    choice("Equation", "math latex formula", IconName::Sigma, Insert::Equation),
    choice("Divider", "line rule separator", IconName::Minus, Insert::Divider),
];

const fn choice(label: &'static str, keywords: &'static str, icon: IconName, insert: Insert) -> Choice {
    Choice { label, keywords, icon, insert }
}

fn matching(query: &str) -> Vec<&'static Choice> {
    let query = query.to_lowercase();
    let starts = |text: &str| text.to_lowercase().split(' ').any(|word| word.starts_with(&query));
    CHOICES
        .iter()
        .filter(|choice| {
            choice.label.to_lowercase().starts_with(&query) || starts(choice.label) || starts(choice.keywords)
        })
        .collect()
}

impl InsertMenu {
    pub fn step(&mut self, direction: Direction) {
        let count = self.choices.len().max(1);
        self.selected = match direction {
            Direction::Back => (self.selected + count - 1) % count,
            Direction::Forward => (self.selected + 1) % count,
        };
    }
}

impl Editor {
    /// Opens, filters or closes the menu after `typed` was typed.
    pub(super) fn update_insert_menu(&mut self, typed: &str) {
        let Pos { block, offset } = self.core.sel.head;
        // Code is literal, and a table's cell has no room for blocks.
        let takes_blocks =
            !matches!(self.core.kind_of(block), Some(BlockKind::Code { .. })) && !self.core.is_in_table(block);
        let slash = match &self.insert_menu {
            Some(menu) if menu.block == block => menu.slash,
            _ if typed == "/" && takes_blocks && self.core.sel.is_collapsed() => offset - 1,
            _ => {
                self.insert_menu = None;
                return;
            }
        };
        let text = self.text_of(block);
        let starts_word = text[..slash.min(text.len())].chars().next_back().is_none_or(char::is_whitespace);
        let query = text.get(slash..offset).and_then(|text| text.strip_prefix('/'));
        let choices = query.filter(|_| starts_word).map(matching).unwrap_or_default();
        self.insert_menu = (!choices.is_empty()).then_some(InsertMenu { block, slash, choices, selected: 0 });
    }

    /// Runs the selected choice. False if there is none to run.
    pub(super) fn accept_insert_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.insert_menu.take() else { return false };
        let Some(choice) = menu.choices.get(menu.selected) else { return false };
        let block = menu.block;
        let mut equation = None;
        self.edit(cx, |core| {
            let caret = core.sel.head.offset;
            core.replace_in_block(block, menu.slash..caret, "");
            core.sel = Selection::caret(Pos::new(block, menu.slash));
            match choice.insert {
                Insert::Turn(into) => core.turn_into(&[block], into.kind()),
                Insert::Table => insert_table(core, block),
                Insert::Equation => equation = core.insert_equation(""),
                Insert::Divider => insert_divider(core, block),
            }
        });
        if let Some(equation) = equation {
            self.edit_equation(equation, window, cx);
        }
        true
    }

    pub(super) fn render_insert_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.insert_menu.as_ref()?;
        let theme = cx.theme();
        let rows = menu.choices.iter().enumerate().map(|(i, choice)| {
            let selected = i == menu.selected;
            h_flex()
                .id(choice.label)
                .gap_2p5()
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .text_sm()
                .when(selected, |row| row.bg(theme.accent).text_color(theme.accent_foreground))
                .child(Icon::new(choice.icon).small().text_color(theme.muted_foreground))
                .child(choice.label)
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(menu) = this.insert_menu.as_mut().filter(|menu| menu.selected != i) {
                        menu.selected = i;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.accept_insert_menu(window, cx);
                    }),
                )
        });
        let list = v_flex().id("insert-menu").w(px(220.)).max_h(px(340.)).overflow_y_scroll().children(rows);
        Some(list.into_any_element())
    }
}

/// Puts a block in place of `block` if that is empty, otherwise below it.
fn insert_block(core: &mut Core, block: BlockId, kind: BlockKind) -> BlockId {
    let new = Block { kind, ..Block::text("") };
    let id = new.id;
    core.insert_after(block, new);
    if core.len_of(block) == 0 && core.block(block).is_some_and(|block| block.children.is_empty()) {
        core.delete_block(block);
    }
    id
}

fn insert_table(core: &mut Core, block: BlockId) {
    let row = || (0..3).map(|_| TableCell::empty()).collect::<Vec<_>>();
    let table = Table {
        markdown_widths: None,
        col_widths: vec![Table::DEFAULT_WIDTH; 3],
        header_rows: 1,
        header_col: false,
        caption: None,
        rows: vec![row(), row(), row()],
        nowrap: Vec::new(),
    };
    let table = insert_block(core, block, BlockKind::Table(table));
    core.caret_in_cell(table, 0, 0);
}

fn insert_divider(core: &mut Core, block: BlockId) {
    let divider = insert_block(core, block, BlockKind::Divider);
    let below = core.ensure_paragraph_after(divider);
    core.sel = Selection::caret(Pos::new(below, 0));
}

#[cfg(test)]
mod tests {
    use super::{CHOICES, matching};

    fn labels(query: &str) -> Vec<&'static str> {
        matching(query).into_iter().map(|choice| choice.label).collect()
    }

    #[test]
    fn the_menu_is_searched_by_name_and_by_keyword() {
        assert_eq!(labels("").len(), CHOICES.len());
        assert_eq!(labels("head"), ["Heading 1", "Heading 2", "Heading 3"]);
        assert_eq!(labels("heading 2"), ["Heading 2"]);
        assert_eq!(labels("todo"), ["Task list"]);
        assert!(labels("nothing like it").is_empty());
    }
}
