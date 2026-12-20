//! The chrome palette, which of its two themes is on, and the metrics
//! the chrome is laid out with: the desktop's, or the touch set.

/// The chrome colours for one theme. Everything that isn't document
/// content draws from here; the active set is swapped by [`set_light`].
pub struct Palette {
    /// The window shell behind the panels.
    pub window_bg: u32,
    /// The area surrounding the document canvas.
    pub canvas_bg: u32,
    pub panel_bg: u32,
    /// Recessed strips: the document tab bar, the curve editor well.
    pub deep_bg: u32,
    pub status_bg: u32,
    pub ruler_bg: u32,
    pub field_bg: u32,
    pub popup_bg: u32,
    /// Small inline controls: step buttons, the active tab, badges.
    pub control_bg: u32,
    pub button_bg: u32,
    pub button_hover: u32,
    /// Row hover inside menus, popups and panels.
    pub hover: u32,
    /// Hairlines inside a panel (separators, section borders).
    pub divider: u32,
    /// Borders around fields, popups and modals.
    pub edge: u32,
    /// The border between panels and the shell.
    pub panel_edge: u32,
    /// Grid lines drawn on `deep_bg` (curve editor).
    pub grid: u32,
    pub text: u32,
    pub text_dim: u32,
    pub text_faint: u32,
    /// Foreground for links on panel and window backgrounds.
    pub link: u32,
    pub accent: u32,
    pub accent_hover: u32,
    /// Text and icons drawn on top of `accent`.
    pub accent_text: u32,
    /// Selected rows that keep their own text colour (lists, tiles).
    pub selection_bg: u32,
    /// Something is wrong and the user has to act on it: a missing linked
    /// file, an overfull frame, a prepress error.
    ///
    /// Not the accent colour. A warning that looks like a selection is a
    /// warning that gets read as a highlight.
    pub warning: u32,
}

pub const DARK: Palette = Palette {
    window_bg: 0x1E1E1E,
    canvas_bg: 0x262626,
    panel_bg: 0x1A1A1A,
    deep_bg: 0x141414,
    status_bg: 0x161616,
    ruler_bg: 0x202020,
    field_bg: 0x0E0E0E,
    popup_bg: 0x242424,
    control_bg: 0x2A2A2A,
    button_bg: 0x333333,
    button_hover: 0x3E3E3E,
    hover: 0x2E2E2E,
    divider: 0x2A2A2A,
    edge: 0x3A3A3A,
    panel_edge: 0x111111,
    grid: 0x262626,
    text: 0xD8D8D8,
    text_dim: 0xB7B7B7,
    text_faint: 0x666666,
    link: 0x8AC5FF,
    accent: 0x3A6EA5,
    accent_hover: 0x3E739F,
    accent_text: 0xFFFFFF,
    selection_bg: 0x2F5B8C,
    // Amber, chosen to stay legible on the dark panel rather than to match
    // any other product's warning colour.
    warning: 0xE0A030,
};

pub const LIGHT: Palette = Palette {
    window_bg: 0xE8E8E8,
    canvas_bg: 0xB4B4B4,
    panel_bg: 0xF0F0F0,
    deep_bg: 0xE0E0E0,
    status_bg: 0xE4E4E4,
    ruler_bg: 0xE6E6E6,
    field_bg: 0xFFFFFF,
    popup_bg: 0xFAFAFA,
    control_bg: 0xD6D6D6,
    button_bg: 0xD0D0D0,
    button_hover: 0xC2C2C2,
    hover: 0xDCDCDC,
    divider: 0xD4D4D4,
    edge: 0xB8B8B8,
    panel_edge: 0xC4C4C4,
    grid: 0xC8C8C8,
    text: 0x1C1C1C,
    text_dim: 0x535353,
    text_faint: 0x9E9E9E,
    link: 0x20558E,
    accent: 0x3A6EA5,
    accent_hover: 0x2E5E95,
    accent_text: 0xFFFFFF,
    selection_bg: 0xB8D2EE,
    // Darkened for the light panel: the dark theme's amber is unreadable
    // against near-white.
    warning: 0x9A6400,
};

static LIGHT_THEME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Select the palette that [`palette`] returns. The application calls
/// this every frame, resolving the system appearance and any explicit
/// preference, so widgets built during that render (and canvas paint
/// callbacks after it) all agree.
pub fn set_light(light: bool) {
    LIGHT_THEME.store(light, std::sync::atomic::Ordering::Relaxed);
}

pub fn palette() -> &'static Palette {
    if is_light() {
        &LIGHT
    } else {
        &DARK
    }
}

/// Whether the light theme is active this frame, for chrome that keeps
/// its own palette (the gallery) but still follows the theme choice.
pub fn is_light() -> bool {
    LIGHT_THEME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the chrome is driven by fingers: iOS, iPadOS and Android.
/// Everything sized for a pointer grows to a 44pt target there, the
/// components that act on the press act on the finger lifting instead
/// (so a swipe that starts on one never fires it), and the menus that
/// open on hover are replaced by the platform's own (iOS) or open on a
/// tap as well (Android, which has no native menus).
pub const fn touch() -> bool {
    cfg!(any(target_os = "ios", target_os = "android"))
}

/// The chrome's dimensions, in points: the desktop's, or the touch set.
/// One table rather than `if touch()` at every call site, so the two
/// layouts can be read side by side.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    /// The window's base text size.
    pub text: f32,
    /// Text in panel rows, menu rows and tool names.
    pub row_text: f32,
    /// Secondary text: hints, panel titles, the status bar.
    pub small_text: f32,
    pub menu_bar_h: f32,
    pub menu_title_h: f32,
    pub menu_row_h: f32,
    pub menu_w: f32,
    pub options_bar_h: f32,
    pub tab_h: f32,
    pub tab_close: f32,
    pub tab_close_icon: f32,
    pub status_h: f32,
    pub toolbar_w: f32,
    pub tool_slot: f32,
    pub tool_icon: f32,
    pub panel_w: f32,
    pub layer_row_h: f32,
    pub history_row_h: f32,
    pub icon_button: f32,
    pub icon_button_icon: f32,
    pub slider_w: f32,
    pub slider_h: f32,
}

pub const DESKTOP_METRICS: Metrics = Metrics {
    text: 12.0,
    row_text: 12.0,
    small_text: 11.0,
    menu_bar_h: 28.0,
    menu_title_h: 22.0,
    menu_row_h: 24.0,
    menu_w: 230.0,
    options_bar_h: 32.0,
    tab_h: 26.0,
    tab_close: 16.0,
    tab_close_icon: 9.0,
    status_h: 24.0,
    toolbar_w: 40.0,
    tool_slot: 30.0,
    tool_icon: 16.0,
    panel_w: 260.0,
    layer_row_h: 34.0,
    history_row_h: 19.0,
    icon_button: 22.0,
    icon_button_icon: 14.0,
    slider_w: 72.0,
    slider_h: 12.0,
};

/// Apple's 44pt minimum target, larger type, and a wider panel column
/// to carry both.
pub const TOUCH_METRICS: Metrics = Metrics {
    text: 14.0,
    row_text: 15.0,
    small_text: 13.0,
    menu_bar_h: 44.0,
    menu_title_h: 36.0,
    menu_row_h: 44.0,
    menu_w: 280.0,
    options_bar_h: 48.0,
    // A 44pt close target plus the strip's bottom border.
    tab_h: 45.0,
    tab_close: 44.0,
    tab_close_icon: 18.0,
    status_h: 30.0,
    toolbar_w: 56.0,
    tool_slot: 44.0,
    tool_icon: 22.0,
    panel_w: 320.0,
    layer_row_h: 48.0,
    history_row_h: 36.0,
    icon_button: 36.0,
    icon_button_icon: 18.0,
    slider_w: 120.0,
    slider_h: 22.0,
};

pub fn metrics() -> Metrics {
    if touch() {
        TOUCH_METRICS
    } else {
        DESKTOP_METRICS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: u32) -> f64 {
        let channel = |c: u32| {
            let value = f64::from(c & 255) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb >> 16) + 0.7152 * channel(rgb >> 8) + 0.0722 * channel(rgb)
    }

    #[test]
    fn small_panel_text_remains_legible_on_solid_and_tinted_backgrounds() {
        for (theme, tint) in [(&DARK, 0x464646), (&LIGHT, 0xd4d4d4)] {
            for bg in [theme.panel_bg, theme.status_bg, theme.window_bg, tint] {
                for fg in [theme.text, theme.text_dim, theme.link] {
                    let (a, b) = (luminance(fg), luminance(bg));
                    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(ratio >= 4.5, "contrast of {fg:06x} on {bg:06x} is {ratio}");
                }
            }
        }
    }
}
