//! Focused text controls live in the platform view, alongside GPUI's drawing
//! surface. Keep one control for the lifetime of the *element*, not the frame.
//! The system owns its selection, marked text, undo manager and clipboard.
use super::text_input::{ChangeHandler, TextChange, TextInputColors};
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui::{
    App, Bounds, IntoElement, Keystroke, Modifiers, Pixels, SharedString, Styled as _, Window,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod platform;
#[cfg(target_os = "android")]
#[path = "android.rs"]
mod platform;
#[cfg(target_os = "ios")]
#[path = "ios.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod platform;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/text.rs"]
mod windows_text;

pub(super) use platform::supported;

pub(super) struct Field {
    pub text: SharedString,
    pub selection: Range<usize>,
    pub select_on_focus: bool,
    pub label: Option<SharedString>,
    pub placeholder: Option<SharedString>,
    pub multiline: bool,
    /// Return commits instead of inserting a newline. Shift+Return still
    /// inserts one in a multiline prompt.
    pub submit: bool,
    pub arrows: bool,
    pub align_end: bool,
    pub colors: TextInputColors,
}

type Previous = Option<(SharedString, Range<usize>)>;

/// A model update echoing the native edit may only know the new text
/// (numeric fields, for example, default their caret to the end). Keep
/// the native caret in that case. Explicit changes to just the selection
/// still need to reach the field, as does a rejected or reformatted value.
fn sync_selection(last: &Previous, text: &str, selection: &Range<usize>) -> bool {
    last.as_ref().is_none_or(|(old_text, old_selection)| {
        old_text.as_ref() == text && old_selection != selection
    })
}

enum Event {
    Input(TextChange),
    Key(&'static str, Modifiers),
}

/// Native delegates can run while GPUI is drawing. A redraw between an
/// input event and the model update must not write an old value back over
/// a keystroke (or destroy the platform undo stack).
#[derive(Clone)]
struct Sender {
    channel: UnboundedSender<Event>,
    pending: Rc<Cell<usize>>,
}

impl Sender {
    fn send(&self, event: Event) -> bool {
        if self.channel.unbounded_send(event).is_err() {
            return false;
        }
        self.pending.set(self.pending.get() + 1);
        true
    }
}

/// Platform controls count UTF-16 code units. Rust's field buffers use bytes.
fn to_native(text: &str, selection: &Range<usize>) -> Range<usize> {
    let start = text[..selection.start].encode_utf16().count();
    let length = text[selection.clone()].encode_utf16().count();
    start..start + length
}

fn from_native(text: String, selection: Range<usize>) -> TextChange {
    let byte = |index| {
        let mut units = 0;
        for (at, ch) in text.char_indices() {
            units += ch.len_utf16();
            if units > index {
                return at;
            }
        }
        text.len()
    };
    let start = byte(selection.start);
    let end = byte(selection.end).max(start);
    TextChange {
        text,
        selection: start..end,
    }
}

struct Mounted {
    control: platform::Control,
    pending: Rc<Cell<usize>>,
    // Cancelling the task when the field disappears prevents a queued
    // Return or input event from reaching the next dialog's field.
    _events: gpui::Task<()>,
}

impl Mounted {
    fn new(window: &mut Window, cx: &mut App, field: &Field, handler: ChangeHandler) -> Self {
        let (channel, mut events) = unbounded();
        let pending = Rc::new(Cell::new(0));
        let send = Sender {
            channel,
            pending: pending.clone(),
        };
        let control = platform::Control::new(window, field, send, cx);
        let count = pending.clone();
        let task = window.spawn(cx, async move |cx| {
            while let Some(event) = events.next().await {
                count.set(count.get() - 1);
                // Never re-enter the renderer from a synchronous native
                // delegate (including during mounting and teardown).
                if cx
                    .update(|window, cx| match event {
                        Event::Input(change) => handler(&change, window, cx),
                        Event::Key(key, modifiers) => {
                            window.dispatch_keystroke(
                                Keystroke {
                                    key: key.into(),
                                    key_char: None,
                                    modifiers,
                                },
                                cx,
                            );
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            control,
            pending,
            _events: task,
        }
    }
}

/// The canvas occupies only the editable portion. Units and the clear
/// button remain ordinary siblings, never under a native child view.
pub(super) fn editor(field: Field, handler: ChangeHandler) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, cx| {
            let mounted = window.use_keyed_state("native-text-editor", cx, |window, cx| {
                Mounted::new(window, cx, &field, handler)
            });
            let clip = bounds.intersect(&window.content_mask().bounds);
            let font_size = window.text_style().font_size.to_pixels(window.rem_size());
            mounted.update(cx, |mounted, _| {
                if mounted.pending.get() == 0 {
                    mounted
                        .control
                        .update(&field, bounds, clip, font_size, window);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepting_an_edit_in_the_middle_keeps_the_system_caret() {
        let previous = Some((SharedString::from("1280"), 4..4));
        assert!(sync_selection(&None, "1280", &(4..4)));
        assert!(sync_selection(&previous, "1280", &(0..4)));
        assert!(!sync_selection(&previous, "1280", &(4..4)));
        assert!(!sync_selection(&previous, "19280", &(5..5)));
    }

    #[test]
    fn selectors_use_utf16_even_for_non_latin_input() {
        let text = "é𝄞日本語👩🏽‍🎨";
        for (i, _) in text.char_indices().chain([(text.len(), ' ')]) {
            for (j, _) in text
                .char_indices()
                .chain([(text.len(), ' ')])
                .filter(|(j, _)| *j >= i)
            {
                let change = from_native(text.to_owned(), to_native(text, &(i..j)));
                assert_eq!(change.selection, i..j);
            }
        }
        assert_eq!(from_native("🌻a".into(), 1..99).selection, 0..5);
    }
}
