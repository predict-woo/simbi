use gpui_kit::TestAppContext;

use super::*;
use crate::testing::TestApp;

#[test]
fn the_group_at_the_top_is_marked_and_at_the_end_the_chosen_or_last_one() {
    assert_eq!(group_at(0, false, 3, None), 0);
    assert_eq!(group_at(1, false, 3, Some(2)), 1, "the user scrolled away from it");
    assert_eq!(group_at(0, true, 3, Some(1)), 1);
    assert_eq!(group_at(1, true, 3, Some(0)), 2);
    assert_eq!(group_at(0, true, 3, None), 2);
}

#[gpui_kit::test]
fn a_group_is_marked_when_it_is_chosen_and_until_the_user_scrolls(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let window = cx.open_window(size(px(620.), px(300.)), |_, cx| SettingsWindow::new(cx));
    app.settle(cx);
    let go_to = |page, group, cx: &mut TestAppContext| {
        window.update(cx, |settings, _, cx| settings.go_to(Place { page, group }, cx)).unwrap();
        app.settle(cx);
        // Scrolling there must not count as the user's.
        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        app.settle(cx);
        window.read_with(cx, |settings, _| settings.place).unwrap()
    };
    for group in [Some(1), Some(2), Some(0), None] {
        assert_eq!(go_to(2, group, cx), Place { page: 2, group });
    }
    assert_eq!(go_to(0, Some(2), cx), Place { page: 0, group: Some(2) });

    window
        .update(cx, |settings, _, cx| {
            settings.scroll.set_offset(point(px(0.), px(-1.)));
            cx.notify();
        })
        .unwrap();
    app.settle(cx);
    assert_eq!(window.read_with(cx, |settings, _| settings.place.group).unwrap(), Some(0));
}
