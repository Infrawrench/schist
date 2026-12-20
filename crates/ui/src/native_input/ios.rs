//! Inline UIKit fields beside the GPUI Metal surface. UIKit owns the
//! software keyboard, selection handles, marked text and editing menu.
use super::{from_native, to_native, Event, Field, Sender};
use gpui::{Bounds, Modifiers, Pixels, Window};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRange, NSRect, NSSize, NSString};
use objc2_ui_kit::{
    NSObjectUIAccessibility, NSTextAlignment, UIColor, UIControlEvents, UIEdgeInsets, UIFont,
    UIKeyboardType, UIReturnKeyType, UIScrollViewDelegate, UITextAutocapitalizationType,
    UITextAutocorrectionType, UITextField, UITextFieldDelegate, UITextInput, UITextInputTraits,
    UITextView, UITextViewDelegate, UIView,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

struct Callbacks {
    send: Sender,
    submit: bool,
}

impl Callbacks {
    fn changed(&self, line: &(impl UITextInput + objc2::Message), text: String) {
        if line.markedTextRange().is_some() {
            return;
        }
        let range = if let Some(range) = line.selectedTextRange() {
            let first = line.beginningOfDocument();
            let start = line.offsetFromPosition_toPosition(&first, &range.start());
            let end = line.offsetFromPosition_toPosition(&first, &range.end());
            start.max(0) as usize..end.max(0) as usize
        } else {
            let end = text.encode_utf16().count();
            end..end
        };
        self.send.send(Event::Input(from_native(text, range)));
    }

    fn commit(&self) -> bool {
        self.send.send(Event::Key("enter", Modifiers::default()))
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SchistUIKitTextDelegate"]
    #[ivars = Callbacks]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl UIScrollViewDelegate for Delegate {}
    unsafe impl UITextFieldDelegate for Delegate {
        #[unsafe(method(textFieldShouldReturn:))]
        fn should_return(&self, view: &UITextField) -> bool {
            if view.markedTextRange().is_none() {
                self.ivars().commit();
            }
            false
        }
    }

    unsafe impl UITextViewDelegate for Delegate {
        #[unsafe(method(textViewDidChange:))]
        fn paragraph_changed(&self, view: &UITextView) {
            self.ivars().changed(view, view.text().to_string());
        }

        #[unsafe(method(textView:shouldChangeTextInRange:replacementText:))]
        fn replace(&self, view: &UITextView, _: NSRange, text: &NSString) -> bool {
            !(self.ivars().submit && view.markedTextRange().is_none()
                && text.to_string() == "\n" && self.ivars().commit())
        }
    }

    impl Delegate {
        #[unsafe(method(schistFieldChanged:))]
        fn line_changed(&self, line: &UITextField) {
            self.ivars().changed(line, line.text().map(|s| s.to_string()).unwrap_or_default());
        }
    }
);

fn select(v: &(impl UITextInput + objc2::Message), selection: std::ops::Range<usize>) {
    let first = v.beginningOfDocument();
    if let (Some(start), Some(end)) = (
        v.positionFromPosition_offset(&first, selection.start as isize),
        v.positionFromPosition_offset(&first, selection.end as isize),
    ) {
        if let Some(range) = v.textRangeFromPosition_toPosition(&start, &end) {
            v.setSelectedTextRange(Some(&range));
        }
    }
}

fn host_view(window: &Window) -> Option<&UIView> {
    MainThreadMarker::new()?;
    let RawWindowHandle::UiKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: the window handle borrows its UIView on the main thread.
    Some(unsafe { &*handle.ui_view.cast::<UIView>().as_ptr() })
}

pub(crate) fn supported(window: &Window) -> bool {
    host_view(window).is_some_and(|view| view.window().is_some())
}

enum Editor {
    Line(Retained<UITextField>),
    Paragraph(Retained<UITextView>),
}

impl Editor {
    fn view(&self) -> &UIView {
        match self {
            Self::Line(view) => view,
            Self::Paragraph(view) => view,
        }
    }
}

pub(super) struct Control {
    clip: Retained<UIView>,
    editor: Editor,
    delegate: Retained<Delegate>,
    last: super::Previous,
}

impl Control {
    pub(super) fn new(window: &Window, field: &Field, send: Sender, _: &mut gpui::App) -> Self {
        let host = host_view(window).expect("native editing requires a UIKit window");
        let mtm = host.mtm();
        let delegate = Delegate::alloc(mtm).set_ivars(Callbacks {
            send,
            submit: field.submit,
        });
        // SAFETY: the superclass is NSObject and the ivars are initialized.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        let clip = UIView::initWithFrame(UIView::alloc(mtm), NSRect::ZERO);
        clip.setClipsToBounds(true);
        let editor = if field.multiline {
            let view = UITextView::initWithFrame(UITextView::alloc(mtm), NSRect::ZERO);
            view.setAllowsEditingTextAttributes(false);
            view.setTextContainerInset(UIEdgeInsets {
                top: 0.,
                left: 0.,
                bottom: 0.,
                right: 0.,
            });
            if field.submit {
                view.setReturnKeyType(UIReturnKeyType::Done);
            }
            // SAFETY: Control retains the delegate until after disconnection.
            unsafe { view.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
            Editor::Paragraph(view)
        } else {
            let view = UITextField::initWithFrame(UITextField::alloc(mtm), NSRect::ZERO);
            view.setAutocapitalizationType(UITextAutocapitalizationType::None);
            view.setAutocorrectionType(UITextAutocorrectionType::No);
            view.setReturnKeyType(if field.arrows {
                UIReturnKeyType::Search
            } else {
                UIReturnKeyType::Done
            });
            if let Some(placeholder) = &field.placeholder {
                view.setPlaceholder(Some(&NSString::from_str(placeholder)));
            }
            if field.align_end {
                view.setTextAlignment(NSTextAlignment::Right);
                view.setKeyboardType(UIKeyboardType::NumbersAndPunctuation);
            }
            view.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // SAFETY: the selector accepts one UITextField sender. The target
            // stays alive until it is removed in Control::drop.
            unsafe {
                view.addTarget_action_forControlEvents(
                    Some(&delegate),
                    sel!(schistFieldChanged:),
                    UIControlEvents::EditingChanged,
                );
            }
            Editor::Line(view)
        };
        editor
            .view()
            .setBackgroundColor(Some(&UIColor::clearColor()));
        if let Some(label) = &field.label {
            editor
                .view()
                .setAccessibilityLabel(Some(&NSString::from_str(label)), mtm);
        }
        clip.addSubview(editor.view());
        host.addSubview(&clip);
        Self {
            clip,
            editor,
            delegate,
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
        let point = |p: Pixels| f32::from(p) as f64;
        let rect = |b: Bounds<Pixels>| {
            NSRect::new(
                NSPoint::new(point(b.left()), point(b.top())),
                NSSize::new(point(b.size.width).max(0.), point(b.size.height).max(0.)),
            )
        };
        let outer = rect(visible);
        let mut inner = rect(bounds);
        inner.origin.x -= outer.origin.x;
        inner.origin.y -= outer.origin.y;
        self.clip.setFrame(outer);
        self.editor.view().setFrame(inner);
        if self.last.is_none() {
            let font = UIFont::systemFontOfSize(point(font));
            let c = |shift| ((field.colors.text >> shift) & 255u32) as f64 / 255.;
            let color = UIColor::colorWithRed_green_blue_alpha(c(16), c(8), c(0), 1.);
            match &self.editor {
                Editor::Line(v) => {
                    v.setFont(Some(&font));
                    v.setTextColor(Some(&color));
                }
                Editor::Paragraph(v) => {
                    v.setFont(Some(&font));
                    v.setTextColor(Some(&color));
                }
            }
            if !self.editor.view().becomeFirstResponder() {
                return;
            }
        }
        let selection = if self.last.is_none() && field.select_on_focus {
            0..field.text.encode_utf16().count()
        } else {
            to_native(&field.text, &field.selection)
        };
        let reset = super::sync_selection(&self.last, &field.text, &field.selection);
        match &self.editor {
            Editor::Line(v) => {
                if v.markedTextRange().is_some() {
                    return;
                }
                let changed =
                    v.text().map(|s| s.to_string()).unwrap_or_default() != field.text.as_ref();
                if changed {
                    v.setText(Some(&NSString::from_str(&field.text)));
                }
                if changed || reset {
                    select(&**v, selection);
                }
            }
            Editor::Paragraph(v) => {
                if v.markedTextRange().is_some() {
                    return;
                }
                let changed = v.text().to_string() != field.text.as_ref();
                if changed {
                    v.setText(Some(&NSString::from_str(&field.text)));
                }
                if changed || reset {
                    select(&**v, selection);
                }
            }
        }
        self.last = Some((field.text.clone(), field.selection.clone()));
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        // SAFETY: clear the same action and weak delegate we installed above.
        unsafe {
            match &self.editor {
                Editor::Line(v) => {
                    v.removeTarget_action_forControlEvents(
                        Some(&self.delegate),
                        Some(sel!(schistFieldChanged:)),
                        UIControlEvents::EditingChanged,
                    );
                    v.setDelegate(None);
                }
                Editor::Paragraph(v) => v.setDelegate(None),
            }
        }
        self.editor.view().resignFirstResponder();
        self.clip.removeFromSuperview();
    }
}
