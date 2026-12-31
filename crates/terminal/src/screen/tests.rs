use gpui_kit::{Hsla, rgb};
use libghostty_vt::style::Underline;

use super::*;

fn screen(columns: u16, rows: u16) -> Screen {
    let size = GridSize { columns, rows, cell_width: 10, cell_height: 20 };
    Screen::new(size, &TerminalColors::dark()).unwrap()
}

fn screen_showing(output: &str) -> Screen {
    let mut screen = screen(20, 4);
    screen.feed(output.as_bytes());
    screen
}

/// The middle of a cell.
fn pointer(column: u16, row: u16) -> PointerPosition {
    let middle = |cell: u16, length: f64| (f64::from(cell) + 0.5) * length;
    PointerPosition { x: middle(column, 10.), y: middle(row, 20.), cell: CellPosition { column, row } }
}

fn replies(screen: &mut Screen, question: &str) -> String {
    screen.feed(question.as_bytes());
    String::from_utf8(screen.take_effects().replies).unwrap()
}

#[test]
fn output_shows_up_where_the_program_puts_it() {
    let mut screen = screen_showing("one\r\ntwo\x1b[4;3Hlast");
    assert_eq!(screen.frame().text(), "one\ntwo\n\n  last");
    let cursor = screen.frame().cursor.unwrap();
    assert_eq!((cursor.column, cursor.row, cursor.shape), (6, 3, CursorShape::Block));
}

#[test]
fn colors_and_styles_come_with_the_cells() {
    let mut screen = screen_showing("\x1b[1;3;31ma\x1b[0;4:3;58:2::1:2:3mb\x1b[0;7mc\x1b[0;38;2;9;8;7md\x1b[0;9;2me");
    let cells = screen.frame().rows[0].cells.clone();
    let color = |hex| Hsla::from(rgb(hex));
    let dark = TerminalColors::dark();
    assert!(cells[0].bold && cells[0].italic);
    assert_eq!(cells[0].foreground, dark.ansi[1].into());
    assert_eq!((cells[1].underline, cells[1].underline_color), (Underline::Curly, color(0x010203)));
    assert_eq!((cells[2].foreground, cells[2].background), (dark.background.into(), Some(dark.foreground.into())));
    assert_eq!(cells[3].foreground, color(0x090807));
    assert!(cells[4].strikethrough && cells[4].foreground.a < 1.);
}

#[test]
fn wide_characters_cover_two_columns_and_clusters_stay_whole() {
    let mut screen = screen_showing("日e\u{301}👩‍👩‍👧🇰🇷x");
    let cells = &screen.frame().rows[0].cells;
    let texts: Vec<(&str, Span)> = cells[..8].iter().map(|cell| (cell.text.as_ref(), cell.span)).collect();
    let expected = [
        ("日", Span::Two),
        ("", Span::Covered),
        ("e\u{301}", Span::One),
        ("👩‍👩‍👧", Span::Two),
        ("", Span::Covered),
        ("🇰🇷", Span::Two),
        ("", Span::Covered),
        ("x", Span::One),
    ];
    assert_eq!(texts, expected);
}

#[test]
fn new_colors_apply_to_text_that_is_already_there() {
    let mut screen = screen_showing("a\x1b[31mb");
    screen.frame();
    let light = TerminalColors::light();
    screen.set_colors(&light);
    let frame = screen.frame();
    assert_eq!(frame.background, light.background.into());
    assert_eq!(frame.rows[0].cells[0].foreground, light.foreground.into());
    assert_eq!(frame.rows[0].cells[1].foreground, light.ansi[1].into());
}

#[test]
fn a_program_is_told_about_a_change_of_appearance_only_if_it_asked() {
    let mut screen = screen(20, 4);
    assert_eq!(screen.set_colors(&TerminalColors::light()), b"");
    screen.feed(b"\x1b[?2031h");
    assert_eq!(screen.set_colors(&TerminalColors::dark()), b"\x1b[?997;1n");
    assert_eq!(screen.set_colors(&TerminalColors::dark()), b"", "nothing changed");
}

#[test]
fn questions_about_the_terminal_are_answered() {
    let mut screen = screen(20, 4);
    assert_eq!(replies(&mut screen, "\x1b[c"), "\x1b[?62;22c");
    assert_eq!(replies(&mut screen, "\x1b[?u"), "\x1b[?0u");
    assert_eq!(replies(&mut screen, "\x1b[6n"), "\x1b[1;1R");
    assert_eq!(replies(&mut screen, "\x1b[18t"), "\x1b[8;4;20t");
    assert_eq!(replies(&mut screen, "\x1b[14t"), "\x1b[4;80;200t");
    assert_eq!(replies(&mut screen, "\x1b[?996n"), "\x1b[?997;1n");
    assert!(replies(&mut screen, "\x1b[>q").contains("simbi-terminal"));
    let background = replies(&mut screen, "\x1b]11;?\x1b\\");
    assert!(background.starts_with("\x1b]11;rgb:0d0d/1111/1717"), "{background:?}");
}

#[test]
fn titles_bells_and_copies_are_handed_on_once() {
    let mut screen = screen_showing("\x1b]2;the title\x07\x07\x1b]52;c;aGVsbG8=\x07");
    let effects = screen.take_effects();
    assert_eq!(effects.title.as_deref(), Some("the title"));
    assert!(effects.bell);
    assert_eq!(effects.clipboard.as_deref(), Some("hello"));
    assert_eq!(screen.take_effects(), Effects::default());
}

#[test]
fn an_unfinished_update_keeps_the_last_finished_frame() {
    let mut screen = screen_showing("before");
    screen.frame();
    screen.feed(b"\x1b[?2026h\x1b[2J\x1b[Hhalf");
    assert!(screen.is_updating());
    assert_eq!(screen.frame().text(), "before");
    screen.feed(b" done\x1b[?2026l");
    assert_eq!(screen.frame().text(), "half done");
}

#[test]
fn an_update_that_never_ends_can_be_ended() {
    let mut screen = screen_showing("before");
    screen.frame();
    screen.feed(b"\x1b[?2026h\rstuck!");
    screen.end_update();
    assert_eq!(screen.frame().text(), "stuck!");
}

#[test]
fn pastes_are_bracketed_for_programs_that_ask() {
    let mut screen = screen(20, 4);
    assert_eq!(screen.encode_paste("a\nb"), b"a\rb");
    screen.feed(b"\x1b[?2004h");
    assert_eq!(screen.encode_paste("a\nb"), b"\x1b[200~a\nb\x1b[201~");
}

#[test]
fn focus_is_reported_to_programs_that_ask() {
    let mut screen = screen(20, 4);
    assert_eq!(screen.encode_focus(true), b"");
    screen.feed(b"\x1b[?1004h");
    assert_eq!(screen.encode_focus(true), b"\x1b[I");
    assert_eq!(screen.encode_focus(false), b"\x1b[O");
}

#[test]
fn dragging_selects_what_it_covers() {
    let mut screen = screen_showing("hello world");
    screen.press(pointer(0, 0), 1);
    // A character is selected once the pointer is past most of it.
    let end = PointerPosition { x: 48., ..pointer(4, 0) };
    screen.drag(end, false);
    screen.release(end);
    assert_eq!(screen.selected_text().as_deref(), Some("hello"));
    assert_eq!(screen.frame().rows[0].selected, 0..5);
    screen.press(pointer(8, 0), 1);
    assert_eq!(screen.selected_text(), None, "a plain click selects nothing");
}

#[test]
fn double_and_triple_clicks_select_words_and_lines() {
    let mut screen = screen_showing("hello world\r\nmore");
    screen.press(pointer(8, 0), 1);
    screen.press(pointer(8, 0), 2);
    assert_eq!(screen.selected_text().as_deref(), Some("world"));
    screen.press(pointer(8, 0), 3);
    assert_eq!(screen.selected_text().as_deref(), Some("hello world"));
    screen.press(pointer(1, 0), 1);
    assert_eq!(screen.selected_text(), None, "the next click starts over");
}

#[test]
fn a_selection_over_a_wrapped_line_copies_as_one_line() {
    let mut screen = screen_showing("0123456789012345678901234\r\nnext");
    screen.select_all();
    assert_eq!(screen.selected_text().as_deref(), Some("0123456789012345678901234\nnext"));
    screen.clear_selection();
    assert_eq!(screen.selected_text(), None);
}

#[test]
fn the_scrollback_can_be_scrolled_and_keeps_its_rows() {
    let mut screen = screen(20, 4);
    assert!(screen.scroll_position().is_none());
    for line in 0..12_000 {
        screen.feed(format!("line {line}\r\n").as_bytes());
    }
    let position = screen.scroll_position().unwrap();
    assert_eq!((position.total, position.offset), (12_001, 11_997));
    screen.scroll(1);
    assert_eq!(screen.frame().text(), "line 11996\nline 11997\nline 11998\nline 11999");
    assert_eq!(screen.scroll_position().unwrap().offset, position.offset - 1);
    screen.scroll_to_bottom();
    assert_eq!(screen.frame().text(), "line 11997\nline 11998\nline 11999");
}

#[test]
fn resizing_wraps_lines_anew_and_ends_an_update() {
    let mut screen = screen_showing("0123456789\x1b[?2026h");
    screen.resize(GridSize { columns: 5, rows: 4, ..screen.size() });
    assert_eq!(screen.frame().text(), "01234\n56789");
    assert_eq!(replies(&mut screen, "\x1b[18t"), "\x1b[8;4;5t");
}

#[test]
fn full_screen_programs_scroll_with_the_arrow_keys() {
    let mut screen = screen(20, 4);
    assert!(!screen.scrolls_with_arrow_keys());
    screen.feed(b"\x1b[?1049h");
    assert!(screen.scrolls_with_arrow_keys());
}
