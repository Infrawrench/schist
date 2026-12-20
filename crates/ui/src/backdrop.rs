//! A single background material underneath the workspace. Only the window
//! frame and explicitly tinted controls reveal it. Documents, colour previews,
//! the neutral canvas surround and the photo browser keep their solid fills.
use gpui::{rgb, Rgba, Window};

#[derive(Default)]
pub struct WindowBackdrop {
    #[cfg(target_os = "macos")]
    material: Option<mac::Material>,
}

impl WindowBackdrop {
    /// Call before laying out the workspace, after resolving the theme.
    pub fn sync(&mut self, _window: &Window, _show_chrome: bool) {
        #[cfg(target_os = "macos")]
        mac::sync(&mut self.material, _window, _show_chrome);
    }

    pub fn active(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.material.is_some();
        #[cfg(not(target_os = "macos"))]
        false
    }

    /// Background under the window's controls, or the solid theme colour
    /// when there's no native effect behind the drawing surface.
    pub fn base(&self, color: u32) -> Rgba {
        if self.active() {
            gpui::rgba(0)
        } else {
            rgb(color)
        }
    }

    pub fn tint(&self, color: u32) -> Rgba {
        let mut fill = rgb(color);
        if self.active() {
            fill.a = 0.36;
        }
        fill
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use gpui::WindowBackgroundAppearance;
    use objc2::{rc::Retained, MainThreadOnly};
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSAutoresizingMaskOptions, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
        NSVisualEffectView, NSWindowOrderingMode, NSWorkspace,
    };

    pub(super) struct Material {
        view: Retained<NSVisualEffectView>,
        light: bool,
    }

    impl Drop for Material {
        fn drop(&mut self) {
            self.view.removeFromSuperview();
        }
    }

    pub(super) fn sync(material: &mut Option<Material>, window: &Window, chrome: bool) {
        let system = NSWorkspace::sharedWorkspace();
        if !chrome
            || window.is_fullscreen()
            || system.accessibilityDisplayShouldReduceTransparency()
            || system.accessibilityDisplayShouldIncreaseContrast()
        {
            if material.take().is_some() {
                window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            }
            return;
        }

        let light = crate::is_light();
        let effect = match material {
            Some(effect) if effect.light == light => return,
            Some(effect) => effect,
            None => {
                let Some(host) = super::host_view(window) else {
                    return;
                };
                let Some(content) = host.window().and_then(|w| w.contentView()) else {
                    return;
                };
                let view = NSVisualEffectView::initWithFrame(
                    NSVisualEffectView::alloc(host.mtm()),
                    content.bounds(),
                );
                view.setMaterial(NSVisualEffectMaterial::Sidebar);
                view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
                view.setAutoresizingMask(
                    NSAutoresizingMaskOptions::ViewWidthSizable
                        | NSAutoresizingMaskOptions::ViewHeightSizable,
                );
                // Below GPUI's Metal surface, so the effect can never tint
                // artwork or intercept a press on a native text field.
                content.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Below, None);
                window.set_background_appearance(WindowBackgroundAppearance::Transparent);
                material.insert(Material { view, light })
            }
        };
        // Apply the app's theme to the material alone. Changing the whole
        // window's appearance would interfere with following the system.
        // SAFETY: these are immutable AppKit constants on the main thread.
        let name = unsafe {
            if light {
                NSAppearanceNameAqua
            } else {
                NSAppearanceNameDarkAqua
            }
        };
        effect
            .view
            .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        effect.light = light;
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
}
