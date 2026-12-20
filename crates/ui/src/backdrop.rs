//! One native blur behind the window. The frame and photo browser share a
//! theme wash. Artwork, thumbnail pixels and colour previews have their own
//! solid backing so the desktop cannot change the colour of a photograph.
use gpui::{rgb, Rgba, Window};

#[derive(Default)]
pub struct WindowBackdrop {
    /// Fraction of the blurred desktop visible through the tinted grid.
    transmission: f32,
}

const TINT: f32 = 0.20;

impl WindowBackdrop {
    /// Call before laying out the workspace, after resolving the theme.
    pub fn sync(&mut self, _window: &Window, _show_chrome: bool, _opacity: u8) {
        #[cfg(target_os = "macos")]
        {
            use gpui::WindowBackgroundAppearance;
            use objc2_app_kit::NSWorkspace;
            let system = NSWorkspace::sharedWorkspace();
            let active = _opacity < 100
                && _show_chrome
                && !_window.is_fullscreen()
                && !system.accessibilityDisplayShouldReduceTransparency()
                && !system.accessibilityDisplayShouldIncreaseContrast()
                && host_view(_window).is_some_and(|view| view.window().is_some());
            if self.active() != active {
                // GPUI manages the native visual effect view as well as the
                // opacity of the Metal surface. A second material on top
                // would obscure the blur and make the window look solid.
                _window.set_background_appearance(if active {
                    WindowBackgroundAppearance::Blurred
                } else {
                    WindowBackgroundAppearance::Opaque
                });
            }
            self.transmission = if active {
                f32::from(100 - _opacity) / 100.
            } else {
                0.
            };
        }
    }

    pub fn active(&self) -> bool {
        self.transmission > 0.
    }

    /// Draw once at the window root. Limit the brightest and darkest
    /// possible backdrops to preserve contrast for secondary text.
    pub fn base(&self, color: u32) -> Rgba {
        let mut fill = rgb(color);
        if self.active() {
            // Shift the base towards black or white as transparency rises,
            // keeping text readable even against the opposite theme.
            let mut neutral = rgb(if fill.r > 0.5 { 0xffffff } else { 0 });
            neutral.a = (4. * self.transmission).min(1.);
            fill = fill.blend(neutral);
            // Compensate for the tint drawn above this layer so the slider
            // expresses the opacity of the finished background.
            fill.a = 1. - self.transmission / (1. - TINT);
        }
        fill
    }

    /// Gently distinguish regions without covering up the blurred desktop.
    pub fn tint(&self, color: u32) -> Rgba {
        let mut fill = rgb(color);
        if self.active() {
            fill.a = TINT;
        }
        fill
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn host_view(window: &Window) -> Option<&objc2_app_kit::NSView> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    MainThreadMarker::new()?;
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: the borrowed AppKit handle guarantees a live NSView during
    // this window borrow. All use, including destruction, is on the UI thread.
    Some(unsafe { &*handle.ns_view.cast::<NSView>().as_ptr() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_without_a_material_preserves_the_palette() {
        let frame = WindowBackdrop::default();
        for color in [0x1e1e1e, 0xe8e8e8, 0x2b2b2b] {
            assert_eq!(frame.base(color), rgb(color));
            assert_eq!(frame.tint(color), rgb(color));
        }
    }

    #[test]
    fn grid_keeps_desktop_colour_and_bounds_its_contrast() {
        let frame = WindowBackdrop { transmission: 0.17 };
        for (theme, grid) in [
            (&crate::theme::LIGHT, 0xffffff),
            (&crate::theme::DARK, 0x232323),
        ] {
            let composite = |desktop: u32| {
                rgb(desktop)
                    .blend(frame.base(theme.window_bg))
                    .blend(frame.tint(grid))
            };
            let on_black = composite(0);
            let on_white = composite(0xffffff);
            assert!((on_white.r - on_black.r - 0.17).abs() < 0.001);
            if grid == 0xffffff {
                assert!(on_black.r >= 0.80);
            } else {
                assert!(on_white.r <= 0.27);
            }
        }
    }
}
