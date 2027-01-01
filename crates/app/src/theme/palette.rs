//! The colors of every theme.
//!
//! They are chosen in OKLCH, where equal steps of lightness look equal. The steps are the same in
//! all themes, so text stands out from what it lies on equally well in each.

use gpui_kit::Hsla;
use gpui_kit::component::oklch;
use simbi_core::ColorTheme;

/// The colors everything else follows from.
pub struct Palette {
    pub is_dark: bool,
    /// The window itself: the sidebar and the transcript lie directly on it.
    pub desk: Hsla,
    /// What a note is written on.
    pub paper: Hsla,
    /// Menus, dialogs and other things above the paper.
    pub raised: Hsla,
    pub ink: Hsla,
    pub quiet_ink: Hsla,
    pub line: Hsla,
    /// Tints of the desk for rows and buttons, from resting to pressed.
    pub tint: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    /// The chosen one of several in a row. It stands out from `tint`.
    pub chosen: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_pressed: Hsla,
    pub on_accent: Hsla,
    pub selection: Hsla,
    pub red: Hsla,
    pub amber: Hsla,
    pub green: Hsla,
    pub blue: Hsla,
    pub on_status: Hsla,
}

/// What sets a theme apart.
struct Tones {
    /// The hue of the grays, and how much of it they carry. 1 is a trace.
    gray: (f32, f32),
    /// Lightness and chroma of the paper when it is light.
    paper: (f32, f32),
    /// Lightness, chroma and hue of the accent.
    accent_on_light: (f32, f32, f32),
    accent_on_dark: (f32, f32, f32),
    /// The chroma of what lies behind selected text.
    selection: f32,
}

impl Tones {
    fn of(theme: ColorTheme) -> Self {
        const WHITE: (f32, f32) = (0.995, 0.002);
        match theme {
            ColorTheme::Moss => Self {
                gray: (116., 1.),
                paper: WHITE,
                accent_on_light: (0.47, 0.09, 116.),
                accent_on_dark: (0.79, 0.14, 116.),
                selection: 0.13,
            },
            ColorTheme::Pine => Self {
                gray: (160., 1.),
                paper: WHITE,
                accent_on_light: (0.45, 0.09, 158.),
                accent_on_dark: (0.78, 0.125, 158.),
                selection: 0.1,
            },
            ColorTheme::Lagoon => Self {
                gray: (205., 1.),
                paper: WHITE,
                accent_on_light: (0.47, 0.08, 205.),
                accent_on_dark: (0.79, 0.1, 200.),
                selection: 0.09,
            },
            ColorTheme::Ocean => Self {
                gray: (250., 1.1),
                paper: WHITE,
                accent_on_light: (0.49, 0.14, 255.),
                accent_on_dark: (0.75, 0.115, 250.),
                selection: 0.1,
            },
            ColorTheme::Iris => Self {
                gray: (295., 1.1),
                paper: WHITE,
                accent_on_light: (0.49, 0.16, 292.),
                accent_on_dark: (0.76, 0.125, 295.),
                selection: 0.11,
            },
            ColorTheme::Rose => Self {
                gray: (355., 1.),
                paper: WHITE,
                accent_on_light: (0.52, 0.16, 358.),
                accent_on_dark: (0.78, 0.12, 358.),
                selection: 0.11,
            },
            ColorTheme::Sepia => Self {
                gray: (82., 1.9),
                paper: (0.982, 0.011),
                accent_on_light: (0.47, 0.085, 58.),
                accent_on_dark: (0.79, 0.1, 68.),
                selection: 0.1,
            },
            ColorTheme::Graphite => Self {
                gray: (260., 0.3),
                paper: (0.995, 0.0005),
                accent_on_light: (0.44, 0.045, 258.),
                accent_on_dark: (0.8, 0.04, 258.),
                selection: 0.045,
            },
        }
    }
}

impl Palette {
    pub fn new(theme: ColorTheme, is_dark: bool) -> Self {
        let tones = Tones::of(theme);
        if is_dark { Self::dark(&tones) } else { Self::light(&tones) }
    }

    fn light(tones: &Tones) -> Self {
        let Tones { gray: (hue, tinge), paper, accent_on_light: (lightness, chroma, accent), .. } = *tones;
        let gray = |lightness, chroma| oklch(lightness, chroma * tinge, hue);
        let below_paper = |step, chroma| gray(paper.0 - step, chroma);
        // These two are also the color of text, so they keep their distance too.
        let red = oklch(paper.0 - 0.405, 0.21, 27.);
        let amber = oklch(paper.0 - 0.42, 0.125, 65.);
        let paper = oklch(paper.0, paper.1, hue);
        Self {
            is_dark: false,
            desk: below_paper(0.038, 0.007),
            paper,
            raised: paper,
            ink: gray(0.25, 0.012),
            quiet_ink: gray(0.51, 0.016),
            line: below_paper(0.1, 0.009),
            tint: below_paper(0.065, 0.009),
            hover: below_paper(0.07, 0.011),
            pressed: below_paper(0.105, 0.014),
            chosen: paper,
            accent: oklch(lightness, chroma, accent),
            accent_hover: oklch(lightness - 0.04, chroma * 0.94, accent),
            accent_pressed: oklch(lightness - 0.08, chroma * 0.87, accent),
            on_accent: oklch(0.99, 0.01, accent),
            selection: oklch(0.8, tones.selection, accent).opacity(0.4),
            red,
            amber,
            green: oklch(0.58, 0.14, 148.),
            blue: oklch(0.55, 0.13, 250.),
            on_status: oklch(0.99, 0.005, hue),
        }
    }

    fn dark(tones: &Tones) -> Self {
        let Tones { gray: (hue, tinge), accent_on_dark: (lightness, chroma, accent), .. } = *tones;
        let gray = |lightness, chroma| oklch(lightness, chroma * tinge, hue);
        Self {
            is_dark: true,
            desk: gray(0.195, 0.006),
            paper: gray(0.232, 0.007),
            raised: gray(0.27, 0.008),
            ink: gray(0.93, 0.008),
            quiet_ink: gray(0.69, 0.014),
            line: gray(0.315, 0.009),
            tint: gray(0.275, 0.009),
            hover: gray(0.29, 0.011),
            pressed: gray(0.33, 0.014),
            chosen: gray(0.37, 0.014),
            accent: oklch(lightness, chroma, accent),
            accent_hover: oklch(lightness + 0.04, chroma, accent),
            accent_pressed: oklch(lightness - 0.05, chroma * 0.93, accent),
            on_accent: oklch(0.21, 0.03, accent),
            selection: oklch(0.7, tones.selection, accent).opacity(0.35),
            red: oklch(0.68, 0.19, 25.),
            amber: oklch(0.79, 0.13, 75.),
            green: oklch(0.74, 0.15, 148.),
            blue: oklch(0.72, 0.12, 250.),
            on_status: oklch(0.18, 0.01, hue),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, Rgba};
    use simbi_core::ColorTheme;

    use super::Palette;

    fn luminance(color: Hsla) -> f32 {
        let color = Rgba::from(color);
        let linear = |c: f32| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    /// The contrast ratio of the Web Content Accessibility Guidelines.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_reads_well_on_every_surface_of_every_theme() {
        for (theme, is_dark) in ColorTheme::ALL.into_iter().flat_map(|theme| [(theme, false), (theme, true)]) {
            let palette = Palette::new(theme, is_dark);
            for surface in [palette.desk, palette.paper, palette.raised] {
                for ink in [palette.ink, palette.quiet_ink, palette.accent] {
                    let ratio = contrast(ink, surface);
                    assert!(ratio >= 4.5, "{theme:?}, dark: {is_dark}: {ratio}");
                }
                for status in [palette.red, palette.amber] {
                    let ratio = contrast(status, surface);
                    assert!(ratio >= 3.9, "{theme:?}, dark: {is_dark}: {ratio}");
                }
            }
            assert!(contrast(palette.on_accent, palette.accent) >= 4.5);
            assert!(contrast(palette.ink, palette.paper.blend(palette.selection)) >= 7., "{theme:?} selected");
        }
    }
}
