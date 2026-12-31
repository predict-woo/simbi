//! Where the main window was, for the next launch.

use std::rc::Rc;

use gpui_kit::{App, Bounds, DisplayId, Pixels, PlatformDisplay, Size, Window, WindowBounds, point, px, size};
use simbi_core::Defaults;

const KEY: &str = "SimbiMainWindow";

/// A place for a window, on one of the displays.
pub struct Place {
    pub display: DisplayId,
    /// Counted from the display's corner.
    pub bounds: Bounds<Pixels>,
}

/// Where the window was last, if that is still on a screen.
pub fn load(defaults: &Defaults, min_size: Size<Pixels>, cx: &App) -> Option<Place> {
    let stored = defaults.string(KEY)?;
    let (bounds, id) = parse(&stored)?;
    let display = cx.displays().into_iter().find(|display| name(display).as_deref() == Some(id))?;
    let screen = display.bounds();
    let is_large_enough = bounds.size.width >= min_size.width && bounds.size.height >= min_size.height;
    let is_visible = screen.contains(&bounds.origin) && screen.contains(&bounds.bottom_right());
    (is_large_enough && is_visible).then_some(Place { display: display.id(), bounds })
}

pub fn save(defaults: &Defaults, window: &Window, cx: &App) {
    // A window that fills the screen goes back to its own size later, which is worth more.
    if let WindowBounds::Windowed(bounds) = window.window_bounds()
        && let Some(display) = window.display(cx).as_ref().and_then(name)
    {
        defaults.set_string(KEY, &print(bounds, &display));
    }
}

/// Stays the same when the display is unplugged and comes back.
fn name(display: &Rc<dyn PlatformDisplay>) -> Option<String> {
    Some(display.uuid().ok()?.to_string())
}

fn print(Bounds { origin, size }: Bounds<Pixels>, display: &str) -> String {
    let [x, y, width, height] = [origin.x, origin.y, size.width, size.height].map(f32::from);
    format!("{x} {y} {width} {height} {display}")
}

fn parse(text: &str) -> Option<(Bounds<Pixels>, &str)> {
    let mut parts = text.splitn(5, ' ');
    let mut number = || parts.next()?.parse().ok().map(px);
    let bounds = Bounds::new(point(number()?, number()?), size(number()?, number()?));
    Some((bounds, parts.next()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_survives_a_launch() {
        let bounds = Bounds::new(point(px(12.5), px(40.)), size(px(1180.), px(760.)));
        assert_eq!(parse(&print(bounds, "display")), Some((bounds, "display")));
        assert_eq!(parse("1 2 3"), None);
        assert_eq!(parse("a b c d e"), None);
    }
}
