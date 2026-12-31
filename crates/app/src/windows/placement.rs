//! Where the main window was, for the next launch.

use gpui_kit::{App, Bounds, Pixels, Size, Window, WindowBounds, point, px, size};
use simbi_core::Defaults;

const KEY: &str = "SimbiMainWindow";

/// Where the window was last, if that is still on the screen.
pub fn load(defaults: &Defaults, min_size: Size<Pixels>, cx: &App) -> Option<Bounds<Pixels>> {
    let bounds = parse(&defaults.string(KEY)?)?;
    let screen = cx.primary_display()?.bounds();
    let is_large_enough = bounds.size.width >= min_size.width && bounds.size.height >= min_size.height;
    let is_visible = screen.contains(&bounds.origin) && screen.contains(&bounds.bottom_right());
    (is_large_enough && is_visible).then_some(bounds)
}

pub fn save(defaults: &Defaults, window: &Window) {
    // A window that fills the screen goes back to its own size later, which is worth more.
    if let WindowBounds::Windowed(bounds) = window.window_bounds() {
        defaults.set_string(KEY, &print(bounds));
    }
}

fn print(Bounds { origin, size }: Bounds<Pixels>) -> String {
    [origin.x, origin.y, size.width, size.height].map(|length| f32::from(length).to_string()).join(" ")
}

fn parse(text: &str) -> Option<Bounds<Pixels>> {
    let numbers: Vec<f32> = text.split(' ').map(|number| number.parse().ok()).collect::<Option<_>>()?;
    let [x, y, width, height] = numbers.try_into().ok()?;
    Some(Bounds::new(point(px(x), px(y)), size(px(width), px(height))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_survives_a_launch() {
        let bounds = Bounds::new(point(px(12.5), px(40.)), size(px(1180.), px(760.)));
        assert_eq!(parse(&print(bounds)), Some(bounds));
        assert_eq!(parse("1 2 3"), None);
        assert_eq!(parse("a b c d"), None);
    }
}
