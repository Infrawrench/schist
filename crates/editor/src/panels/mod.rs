//! UI chrome: menu bar, tool options bar, toolbar, layers/history/color
//! panels, status bar.
//!
//! These render directly from the Workspace (third-party panel plugins get
//! their seam later; the registry shape in plugin-api reserves it). Icons
//! are monochrome SVGs from the embedded asset source, tinted by text
//! color — no emoji.

use crate::actions::AppItem;
use crate::ui;
use crate::ui::palette;
use crate::workspace::{ColorTarget, ContextTarget, LayerDrop, Modal, NoteField, Popup, Workspace};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    canvas, deferred, div, img, px, AppContext as _, Context, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, RenderImage,
    SharedString, StatefulInteractiveElement as _, Styled, Window,
};
use schist_color::Rgba;
use schist_core::{BlendMode, Layer, LayerId, LayerKind};
use schist_i18n::t;
use schist_ui::{
    menu_separator, Button, ButtonColors, Chip, Divider, DropdownButton, Heading, IconButton, Link,
    ListItem, MenuItem, Popover, Slider, Swatch, Tab, TextInput, TextInputColors,
};
use std::sync::Arc;

#[cfg(not(sandboxed))]
mod ai;
mod brushes;
mod color;
mod context;
mod design_controls;
mod design_dock;
mod design_layers;
mod design_tabs;
mod design_wrap;
mod history;
mod hyphenation;
mod info;
mod initials;
mod layers;
mod links;
mod menu_bar;
mod menus;
mod navigator;
mod notes;
mod object_styles;
mod pages;
mod paragraph_keeps;
pub(crate) mod photo;
mod preflight;
mod rulers;
mod sliders;
mod status;
mod stories;
mod styles;
mod swatches;
mod symmetry;
mod tabs;
mod text_decorations;
mod timeline;
mod titlebar;
mod toolbar;
mod typography;

#[cfg(not(sandboxed))]
pub use ai::*;
pub(crate) use color::spot_ink_dialog;
use color::*;
use info::*;
use links::links_panel;
use stories::stories_panel;
use styles::styles_panel;
use swatches::swatches_panel;

/// The sidebar renders nothing on the web or iOS, where the AI subsystem
/// (which drives locally installed agent CLIs) is compiled out.
#[cfg(sandboxed)]
pub fn ai_sidebar(_ws: &mut Workspace, _cx: &mut Context<Workspace>) -> Option<gpui::AnyElement> {
    None
}
pub use context::*;
use history::*;
use layers::*;
pub use menu_bar::*;
pub(crate) use menus::*;
pub use navigator::*;
use notes::*;
pub(crate) use pages::PageFrames;
use pages::*;
use preflight::preflight_panel;
pub use rulers::*;
pub use sliders::*;
pub use status::*;
pub use tabs::*;
pub use titlebar::*;
pub use toolbar::*;

fn design_document_name(ws: &Workspace) -> String {
    ws.design_path
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| t("design.blank_document").to_owned())
}

fn swatch_hex(c: Rgba) -> gpui::Rgba {
    let [r, g, b, _] = c.to_u8();
    gpui::rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
}

pub use schist_ui::icon;

trait ActiveExt: Styled + Sized {
    fn when_active(self, active: bool) -> Self {
        if active {
            self.bg(gpui::rgb(palette().accent))
                .text_color(gpui::rgb(palette().accent_text))
        } else {
            self
        }
    }
}
impl<T: Styled> ActiveExt for T {}

// ===== menu bar =====

pub(crate) fn keybind_hint(kb: Option<&str>) -> String {
    let Some(kb) = kb else { return String::new() };
    let kb = if cfg!(any(target_os = "macos", target_os = "ios")) {
        kb.to_string()
    } else {
        kb.replace("cmd-", "ctrl-")
    };
    kb.split('-')
        .map(|part| match part {
            "cmd" => t("panel.keys.cmd").to_string(),
            "ctrl" => t("panel.keys.ctrl").to_string(),
            "shift" => t("panel.keys.shift").to_string(),
            "alt" => t("panel.keys.alt").to_string(),
            other if other.len() == 1 => other.to_uppercase(),
            other => {
                let mut c = other.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

pub fn side_panels(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::Stateful<gpui::Div> {
    if ws.design_mode() {
        return design_dock::dock(ws, cx);
    }
    // Scrollable: the Info tab can be taller than a small window, and
    // without this the panels below it were squeezed into each other —
    // Layers over History, a stray border across the map. Short content
    // still fills the column (the growing panels take the slack); tall
    // content scrolls.
    let order = panel_order(&ws.view.side_panel_order, ws.design_mode());
    let mut panels = Vec::with_capacity(order.len());
    for kind in order {
        if ws.view.hidden_panels.iter().any(|key| key == kind.key()) {
            continue;
        }
        let Some((label, body, grows)) = panel_content(kind, ws, cx) else {
            continue;
        };
        let key = kind.key();
        let saved_height = ws
            .view
            .side_panel_heights
            .get(key)
            .copied()
            .filter(|height| height.is_finite())
            .or_else(|| (kind == SidePanel::History).then_some(ws.view.history_h));
        let resizing = ws
            .side_panel_resize
            .is_some_and(|(drag_key, _, _)| drag_key == key);
        panels.push(movable_panel(
            kind,
            label,
            body,
            grows,
            saved_height,
            resizing,
            cx,
        ));
    }

    div()
        .id("side-panels")
        .flex()
        .flex_col()
        .w(px(ws.view.panel_width.unwrap_or(ui::metrics().panel_w)))
        .flex_none()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .bg(ws.backdrop.tint(palette().panel_bg))
        .border_l_1()
        .border_color(gpui::rgb(palette().panel_edge))
        .children(panels)
        .child(panel_drop_end(cx))
}

fn panel_content(
    kind: SidePanel,
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Option<(&'static str, gpui::AnyElement, bool)> {
    Some(match kind {
        SidePanel::Navigator => (
            t("panel.navigator.title"),
            navigator(ws, cx).into_any_element(),
            false,
        ),
        SidePanel::Color => {
            let body = top_panel(ws, cx);
            (top_panel_label(ws), body, false)
        }
        SidePanel::Layers => (
            t("common.layers"),
            layers_panel(ws, cx).into_any_element(),
            true,
        ),
        SidePanel::Notes => {
            let notes = notes_panel(ws, cx)?;
            (t("menu.view.notes"), notes, false)
        }
        SidePanel::History => (
            t("panel.history.title"),
            history_panel(ws, cx).into_any_element(),
            false,
        ),
        // Only for a document with a frame animation, like Notes.
        SidePanel::Timeline => {
            let timeline = timeline::timeline_panel(ws, cx)?;
            (t("animation.panel.title"), timeline, false)
        }
        // Design-only panels skip themselves in the photo editor
        // rather than showing empty, so a dock preset carrying one
        // cannot leave a blank section behind.
        SidePanel::Pages => {
            let pages = pages_panel(ws, cx)?;
            (t("design.pages"), pages, false)
        }
        SidePanel::Stories => {
            let stories = stories_panel(ws, cx)?;
            (t("design.stories"), stories, false)
        }
        SidePanel::Links => {
            let links = links_panel(ws, cx)?;
            (t("design.links"), links, false)
        }
        SidePanel::Swatches => {
            let swatches = swatches_panel(ws, cx)?;
            (t("design.swatches"), swatches, false)
        }
        SidePanel::Styles => {
            let styles = styles_panel(ws, cx)?;
            (t("design.styles"), styles, false)
        }
        SidePanel::Control => {
            let body = design_controls::control_panel(ws, cx)?;
            (t("design.control"), body, false)
        }
        SidePanel::Character => {
            let body = design_controls::character_panel(ws, cx)?;
            (t("design.character"), body, false)
        }
        SidePanel::Paragraph => {
            let body = design_controls::paragraph_panel(ws, cx)?;
            (t("design.paragraph"), body, false)
        }
        SidePanel::DesignLayers => {
            let body = design_layers::design_layers_panel(ws, cx)?;
            (t("design.layers"), body, true)
        }
        SidePanel::Preflight => {
            let preflight = preflight_panel(ws, cx)?;
            (t("design.preflight"), preflight, false)
        }
    })
}

const DEFAULT_PANEL_ORDER: [SidePanel; 6] = [
    SidePanel::Navigator,
    SidePanel::Color,
    SidePanel::Layers,
    SidePanel::Notes,
    SidePanel::History,
    SidePanel::Timeline,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidePanel {
    Navigator,
    Color,
    Layers,
    Notes,
    History,
    /// Frame animation; shown only when the document has one.
    Timeline,
    /// Design Mode only. It has no meaning for a photo, so it is not in
    /// the default order and only appears in a Design dock preset.
    Pages,
    /// Design Mode only: every story in the document, so text that has
    /// flowed off a page is still reachable.
    Stories,
    /// Design Mode only: the links behind the placed graphics, and which
    /// of them are missing.
    Links,
    /// Design Mode only: the document's inks, as swatches to fill with.
    Swatches,
    /// Design Mode only: the document's own paragraph and character
    /// styles.
    Styles,
    /// Design Mode only: the separation checks for the current page.
    Preflight,
    DesignLayers,
    Control,
    Character,
    Paragraph,
}

/// The panels that only make sense in Design Mode.
///
/// Listed rather than being worked out from each one, so that a Design
/// dock preset and the panels that skip themselves in the photo editor
/// cannot disagree about which are which.
const DESIGN_ONLY_PANELS: [SidePanel; 10] = [
    SidePanel::Pages,
    SidePanel::Stories,
    SidePanel::Links,
    SidePanel::Swatches,
    SidePanel::Styles,
    SidePanel::Preflight,
    SidePanel::DesignLayers,
    SidePanel::Control,
    SidePanel::Character,
    SidePanel::Paragraph,
];

impl SidePanel {
    fn key(self) -> &'static str {
        match self {
            Self::Navigator => "navigator",
            Self::Color => "color",
            Self::Layers => "layers",
            Self::Notes => "notes",
            Self::History => "history",
            Self::Timeline => "timeline",
            Self::Pages => "pages",
            Self::Stories => "stories",
            Self::Links => "links",
            Self::Swatches => "swatches",
            Self::Styles => "styles",
            Self::Preflight => "preflight",
            Self::DesignLayers => "design_layers",
            Self::Control => "design_control",
            Self::Character => "design_character",
            Self::Paragraph => "design_paragraph",
        }
    }

    /// Whether this panel is one a photo has no use for.
    fn design_only(self) -> bool {
        DESIGN_ONLY_PANELS.contains(&self)
    }

    fn from_key(key: &str) -> Option<Self> {
        // A Design dock preset saves panels that are not in the default
        // order, so the design-only ones are matched explicitly. Without
        // this a saved Design layout would silently lose its first panel.
        if let Some(panel) = DESIGN_ONLY_PANELS
            .into_iter()
            .find(|panel| panel.key() == key)
        {
            return Some(panel);
        }
        DEFAULT_PANEL_ORDER
            .into_iter()
            .find(|panel| panel.key() == key)
    }
}

/// The panels to show, in order.
///
/// The saved order is honoured first, then anything the saved list left
/// out. The Design-only panels are appended **only** in Design Mode: a
/// saved Design dock preset must not leave the Pages panel stranded in the
/// photo editor, and the photo editor must not gain panels it has no
/// use for.
fn panel_order(saved: &[String], design: bool) -> Vec<SidePanel> {
    let mut order = Vec::with_capacity(DEFAULT_PANEL_ORDER.len());
    for key in saved {
        let Some(panel) = SidePanel::from_key(key) else {
            continue;
        };
        let panel = if design && panel == SidePanel::Layers {
            SidePanel::DesignLayers
        } else {
            panel
        };
        if !design && panel.design_only() {
            // A preset saved in Design Mode is loaded in the photo editor
            // too, and a panel that would render nothing is worse than one
            // that is not there.
            continue;
        }
        if !order.contains(&panel) {
            order.push(panel);
        }
    }
    for panel in DEFAULT_PANEL_ORDER
        .into_iter()
        .chain(design.then_some(DESIGN_ONLY_PANELS).into_iter().flatten())
    {
        let panel = if design && panel == SidePanel::Layers {
            SidePanel::DesignLayers
        } else {
            panel
        };
        if !order.contains(&panel) {
            order.push(panel);
        }
    }
    order
}

#[cfg(test)]
mod panel_order_tests {
    use super::*;

    #[test]
    fn design_panel_registration_matches_the_persisted_workspace_schema() {
        let registered: std::collections::BTreeSet<_> =
            DESIGN_ONLY_PANELS.into_iter().map(SidePanel::key).collect();
        let persisted: std::collections::BTreeSet<_> =
            schist_app_settings::workspaces::DESIGN_PANELS
                .into_iter()
                .collect();
        assert_eq!(registered, persisted);
    }

    #[test]
    fn saved_order_is_kept_and_new_panels_are_appended() {
        let saved = ["layers", "color"]
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert_eq!(
            panel_order(&saved, false),
            vec![
                SidePanel::Layers,
                SidePanel::Color,
                SidePanel::Navigator,
                SidePanel::Notes,
                SidePanel::History,
                SidePanel::Timeline,
            ]
        );
    }

    #[test]
    fn the_design_panels_appear_in_design_mode_and_nowhere_else() {
        // The photo editor must not gain panels it cannot fill, and a
        // Design preset saved while designing must not leave them stranded
        // when the same window is switched back to a photo.
        let photo = panel_order(&[], false);
        for panel in DESIGN_ONLY_PANELS {
            assert!(!photo.contains(&panel), "{panel:?} has no place in a photo");
        }
        let design = panel_order(&[], true);
        for panel in DESIGN_ONLY_PANELS {
            assert!(
                design.contains(&panel),
                "{panel:?} is missing in Design Mode"
            );
        }
    }

    #[test]
    fn a_saved_design_preset_does_not_strand_its_panels_in_the_photo_editor() {
        let saved = DESIGN_ONLY_PANELS
            .iter()
            .rev()
            .map(|panel| panel.key().to_owned())
            .collect::<Vec<_>>();
        let photo = panel_order(&saved, false);
        assert!(photo.iter().all(|panel| !panel.design_only()));
        // And the design order is the saved one, first.
        let design = panel_order(&saved, true);
        assert_eq!(
            design[..saved.len()]
                .iter()
                .map(|panel| panel.key())
                .collect::<Vec<_>>(),
            saved
        );
    }

    #[test]
    fn unknown_and_duplicate_panel_ids_are_ignored() {
        let saved = ["history", "future-panel", "history", "layers"]
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert_eq!(
            panel_order(&saved, false),
            vec![
                SidePanel::History,
                SidePanel::Layers,
                SidePanel::Navigator,
                SidePanel::Color,
                SidePanel::Notes,
                SidePanel::Timeline,
            ]
        );
    }
}

#[derive(Clone)]
struct PanelDrag {
    panel: SidePanel,
    label: SharedString,
}

struct PanelDragPreview(SharedString);

impl gpui::Render for PanelDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .rounded_sm()
            .bg(gpui::rgb(palette().accent))
            .text_color(gpui::rgb(palette().accent_text))
            .child(self.0.clone())
    }
}

fn move_panel(ws: &mut Workspace, source: SidePanel, before: Option<SidePanel>) {
    let mut order = panel_order(&ws.view.side_panel_order, ws.design_mode());
    order.retain(|panel| *panel != source);
    let at = before
        .and_then(|target| order.iter().position(|panel| *panel == target))
        .unwrap_or(order.len());
    order.insert(at, source);
    ws.view.side_panel_order = order
        .into_iter()
        .map(|panel| panel.key().to_owned())
        .collect();
    ws.save_view_options();
}

fn movable_panel(
    panel: SidePanel,
    label: &'static str,
    body: gpui::AnyElement,
    grows: bool,
    saved_height: Option<f32>,
    resizing: bool,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let key = panel.key();
    let touch = ui::touch();
    let header_label = SharedString::from(label);
    let drag = PanelDrag {
        panel,
        label: header_label.clone(),
    };
    let panel_body = div()
        .id(SharedString::from(format!(
            "side-panel-body-{}",
            panel.key()
        )))
        .flex()
        .flex_col()
        .flex_grow()
        .min_h(px(0.0))
        .when(
            matches!(panel, SidePanel::Layers | SidePanel::History),
            |body| body.overflow_hidden(),
        )
        .when(
            !matches!(panel, SidePanel::Layers | SidePanel::History),
            |body| body.overflow_y_scroll(),
        )
        .child(body);
    let mut wrapper = div()
        .id(SharedString::from(format!("side-panel-{}", panel.key())))
        .flex()
        .flex_col()
        .flex_none()
        .relative()
        .drag_over::<PanelDrag>(|style, _, _, _| {
            style.border_t_2().border_color(gpui::rgb(palette().accent))
        })
        .on_drop(cx.listener(move |ws, drag: &PanelDrag, _window, cx| {
            if drag.panel != panel {
                move_panel(ws, drag.panel, Some(panel));
                cx.notify();
            }
        }))
        .child({
            let entity = cx.entity();
            canvas(
                move |bounds, _window, cx| {
                    entity.update(cx, |ws, _| {
                        ws.side_panel_bounds.insert(key, bounds);
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        })
        .child(
            div()
                .id(SharedString::from(format!(
                    "side-panel-grip-{}",
                    panel.key()
                )))
                .h(px(if touch { 36.0 } else { 22.0 }))
                .flex_none()
                .flex()
                .items_center()
                .px_2()
                .cursor(gpui::CursorStyle::OpenHand)
                .text_size(px(ui::metrics().small_text))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(gpui::rgb(palette().text_dim))
                .border_b_1()
                .border_color(gpui::rgb(palette().divider))
                .hover(|style| style.bg(gpui::rgb(palette().control_bg)))
                .child(header_label)
                .on_drag(drag, |drag, _, _, cx| {
                    cx.new(|_| PanelDragPreview(drag.label.clone()))
                }),
        )
        .child(panel_body)
        .child(panel_resize_grip(panel, resizing, cx));
    if let Some(height) = saved_height {
        wrapper = wrapper.h(px(height));
    } else if grows {
        wrapper = wrapper.flex_grow().min_h(px(0.0));
    }
    wrapper.into_any_element()
}

fn panel_resize_grip(
    panel: SidePanel,
    dragging: bool,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    const MAX_PANEL_H: f32 = 640.0;
    let key = panel.key();
    let touch = ui::touch();
    let min_height = match panel {
        SidePanel::Layers => 160.0,
        SidePanel::Navigator | SidePanel::Color => 120.0,
        SidePanel::Notes => 100.0,
        SidePanel::Timeline => 160.0,
        SidePanel::History => 120.0,
        // The Pages panel is tall because a page thumbnail is legible at
        // that size; the other Design panels are lists of one-line rows, so
        // they start shorter and grow.
        SidePanel::Pages => 200.0,
        SidePanel::Stories
        | SidePanel::Links
        | SidePanel::Swatches
        | SidePanel::Styles
        | SidePanel::Preflight
        | SidePanel::DesignLayers
        | SidePanel::Control
        | SidePanel::Character
        | SidePanel::Paragraph => 180.0,
    };
    let entity = cx.entity();
    div()
        .h(px(if touch { 10.0 } else { 4.0 }))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .cursor(gpui::CursorStyle::ResizeRow)
        .when(!touch, |grip| {
            grip.hover(|style| style.bg(gpui::rgb(palette().divider)))
        })
        .when(dragging, |grip| grip.bg(gpui::rgb(palette().accent)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, ev: &MouseDownEvent, window, cx| {
                window.claim_touch_drag();
                let height = ws
                    .side_panel_bounds
                    .get(key)
                    .map(|bounds| f32::from(bounds.size.height))
                    .or_else(|| ws.view.side_panel_heights.get(key).copied())
                    .unwrap_or(min_height);
                ws.side_panel_resize = Some((key, f32::from(ev.position.y), height));
                cx.notify();
            }),
        )
        .children(touch.then(|| {
            div()
                .w(px(36.0))
                .h(px(3.0))
                .rounded_full()
                .bg(gpui::rgb(if dragging {
                    palette().accent
                } else {
                    palette().text_dim
                }))
        }))
        .children(dragging.then(|| {
            canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    let move_entity = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        move_entity.update(cx, |ws, cx| {
                            let Some((drag_key, start_y, start_h)) = ws.side_panel_resize else {
                                return;
                            };
                            if drag_key != key {
                                return;
                            }
                            if ev.pressed_button != Some(MouseButton::Left) {
                                ws.side_panel_resize = None;
                                ws.save_view_options();
                                return;
                            }
                            let height = start_h + f32::from(ev.position.y) - start_y;
                            ws.view
                                .side_panel_heights
                                .insert(key.to_owned(), height.clamp(min_height, MAX_PANEL_H));
                            cx.notify();
                        });
                    });
                    let up_entity = entity.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _window, cx| {
                        if phase != gpui::DispatchPhase::Capture || ev.button != MouseButton::Left {
                            return;
                        }
                        up_entity.update(cx, |ws, cx| {
                            if ws.side_panel_resize.take().is_some() {
                                ws.save_view_options();
                                cx.notify();
                            }
                        });
                    });
                },
            )
            .absolute()
            .size_0()
        }))
}

fn panel_drop_end(cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .h(px(10.0))
        .flex_none()
        .drag_over::<PanelDrag>(|style, _, _, _| {
            style.border_t_2().border_color(gpui::rgb(palette().accent))
        })
        .on_drop(cx.listener(|ws, drag: &PanelDrag, _window, cx| {
            move_panel(ws, drag.panel, None);
            cx.notify();
        }))
}

fn panel_title(name: &'static str) -> impl IntoElement {
    Heading::new(name).uppercase().pb_1()
}

// ===== layers panel =====

fn icon_button(
    icon_name: &'static str,
    command: &'static str,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let m = ui::metrics();
    IconButton::new(icon_name, icon_name)
        .size(m.icon_button)
        .icon_size(m.icon_button_icon)
        .on_click(cx.listener(move |ws, _e, _w, cx| ws.run_command(command, cx)))
}
