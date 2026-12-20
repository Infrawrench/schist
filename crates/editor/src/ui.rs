//! The workspace's wiring for the widget kit (`schist_ui`).
//!
//! The components live in `crates/ui` and know nothing about the
//! workspace; what is here adapts them to it: handlers that take
//! `&mut Workspace`, the dialog default-action slot, the dropdown's
//! keyboard state, and the numeric fields that share native editing,
//! validation, and the keyboard fallback in `Workspace::field_key`.

use crate::workspace::{Popup, Workspace};
use gpui::{
    div, px, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};
pub use schist_app_platform::shown_path;
use schist_ui::{
    Button, Checkbox, DropdownButton, FieldRow, ListItem, Modal, NumberField, Popover, Slider,
    TextInput,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[cfg(not(target_arch = "wasm32"))]
pub use schist_ui::is_light;
pub use schist_ui::{
    caret_left, caret_right, metrics, palette, set_light, tip, touch, LineEdit, LineEditKey,
    TextPress,
};

/// A blend mode's name in the user's language.
///
/// The kernel's `BlendMode::display_name` is the English name the PSD
/// format knows, and stays that; this is what the chrome shows.
pub fn blend_mode_name(mode: schist_core::BlendMode) -> &'static str {
    use schist_core::BlendMode::*;
    schist_i18n::t(match mode {
        PassThrough => "blend.pass_through",
        Normal => "blend.normal",
        Dissolve => "blend.dissolve",
        Darken => "blend.darken",
        Multiply => "blend.multiply",
        ColorBurn => "blend.color_burn",
        LinearBurn => "blend.linear_burn",
        DarkerColor => "blend.darker_color",
        Lighten => "blend.lighten",
        Screen => "blend.screen",
        ColorDodge => "blend.color_dodge",
        LinearDodge => "blend.linear_dodge",
        LighterColor => "blend.lighter_color",
        Overlay => "blend.overlay",
        SoftLight => "blend.soft_light",
        HardLight => "blend.hard_light",
        VividLight => "blend.vivid_light",
        LinearLight => "blend.linear_light",
        PinLight => "blend.pin_light",
        HardMix => "blend.hard_mix",
        Difference => "blend.difference",
        Exclusion => "blend.exclusion",
        Subtract => "blend.subtract",
        Divide => "blend.divide",
        Hue => "blend.hue",
        Saturation => "blend.saturation",
        Color => "blend.color",
        Luminosity => "blend.luminosity",
    })
}

/// An adjustment's name in the user's language; `AdjustmentKind::
/// display_name` is the English the PSD format knows.
pub fn adjustment_name(kind: schist_core::AdjustmentKind) -> &'static str {
    if kind == schist_core::AdjustmentKind::Light {
        return schist_i18n::t("filter.param.light");
    }
    match crate::actions::adjustment_id(kind) {
        Some(id) => schist_i18n::t(&format!("adjustment.{id}.name")),
        None => schist_i18n::t("adjustment.other.name"),
    }
}

/// What a dialog does when the user presses Enter.
pub type DialogAction = Rc<dyn Fn(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>)>;

thread_local! {
    /// The primary button built most recently.
    ///
    /// A dialog's default action is, by definition, whatever its primary
    /// button does, and the buttons are built as plain closures deep
    /// inside each dialog body with no path back to the workspace. Rather
    /// than thread an out-parameter through every dialog function, the
    /// primary button leaves its handler here and `dialogs::render` --
    /// which brackets the whole build and does hold `&mut Workspace` --
    /// picks it up. GPUI renders on one thread, synchronously, so the
    /// slot is only ever live for the duration of one dialog build.
    static DEFAULT_ACTION: RefCell<Option<DialogAction>> = const { RefCell::new(None) };
}

/// Whether this is an iPad rather than an iPhone. iPadOS has a menu bar
/// of its own (a swipe down from the top edge, or the pointer), fed by
/// the same menus as the macOS bar, so the in-window bar is only drawn
/// on the phone.
#[cfg(target_os = "ios")]
pub fn ipad() -> bool {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    static IPAD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IPAD.get_or_init(|| unsafe {
        // UIUserInterfaceIdiomPad.
        const PAD: isize = 1;
        let Some(class) = AnyClass::get(c"UIDevice") else {
            return false;
        };
        let device: *mut AnyObject = msg_send![class, currentDevice];
        if device.is_null() {
            return false;
        }
        let idiom: isize = msg_send![device, userInterfaceIdiom];
        idiom == PAD
    })
}

#[cfg(not(target_os = "ios"))]
pub const fn ipad() -> bool {
    false
}

/// Below this window width the side panels float over the canvas rather
/// than sit beside it, and the menu bar collapses to one button: a phone,
/// or a narrow Split View on an iPad.
pub const COMPACT_WIDTH: f32 = 700.0;

pub fn compact(window: &gpui::Window) -> bool {
    touch() && f32::from(window.viewport_size().width) < COMPACT_WIDTH
}

/// Start a dialog build: forget any previous dialog's default action.
pub fn reset_default_action() {
    DEFAULT_ACTION.with(|slot| *slot.borrow_mut() = None);
}

/// End a dialog build: take whatever its primary button registered.
pub fn take_default_action() -> Option<DialogAction> {
    DEFAULT_ACTION.with(|slot| slot.borrow_mut().take())
}

/// A labelled push button, wired to the workspace.
pub fn button(
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let on_click: DialogAction = Rc::new(on_click);
    if primary {
        let action = on_click.clone();
        DEFAULT_ACTION.with(|slot| *slot.borrow_mut() = Some(action));
    }
    let label = label.into();
    Button::new(label.clone(), label)
        .when(primary, Button::primary)
        .on_click(cx.listener(move |ws, _e, window, cx| on_click(ws, window, cx)))
}

/// Everything a [`num_field_row`] needs to draw itself.
///
/// State is passed in rather than read from the entity: these render
/// *during* `Workspace::render`, where reading the entity panics on the
/// outstanding mutable borrow.
pub struct NumField {
    pub id: &'static str,
    pub value: f32,
    pub suffix: &'static str,
    pub step: f32,
    pub focused: bool,
    pub buffer: String,
}

/// A numeric field: click to focus and type digits, or use the ± buttons.
pub fn num_field_row(
    label: &'static str,
    field: NumField,
    on_change: impl Fn(&mut Workspace, f32) + Clone + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let NumField {
        id,
        value,
        suffix,
        step,
        focused,
        buffer,
    } = field;
    let committed = if value.fract().abs() < 0.01 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    };
    let shown = if focused { buffer } else { committed.clone() };
    let dec = on_change.clone();
    let inc = on_change;
    let number = NumberField::new(id, shown)
        .label(label)
        .on_change(cx.listener(crate::workspace::Workspace::field_changed))
        .suffix(suffix)
        .focused(focused)
        .on_focus(cx.listener(move |ws, _e, _w, cx| {
            ws.focus_field(id, committed.clone());
            cx.notify();
        }))
        .on_decrement(cx.listener(move |ws, _e, _w, cx| {
            dec(ws, -step);
            cx.notify();
        }))
        .on_increment(cx.listener(move |ws, _e, _w, cx| {
            inc(ws, step);
            cx.notify();
        }));
    field_row(label, number)
}

/// A checkbox with a label to its right, keyed by that label.
pub fn checkbox(
    label: impl Into<SharedString>,
    checked: bool,
    on_toggle: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let label = label.into();
    Checkbox::new(
        SharedString::from(format!("checkbox-{label}")),
        label,
        checked,
    )
    .on_change(cx.listener(move |ws, _checked, _w, cx| {
        on_toggle(ws, cx);
        cx.notify();
    }))
}

/// State of the open dropdown's option list: its scroll, the row the
/// keyboard has walked or typed to, and the type-ahead buffer.
///
/// One instance serves every dropdown because only one popup can be open
/// at a time. Cloning shares the underlying state, which is how the
/// per-frame `DialogState` snapshot hands it to dialog widgets.
#[derive(Clone)]
pub struct DropdownState {
    handle: gpui::ScrollHandle,
    /// Whether the open dropdown has been scrolled to its value yet:
    /// once per opening, after which the list is the user's to scroll.
    scrolled: Rc<Cell<bool>>,
    /// The row the keyboard has landed on. Separate from the committed
    /// value: walking the list with the arrows or typing a prefix moves
    /// this, and Enter is what turns it into a choice.
    highlight: Rc<Cell<Option<usize>>>,
    /// What has been typed so far, and when the last character arrived.
    /// A pause ends the word, so "ar" a second later starts afresh at
    /// the first "a" rather than looking for "arar".
    typed: Rc<RefCell<(String, Option<std::time::Instant>)>>,
}

impl Default for DropdownState {
    fn default() -> Self {
        DropdownState {
            handle: gpui::ScrollHandle::new(),
            scrolled: Default::default(),
            highlight: Default::default(),
            typed: Default::default(),
        }
    }
}

/// How long a pause ends a type-ahead word. Native lists use about a
/// second; Cocoa's is a little under.
const TYPE_AHEAD_PAUSE: std::time::Duration = std::time::Duration::from_millis(1000);

impl DropdownState {
    /// Forget the last scroll, highlight and typing, so the next dropdown
    /// to open gets one scroll to its selection and a clean slate. Called
    /// whenever a popup opens or closes.
    pub fn reset(&self) {
        self.scrolled.set(false);
        self.highlight.set(None);
        self.typed.borrow_mut().0.clear();
    }

    /// The row the keyboard is on, if it has moved at all.
    pub fn highlight(&self) -> Option<usize> {
        self.highlight.get()
    }

    /// Put the keyboard on row `ix` and bring it into view.
    pub fn set_highlight(&self, ix: usize) {
        self.highlight.set(Some(ix));
        self.handle.scroll_to_item(ix);
    }

    /// Add `text` to the type-ahead word and say which row it now names,
    /// given the row the keyboard is on (`at`) for letter cycling.
    pub fn type_ahead(
        &self,
        text: &str,
        labels: &[SharedString],
        at: Option<usize>,
    ) -> Option<usize> {
        let now = std::time::Instant::now();
        let mut typed = self.typed.borrow_mut();
        let stale = typed
            .1
            .is_some_and(|last| now.duration_since(last) > TYPE_AHEAD_PAUSE);
        if stale {
            typed.0.clear();
        }
        typed.0.push_str(text);
        typed.1 = Some(now);
        type_ahead_target(labels, &typed.0, at)
    }

    /// Drop the type-ahead word (Backspace).
    pub fn clear_typed(&self) {
        self.typed.borrow_mut().0.clear();
    }
}

/// The row a type-ahead word lands on: the first row whose label starts
/// with `typed`, ignoring case. When nothing starts with it and the word
/// is one letter pressed over and over, the presses walk through the
/// rows that start with that letter instead, from the row the keyboard
/// is on (`at`), the way every native list does.
pub fn type_ahead_target(
    labels: &[impl AsRef<str>],
    typed: &str,
    at: Option<usize>,
) -> Option<usize> {
    let word = typed.to_lowercase();
    let mut chars = word.chars();
    let first = chars.next()?;
    let starts_with =
        |ix: usize, prefix: &str| labels[ix].as_ref().to_lowercase().starts_with(prefix);
    if let Some(ix) = (0..labels.len()).find(|&ix| starts_with(ix, &word)) {
        return Some(ix);
    }
    let repeated = word.chars().count() > 1 && chars.all(|c| c == first);
    if !repeated {
        return None;
    }
    let letter = first.to_string();
    let n = labels.len();
    let from = at.map_or(0, |i| i + 1);
    (0..n)
        .map(|k| (from + k) % n)
        .find(|&ix| starts_with(ix, &letter))
}

/// The dropdown open in the frame most recently built, so the keystrokes
/// that arrive between frames can walk and pick its rows.
///
/// Like [`DEFAULT_ACTION`]: a dropdown's rows and its select handler are
/// built as plain values deep inside a panel or dialog body with no path
/// back to the workspace, so the open one leaves them here as it renders
/// and `Workspace::dropdown_key` reads them back.
type DropdownSelect = dyn Fn(&mut Workspace, usize, &mut Context<Workspace>);

pub struct OpenDropdown {
    pub labels: Vec<SharedString>,
    pub searchable: bool,
    /// Row of the committed value, where keyboard walking starts from.
    pub current: Option<usize>,
    select: Rc<DropdownSelect>,
}

impl OpenDropdown {
    /// Choose row `ix` as if it had been clicked.
    pub fn select(&self, ws: &mut Workspace, ix: usize, cx: &mut Context<Workspace>) {
        (self.select)(ws, ix, cx)
    }
}

thread_local! {
    static OPEN_DROPDOWN: RefCell<Option<Rc<OpenDropdown>>> = const { RefCell::new(None) };
}

/// Start a frame: no dropdown has rendered open yet.
pub fn reset_open_dropdown() {
    OPEN_DROPDOWN.with(|slot| *slot.borrow_mut() = None);
}

/// The dropdown that rendered open in the last frame, if any.
pub fn open_dropdown() -> Option<Rc<OpenDropdown>> {
    OPEN_DROPDOWN.with(|slot| slot.borrow().clone())
}

/// Placement and state for a [`dropdown`].
pub struct Dropdown<T> {
    pub popup: Popup,
    pub is_open: bool,
    pub current: T,
    pub label: SharedString,
    /// Button width in pixels; zero fills the row it sits in.
    pub width: f32,
    pub options: Vec<(SharedString, T)>,
}

/// A dropdown button that opens its popup with the given options.
pub fn dropdown<T: Clone + PartialEq + 'static>(
    scroll: &DropdownState,
    spec: Dropdown<T>,
    on_select: impl Fn(&mut Workspace, T, &mut Context<Workspace>) + Clone + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    dropdown_impl(scroll, spec, false, false, None, on_select, cx)
}

/// A panel dropdown with a fixed search field above its scrollable results.
/// Opens above and aligns to the right to stay inside the editor sidebar.
pub fn searchable_dropdown_above<T: Clone + PartialEq + 'static>(
    scroll: &DropdownState,
    search: &LineEdit,
    spec: Dropdown<T>,
    on_select: impl Fn(&mut Workspace, T, &mut Context<Workspace>) + Clone + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    dropdown_impl(scroll, spec, false, true, Some(search), on_select, cx)
}

/// A [`dropdown`] whose rows are each set in the typeface they name, the
/// way Figma's font menu previews its families. Falls back to the UI font
/// for a family the window's text system cannot resolve.
pub fn font_dropdown<T: Clone + PartialEq + 'static>(
    scroll: &DropdownState,
    spec: Dropdown<T>,
    on_select: impl Fn(&mut Workspace, T, &mut Context<Workspace>) + Clone + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    dropdown_impl(scroll, spec, true, false, None, on_select, cx)
}

fn dropdown_impl<T: Clone + PartialEq + 'static>(
    scroll: &DropdownState,
    spec: Dropdown<T>,
    preview_fonts: bool,
    above: bool,
    search: Option<&LineEdit>,
    on_select: impl Fn(&mut Workspace, T, &mut Context<Workspace>) + Clone + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let Dropdown {
        popup,
        is_open,
        current,
        label,
        width,
        mut options,
    } = spec;
    let searchable = search.is_some();
    let current = &current;
    let mut root = div()
        .relative()
        .flex()
        .flex_row()
        .when(width > 0.0, |d| d.w(px(width)))
        .when(width <= 0.0, |d| d.flex_grow())
        .child(
            DropdownButton::new(("dropdown-button", popup_key(popup)), label)
                .w_full()
                .on_press(cx.listener(move |ws, _e, _w, cx| {
                    if searchable {
                        ws.commit_focused_field();
                    }
                    ws.toggle_popup(popup, cx);
                    if searchable && ws.open_popup == Some(popup) {
                        ws.dropdown_search.focus();
                        ws.reset_caret_phase();
                    }
                })),
        );
    if is_open {
        if let Some(search) = search {
            options.retain(|(label, _)| dropdown_matches(label, &search.text));
        }
        let current_ix = options
            .iter()
            .position(|(_, v)| v == current)
            .or_else(|| (searchable && !options.is_empty()).then_some(0));
        // Open at the current value rather than the top of the list, so
        // re-opening a long menu (fonts, blend modes) shows where you are
        // instead of starting from the beginning. Once per opening: after
        // that the list is the user's to scroll.
        if !scroll.scrolled.replace(true) {
            if searchable {
                // The anchored popup has not measured its first row yet.
                // Reset the offset directly instead of scrolling to stale bounds.
                scroll.handle.set_offset(gpui::point(px(0.0), px(0.0)));
            } else if let Some(ix) = current_ix {
                scroll.handle.scroll_to_top_of_item(ix);
            }
        }
        // Leave the rows where the keyboard can find them.
        {
            let labels: Vec<SharedString> = options.iter().map(|(t, _)| t.clone()).collect();
            let values: Vec<T> = options.iter().map(|(_, v)| v.clone()).collect();
            let on_select = on_select.clone();
            let open = OpenDropdown {
                labels,
                searchable,
                current: current_ix,
                select: Rc::new(move |ws, ix, cx| {
                    if let Some(value) = values.get(ix) {
                        on_select(ws, value.clone(), cx);
                    }
                }),
            };
            OPEN_DROPDOWN.with(|slot| *slot.borrow_mut() = Some(Rc::new(open)));
        }
        let highlight = scroll.highlight().or(searchable.then_some(0));
        let rows: Vec<gpui::AnyElement> = options
            .into_iter()
            .enumerate()
            .map(|(ix, (text, value))| {
                let selected = value == *current;
                let keyed = highlight == Some(ix) && !selected;
                let on_select = on_select.clone();
                ListItem::new(("dropdown-row", ix))
                    .h(px(20.0))
                    .text_size(px(11.0))
                    // Each family's name set in itself is what tells you
                    // what you are choosing; the label alone does not.
                    .when(preview_fonts, |d| d.font_family(text.clone()))
                    .selected(selected)
                    .highlighted(keyed)
                    .on_click(cx.listener(move |ws, _e, _w, cx| {
                        ws.close_popup(cx);
                        on_select(ws, value.clone(), cx);
                        cx.notify();
                    }))
                    .child(text)
                    .into_any_element()
            })
            .collect();
        let mut popover = Popover::new("dropdown-items")
            .in_flow()
            .w(px(width.max(if above { 260.0 } else { 140.0 })))
            .on_dismiss(cx.listener(|ws, _e, _w, cx| ws.close_popup(cx)));
        if let Some(search) = search {
            let no_results = rows.is_empty();
            popover = popover
                .child(
                    div().px_1().pb_1().flex_none().child(
                        TextInput::edit("dropdown-search", search)
                            .navigate_with_arrows()
                            .on_change(cx.listener(|ws, change: &schist_ui::TextChange, _, cx| {
                                change.apply(&mut ws.dropdown_search);
                                ws.dropdown.reset();
                                cx.notify();
                            }))
                            .placeholder(schist_i18n::t("common.search"))
                            .w_full()
                            .on_focus(cx.listener(|ws, press: &TextPress, _, cx| {
                                ws.dropdown_search.press(press);
                                ws.reset_caret_phase();
                                cx.notify();
                            }))
                            .on_select_to(cx.listener(|ws, offset: &usize, _, cx| {
                                ws.dropdown_search.extend_to(*offset);
                                cx.notify();
                            }))
                            .on_clear(cx.listener(|ws, _, _, cx| {
                                ws.dropdown_search.set_text(String::new());
                                ws.dropdown_search.focus();
                                ws.dropdown.reset();
                                cx.notify();
                            })),
                    ),
                )
                .child(
                    div()
                        .id("dropdown-search-results")
                        // Keep the search field still as the result count changes.
                        .h(px(260.0))
                        .overflow_y_scroll()
                        .track_scroll(&scroll.handle)
                        .children(rows)
                        .children(no_results.then(|| {
                            div()
                                .px_2()
                                .py_1()
                                .text_size(px(11.0))
                                .text_color(gpui::rgb(palette().text_dim))
                                .child(schist_i18n::t("common.none"))
                        })),
                );
        } else {
            popover = popover
                .max_h(px(300.0))
                .track_scroll(&scroll.handle)
                .children(rows);
        }
        // Every dropdown, including short inspector lists, must stay inside
        // the window. Deferred absolute popovers alone can paint past its edge.
        let opens_above = searchable || above;
        root = root.child(gpui::deferred(
            div()
                .absolute()
                .when(opens_above, |d| d.right_0().top(px(-4.0)))
                .when(!opens_above, |d| d.left_0().top(px(22.0)))
                .size_0()
                .child(
                    gpui::anchored()
                        .anchor(if opens_above {
                            gpui::Corner::BottomRight
                        } else {
                            gpui::Corner::TopLeft
                        })
                        .snap_to_window_with_margin(px(8.0))
                        .child(popover),
                ),
        ));
    }
    root
}

/// Match all query words anywhere in the displayed, localized name.
pub fn dropdown_matches(label: &str, query: &str) -> bool {
    let label = label.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| label.contains(word))
}

/// A number that tells one dropdown's button from another's within a
/// frame, for its element id.
fn popup_key(popup: Popup) -> u64 {
    match popup {
        Popup::Menu(ix) => ix as u64,
        Popup::BlendModes => u64::MAX,
        Popup::Field(id) | Popup::Slider(id) => {
            use std::hash::{Hash as _, Hasher as _};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            id.hash(&mut h);
            h.finish()
        }
    }
}

/// A bare slider track that reports a 0..1 ratio while dragged. Panels and
/// dialogs both build on this.
pub fn slider_track(
    id: &'static str,
    ratio: f32,
    width: f32,
    on_change: impl Fn(&mut Workspace, f32, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    Slider::new(id, ratio)
        .w(px(width))
        .on_change(cx.listener(move |ws, r, _w, cx| {
            on_change(ws, *r, cx);
            cx.notify();
        }))
}

/// A labelled row inside a dialog.
pub fn field_row(label: impl Into<SharedString>, control: impl IntoElement) -> impl IntoElement {
    FieldRow::new(label).child(control)
}

/// Centred modal frame with a title bar and an action row. `width` is
/// what the dialog asks for; a window narrower than that (a phone)
/// gets the dialog at the window's width less a margin, its text
/// rewrapped, and a dialog taller than the window scrolls its body.
pub fn modal_frame(
    title: impl Into<SharedString>,
    width: f32,
    body: impl IntoElement,
    actions: impl IntoElement,
) -> impl IntoElement {
    Modal::new(title).width(width).child(body).action(actions)
}

/// A filter/adjustment dialog whose canvas preview must retain its colors.
pub fn preview_modal_frame(
    title: impl Into<SharedString>,
    width: f32,
    body: impl IntoElement,
    actions: impl IntoElement,
) -> impl IntoElement {
    Modal::new(title)
        .width(width)
        .dim_background(false)
        .child(body)
        .action(actions)
}

use gpui::prelude::FluentBuilder as _;

#[cfg(test)]
mod tests {
    use super::type_ahead_target;

    #[test]
    fn type_ahead_finds_the_first_row_starting_with_the_word() {
        let rows = [
            "Normal",
            "Dissolve",
            "Darken",
            "Multiply",
            "Color Burn",
            "Lighten",
        ];
        assert_eq!(type_ahead_target(&rows, "d", None), Some(1));
        assert_eq!(type_ahead_target(&rows, "Da", None), Some(2));
        assert_eq!(type_ahead_target(&rows, "col", Some(5)), Some(4));
        assert_eq!(type_ahead_target(&rows, "z", None), None);
        assert_eq!(type_ahead_target(&rows, "", None), None);
    }

    #[test]
    fn a_repeated_letter_cycles_through_its_rows() {
        let rows = [
            "Normal",
            "Dissolve",
            "Darken",
            "Multiply",
            "Darker Color",
            "Lighten",
        ];
        // The first press finds the first D; each further press moves on
        // from wherever the keyboard is, wrapping at the end.
        assert_eq!(type_ahead_target(&rows, "d", None), Some(1));
        assert_eq!(type_ahead_target(&rows, "dd", Some(1)), Some(2));
        assert_eq!(type_ahead_target(&rows, "ddd", Some(2)), Some(4));
        assert_eq!(type_ahead_target(&rows, "dddd", Some(4)), Some(1));
        // But a real prefix wins over cycling: "aa" finds Aardvark.
        let rows = ["Abel", "Aardvark", "Arial"];
        assert_eq!(type_ahead_target(&rows, "aa", Some(0)), Some(1));
    }
}
