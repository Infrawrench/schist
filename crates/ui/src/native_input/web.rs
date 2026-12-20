//! An actual DOM field above the full-window GPUI canvas. The browser owns
//! key bindings, spelling, selection, undo, composition and the paste menu.
use super::{from_native, to_native, Event, Field, Sender};
use gpui::{Bounds, Modifiers, Pixels, Window};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{closure::Closure, JsCast};
use web_sys::{HtmlElement, HtmlInputElement, HtmlTextAreaElement, KeyboardEvent};

pub(crate) fn supported(_: &Window) -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.body())
        .is_some()
}

fn change(node: &HtmlElement) -> Event {
    let (text, start, end) = if let Some(input) = node.dyn_ref::<HtmlInputElement>() {
        (
            input.value(),
            input.selection_start(),
            input.selection_end(),
        )
    } else {
        let area = node.unchecked_ref::<HtmlTextAreaElement>();
        (area.value(), area.selection_start(), area.selection_end())
    };
    let start = start.ok().flatten().unwrap_or_default();
    let end = end.ok().flatten().unwrap_or(start);
    Event::Input(from_native(text, start as usize..end as usize))
}

type Listener = (&'static str, Closure<dyn FnMut(web_sys::Event)>);

pub(super) struct Control {
    node: HtmlElement,
    previous: Option<HtmlElement>,
    listeners: Vec<Listener>,
    composing: Rc<Cell<bool>>,
    last: super::Previous,
}

impl Control {
    pub(super) fn new(_: &Window, field: &Field, send: Sender, _: &mut gpui::App) -> Self {
        let document = web_sys::window().unwrap().document().unwrap();
        let previous = document.active_element().and_then(|e| e.dyn_into().ok());
        let node = document
            .create_element(if field.multiline { "textarea" } else { "input" })
            .unwrap()
            .unchecked_into::<HtmlElement>();
        if let Some(label) = &field.label {
            let _ = node.set_attribute("aria-label", label);
        }
        if let Some(placeholder) = &field.placeholder {
            let _ = node.set_attribute("placeholder", placeholder);
        }
        let _ = node.set_attribute("autocomplete", "off");
        let _ = node.set_attribute("autocapitalize", "off");
        let _ = node.set_attribute("spellcheck", if field.multiline { "true" } else { "false" });
        let mut listeners = Vec::new();
        let mut listen = |name, handler: Box<dyn FnMut(web_sys::Event)>| {
            let listener = Closure::wrap(handler);
            if node
                .add_event_listener_with_callback(name, listener.as_ref().unchecked_ref())
                .is_ok()
            {
                listeners.push((name, listener));
            }
        };
        let composing = Rc::new(Cell::new(false));
        for name in ["compositionstart", "compositionend", "input"] {
            let composing = composing.clone();
            let send = send.clone();
            let node = node.clone();
            listen(
                name,
                Box::new(move |_| {
                    if name != "input" {
                        composing.set(name == "compositionstart");
                    }
                    if !composing.get() {
                        let _ = send.send(change(&node));
                    }
                }),
            );
        }
        let submit = !field.multiline || field.submit;
        let multi = field.multiline;
        let arrows = field.arrows;
        listen(
            "keydown",
            Box::new(move |ev| {
                // A window-level listener on the drawing surface must
                // never consume the browser editor's keyboard shortcuts.
                ev.stop_propagation();
                let key = ev.unchecked_ref::<KeyboardEvent>();
                if key.is_composing() || key.key_code() == 229 {
                    return;
                }
                let command = match key.key().as_str() {
                    "Escape" => "escape",
                    "Tab" => "tab",
                    "Enter" if submit && (!multi || !key.shift_key()) => "enter",
                    "ArrowUp" if arrows => "up",
                    "ArrowDown" if arrows => "down",
                    _ => return,
                };
                ev.prevent_default();
                let mods = Modifiers {
                    shift: key.shift_key(),
                    control: key.ctrl_key(),
                    platform: key.meta_key(),
                    alt: key.alt_key(),
                    ..Default::default()
                };
                let _ = send.send(Event::Key(command, mods));
            }),
        );
        let _ = document.body().unwrap().append_child(&node);
        Self {
            node,
            previous,
            listeners,
            composing,
            last: None,
        }
    }

    pub(super) fn update(
        &mut self,
        field: &Field,
        bounds: Bounds<Pixels>,
        visible: Bounds<Pixels>,
        font: Pixels,
        _: &Window,
    ) {
        let x = f32::from(bounds.left());
        let y = f32::from(bounds.top());
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        let top = f32::from(visible.top() - bounds.top()).max(0.);
        let right = f32::from(bounds.right() - visible.right()).max(0.);
        let bottom = f32::from(bounds.bottom() - visible.bottom()).max(0.);
        let left = f32::from(visible.left() - bounds.left()).max(0.);
        let color = field.colors.text;
        let align = if field.align_end { "right" } else { "start" };
        let size = f32::from(font);
        let style = self.node.style();
        style.set_css_text(&format!(
            "position:fixed; z-index:1; left:{x}px; top:{y}px; width:{w}px; height:{h}px;
             clip-path:inset({top}px {right}px {bottom}px {left}px);
             box-sizing:border-box; margin:0; padding:0; border:0; outline:none;
             background:transparent; color:#{color:06x}; caret-color:currentColor;
             font:{size}px/1.4 system-ui; text-align:{align}; resize:none; user-select:text"
        ));
        if self.composing.get() {
            return;
        }
        let selected = if self.last.is_none() && field.select_on_focus {
            0..field.text.encode_utf16().count()
        } else {
            to_native(&field.text, &field.selection)
        };
        let reset = super::sync_selection(&self.last, &field.text, &field.selection);
        if let Some(input) = self.node.dyn_ref::<HtmlInputElement>() {
            let changed = input.value().as_str() != field.text.as_ref();
            if changed {
                input.set_value(&field.text);
            }
            if reset || changed {
                let _ = input.set_selection_range(selected.start as u32, selected.end as u32);
            }
        } else {
            let area = self.node.unchecked_ref::<HtmlTextAreaElement>();
            let changed = area.value().as_str() != field.text.as_ref();
            if changed {
                area.set_value(&field.text);
            }
            if reset || changed {
                let _ = area.set_selection_range(selected.start as u32, selected.end as u32);
            }
        }
        if self.last.is_none() {
            let _ = self.node.focus();
        }
        self.last = Some((field.text.clone(), field.selection.clone()));
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        for (name, callback) in self.listeners.drain(..) {
            let _ = self
                .node
                .remove_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
        }
        if self
            .node
            .owner_document()
            .and_then(|d| d.active_element())
            .is_some_and(|el| el == *self.node.as_ref())
        {
            if let Some(previous) = &self.previous {
                let _ = previous.focus();
            }
        }
        self.node.remove();
    }
}
