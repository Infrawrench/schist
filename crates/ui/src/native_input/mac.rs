//! Inline AppKit controls. An NSTextField lends us the window's field editor
//! for a single line. A paragraph gets its own plain-text NSTextView.
use super::{from_native, to_native, Event, Field, Sender};
use gpui::{Bounds, Modifiers, Pixels, Window};
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSColor, NSControl, NSControlTextEditingDelegate, NSEvent,
    NSEventModifierFlags, NSFont, NSText, NSTextAlignment, NSTextDelegate, NSTextField,
    NSTextFieldDelegate, NSTextInputClient, NSTextView, NSTextViewDelegate, NSView,
};
use objc2_foundation::{
    NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRange, NSRect, NSSize, NSString,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

struct Callbacks {
    send: Sender,
    submit: bool,
    arrows: bool,
}

impl Callbacks {
    fn changed(&self, editor: &NSText) {
        let range = editor.selectedRange();
        let selection = range.location..range.location.saturating_add(range.length);
        let _ = self.send.send(Event::Input(from_native(
            editor.string().to_string(),
            selection,
        )));
    }

    fn command(&self, view: &NSTextView, selector: Sel, multi: bool) -> bool {
        // Read modifiers from the keystroke itself. By the time AppKit
        // dispatches a command, Shift may already have been released.
        let flags = view
            .window()
            .and_then(|window| window.currentEvent())
            .map_or_else(NSEvent::modifierFlags_class, |event| event.modifierFlags());
        let modifiers = Modifiers {
            shift: selector == sel!(insertBacktab:) || flags.contains(NSEventModifierFlags::Shift),
            platform: flags.contains(NSEventModifierFlags::Command),
            control: flags.contains(NSEventModifierFlags::Control),
            alt: flags.contains(NSEventModifierFlags::Option),
            ..Default::default()
        };
        let key = if selector == sel!(cancelOperation:) {
            "escape"
        } else if selector == sel!(insertTab:) || selector == sel!(insertBacktab:) {
            "tab"
        } else if selector == sel!(insertNewline:) && (!multi || self.submit && !modifiers.shift) {
            "enter"
        } else if self.arrows && selector == sel!(moveUp:) {
            "up"
        } else if self.arrows && selector == sel!(moveDown:) {
            "down"
        } else {
            return false;
        };
        self.send.send(Event::Key(key, modifiers))
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SchistTextInputDelegate"]
    #[ivars = Callbacks]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSTextFieldDelegate for Delegate {}
    unsafe impl NSControlTextEditingDelegate for Delegate {
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, note: &NSNotification) {
            if let Some(editor) = note
                .object()
                .and_then(|o| o.downcast::<NSTextField>().ok())
                .and_then(|field| field.currentEditor())
            {
                self.ivars().changed(&editor);
            }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        unsafe fn field_command(&self, _: &NSControl, view: &NSTextView, selector: Sel) -> bool {
            self.ivars().command(view, selector, false)
        }
    }

    unsafe impl NSTextDelegate for Delegate {
        #[unsafe(method(textDidChange:))]
        fn paragraph_changed(&self, note: &NSNotification) {
            if let Some(view) = note.object().and_then(|o| o.downcast::<NSTextView>().ok()) {
                self.ivars().changed(&view);
            }
        }
    }

    unsafe impl NSTextViewDelegate for Delegate {
        #[unsafe(method(textView:doCommandBySelector:))]
        unsafe fn paragraph_command(&self, view: &NSTextView, selector: Sel) -> bool {
            self.ivars().command(view, selector, true)
        }
    }
);

fn host_view(window: &Window) -> Option<&NSView> {
    MainThreadMarker::new()?;
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: the borrowed AppKit handle guarantees a live NSView during
    // this window borrow. All use, including destruction, is on the UI thread.
    Some(unsafe { &*handle.ns_view.cast::<NSView>().as_ptr() })
}

pub(crate) fn supported(window: &Window) -> bool {
    host_view(window).is_some_and(|v| v.window().is_some())
}

#[derive(Clone)]
enum Editor {
    Line(Retained<NSTextField>),
    Paragraph(Retained<NSTextView>),
}

impl Editor {
    fn view(&self) -> &NSView {
        match self {
            Self::Line(v) => v,
            Self::Paragraph(v) => v,
        }
    }

    fn text_view(&self) -> Option<Retained<NSTextView>> {
        match self {
            Self::Line(field) => field.currentEditor()?.downcast::<NSTextView>().ok(),
            Self::Paragraph(view) => Some(view.clone()),
        }
    }
}

/// GPUI also receives performKeyEquivalent: for its view's descendants.
/// Route the standard editing commands to the actual first responder
/// before a key binding can change the document behind the text field.
fn edit_command(editor: &NSTextView, key: &gpui::Keystroke) -> bool {
    let modifiers = key.modifiers;
    if !modifiers.platform || modifiers.control || modifiers.alt {
        return false;
    }
    // SAFETY: these are the ordinary AppKit action methods. nil is a
    // valid sender for a command issued by a keyboard shortcut.
    match key.key.as_str() {
        "a" if !modifiers.shift => unsafe { editor.selectAll(None) },
        "c" if !modifiers.shift => unsafe { editor.copy(None) },
        "x" if !modifiers.shift => unsafe { editor.cut(None) },
        "v" if !modifiers.shift => unsafe { editor.pasteAsPlainText(None) },
        "z" => {
            if let Some(manager) = editor.undoManager() {
                if modifiers.shift && manager.canRedo() {
                    manager.redo();
                } else if !modifiers.shift && manager.canUndo() {
                    manager.undo();
                }
            }
        }
        _ => return false,
    }
    true
}

pub(super) struct Control {
    _shortcuts: gpui::Subscription,
    clip: Retained<NSView>,
    editor: Editor,
    // AppKit's delegate references are weak.
    _delegate: Retained<Delegate>,
    last: super::Previous,
}

impl Control {
    pub(super) fn new(window: &Window, field: &Field, send: Sender, cx: &mut gpui::App) -> Self {
        let host = host_view(window).expect("native editing requires an AppKit window");
        let mtm = host.mtm();
        let delegate = Delegate::alloc(mtm).set_ivars(Callbacks {
            send,
            submit: field.submit,
            arrows: field.arrows,
        });
        // SAFETY: normal NSObject initialization, with the ivars above.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        let clip = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        clip.setClipsToBounds(true);
        let text = NSString::from_str(&field.text);
        let editor = if field.multiline {
            let view = NSTextView::initWithFrame(NSTextView::alloc(mtm), NSRect::ZERO);
            view.setRichText(false);
            view.setAllowsUndo(true);
            view.setDrawsBackground(false);
            view.setVerticallyResizable(false);
            view.setHorizontallyResizable(false);
            view.setString(&text);
            view.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            Editor::Paragraph(view)
        } else {
            let view = NSTextField::textFieldWithString(&text, mtm);
            view.setUsesSingleLineMode(true);
            view.setBezeled(false);
            view.setBordered(false);
            view.setDrawsBackground(false);
            if let Some(cell) = view.cell() {
                cell.setScrollable(true);
            }
            if let Some(placeholder) = &field.placeholder {
                view.setPlaceholderString(Some(&NSString::from_str(placeholder)));
            }
            if field.align_end {
                view.setAlignment(NSTextAlignment::Right);
            }
            // SAFETY: Control owns the delegate and clears it before drop.
            unsafe { view.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
            Editor::Line(view)
        };
        if let Some(label) = &field.label {
            editor
                .view()
                .setAccessibilityLabel(Some(&NSString::from_str(label)));
        }
        clip.addSubview(editor.view());
        host.addSubview(&clip);
        let target = editor.clone();
        let shortcuts = cx.intercept_keystrokes(move |event, window, cx| {
            let Some(editor) = target.text_view() else {
                return;
            };
            let Some(first) = host_view(window)
                .and_then(NSView::window)
                .and_then(|owner| owner.firstResponder())
            else {
                return;
            };
            if std::ptr::eq(&*first, editor.as_ref()) && edit_command(&editor, &event.keystroke) {
                cx.stop_propagation();
            }
        });
        Self {
            _shortcuts: shortcuts,
            clip,
            editor,
            _delegate: delegate,
            last: None,
        }
    }

    pub(super) fn update(
        &mut self,
        field: &Field,
        bounds: Bounds<Pixels>,
        visible: Bounds<Pixels>,
        font: Pixels,
        window: &Window,
    ) {
        let Some(host) = host_view(window) else {
            return;
        };
        let Some(owner) = host.window() else { return };
        let pixels = |p: Pixels| f64::from(f32::from(p));
        let rect = |b: Bounds<Pixels>| {
            let y = if host.isFlipped() {
                pixels(b.top())
            } else {
                host.bounds().size.height - pixels(b.bottom())
            };
            NSRect::new(
                NSPoint::new(pixels(b.left()), y),
                NSSize::new(pixels(b.size.width).max(0.), pixels(b.size.height).max(0.)),
            )
        };
        let frame = rect(visible);
        let mut inner = rect(bounds);
        inner.origin.x -= frame.origin.x;
        inner.origin.y -= frame.origin.y;
        self.clip.setFrame(frame);
        self.editor.view().setFrame(inner);
        let color = |n: u32| {
            let c = |shift| ((n >> shift) & 255u32) as f64 / 255.;
            NSColor::colorWithSRGBRed_green_blue_alpha(c(16), c(8), c(0), 1.)
        };
        let text_color = color(field.colors.text);
        let font = NSFont::systemFontOfSize(pixels(font));
        if self.last.is_none() {
            match &self.editor {
                Editor::Line(view) => {
                    view.setFont(Some(&font));
                    view.setTextColor(Some(&text_color));
                }
                Editor::Paragraph(view) => {
                    view.setFont(Some(&font));
                    view.setTextColor(Some(&text_color));
                }
            }
            owner.makeFirstResponder(Some(self.editor.view()));
        }
        if let Some(editor) = self.editor.text_view() {
            if editor.hasMarkedText() {
                return;
            }
            if self.last.is_none() {
                editor.setAllowsUndo(true);
                editor.setInsertionPointColor(Some(&text_color));
                if !field.multiline {
                    editor.setAutomaticQuoteSubstitutionEnabled(false);
                    editor.setAutomaticDashSubstitutionEnabled(false);
                    editor.setAutomaticSpellingCorrectionEnabled(false);
                }
            }
            // Never reset an unchanged selection. Mouse drags, composition
            // and Undo belong to AppKit across unrelated GPUI redraws.
            let changed = editor.string().to_string().as_str() != field.text.as_ref();
            if changed {
                editor.setString(&NSString::from_str(&field.text));
            }
            if changed || super::sync_selection(&self.last, &field.text, &field.selection) {
                let selected = if self.last.is_none() && field.select_on_focus {
                    0..field.text.encode_utf16().count()
                } else {
                    to_native(&field.text, &field.selection)
                };
                editor.setSelectedRange(NSRange::new(selected.start, selected.len()));
            }
            self.last = Some((field.text.clone(), field.selection.clone()));
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        match &self.editor {
            // SAFETY: disconnect before the delegate is released.
            Editor::Line(view) => unsafe { view.setDelegate(None) },
            Editor::Paragraph(view) => view.setDelegate(None),
        }
        if let (Some(window), Some(editor)) = (self.clip.window(), self.editor.text_view()) {
            if window
                .firstResponder()
                .is_some_and(|first| std::ptr::eq(&*first, editor.as_ref()))
            {
                window.makeFirstResponder(window.contentView().as_deref().map(|v| v.as_ref()));
            }
        }
        self.clip.removeFromSuperview();
    }
}
