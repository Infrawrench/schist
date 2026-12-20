//! Win32 EDIT, hosted by a borderless window owned by the GPUI window.
//! GPUI's DirectComposition visual covers regular child HWNDs. The owned
//! host clips the text to its visible area and moves with the main window.
//! It never floats above other applications.
use super::{windows_text, Event, Field, Previous, Sender};
use gpui::{Bounds, Modifiers, Pixels, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ptr::{null, null_mut},
    rc::{Rc, Weak},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{
            ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, SetBkColor, SetTextColor,
            CLEARTYPE_QUALITY, DEFAULT_CHARSET, FW_NORMAL, HBRUSH, HFONT,
        },
        UI::{
            Controls::{
                EM_GETSEL, EM_SCROLLCARET, EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETMARGINS,
                EM_SETSEL,
            },
            Input::KeyboardAndMouse::{
                GetFocus, GetKeyState, SetFocus, VK_A, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_MENU,
                VK_RETURN, VK_SHIFT, VK_TAB, VK_UP,
            },
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

// A subclass can receive a nested message, even one that tears down a
// field. Look up a strong reference for this call and release the map
// borrow before entering Win32. No Rust references cross the ABI.
thread_local! {
    static FIELDS: RefCell<HashMap<usize, Weak<Editor>>> = RefCell::default();
    static UNAVAILABLE: Cell<bool> = const { Cell::new(false) };
}

fn owner(window: &Window) -> Option<HWND> {
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    Some(handle.hwnd.get() as HWND)
}

pub(crate) fn supported(window: &Window) -> bool {
    !UNAVAILABLE.get() && owner(window).is_some()
}

fn colorref(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

fn wide_string(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

#[derive(Default, Clone, Copy, PartialEq)]
struct Frame {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Frame {
    fn new(bounds: Bounds<Pixels>, scale: f32) -> Self {
        let px = |value: Pixels| (f32::from(value) * scale).round() as i32;
        Self {
            x: px(bounds.left()),
            y: px(bounds.top()),
            width: px(bounds.right()) - px(bounds.left()),
            height: px(bounds.bottom()) - px(bounds.top()),
        }
    }
}

struct Editor {
    owner: HWND,
    host: HWND,
    edit: HWND,
    send: Sender,
    multiline: bool,
    submit: bool,
    arrows: bool,
    text: u32,
    background: u32,
    brush: HBRUSH,
    font: Cell<HFONT>,
    frame: Cell<Frame>,
    composing: Cell<bool>,
    updating: Cell<bool>,
    changed: Cell<bool>,
    alive: Cell<bool>,
}

impl Editor {
    fn create(owner: HWND, field: &Field, send: Sender) -> Option<Rc<Self>> {
        let label = field.label.as_ref().map(|label| wide_string(label));
        let mut style = if field.multiline {
            ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN
        } else {
            ES_AUTOHSCROLL
        };
        if field.align_end {
            style |= ES_RIGHT;
        }
        // SAFETY: all HWNDs here and below are created, used and destroyed
        // on their owner's thread. Strings live through the synchronous calls.
        unsafe {
            let host = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                label.as_ref().map_or(null(), |label| label.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                0,
                0,
                owner,
                null_mut(),
                null_mut(),
                null(),
            );
            if host.is_null() {
                return None;
            }
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                null(),
                WS_CHILD | WS_VISIBLE | style as u32,
                0,
                0,
                0,
                0,
                host,
                null_mut(),
                null_mut(),
                null(),
            );
            if edit.is_null() {
                DestroyWindow(host);
                return None;
            }
            let background = colorref(field.colors.bg);
            let editor = Rc::new(Self {
                owner,
                host,
                edit,
                send,
                multiline: field.multiline,
                submit: field.submit,
                arrows: field.arrows,
                text: colorref(field.colors.text),
                background,
                brush: CreateSolidBrush(background),
                font: Cell::new(null_mut()),
                frame: Cell::default(),
                composing: Cell::new(false),
                updating: Cell::new(false),
                changed: Cell::new(false),
                alive: Cell::new(true),
            });
            let id = editor.id();
            FIELDS.with_borrow_mut(|map| map.insert(id, Rc::downgrade(&editor)));
            for hwnd in [owner, host, edit] {
                if SetWindowSubclass(hwnd, Some(message), id, 0) == 0 {
                    return None;
                }
            }
            // Remove the standard control's small default edit limit.
            SendMessageW(edit, EM_SETLIMITTEXT, 0, 0);
            if let Some(hint) = &field.placeholder {
                SendMessageW(
                    edit,
                    EM_SETCUEBANNER,
                    1,
                    wide_string(hint).as_ptr() as LPARAM,
                );
            }
            Some(editor)
        }
    }

    fn id(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }

    fn place(&self) {
        let r = self.frame.get();
        if !self.alive.get() || r.width <= 0 || r.height <= 0 {
            return;
        }
        let mut point = POINT { x: r.x, y: r.y };
        // SAFETY: the host is owned by this live owner. Its origin is in
        // screen pixels even on a secondary display with a negative origin.
        unsafe {
            if ClientToScreen(self.owner, &mut point) != 0 {
                SetWindowPos(
                    self.host,
                    null_mut(),
                    point.x,
                    point.y,
                    r.width,
                    r.height,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
            }
        }
    }

    fn read(&self) -> Vec<u16> {
        // SAFETY: the reported size excludes the terminating NUL.
        unsafe {
            let size = GetWindowTextLengthW(self.edit).saturating_add(1);
            let mut units = vec![0; size as usize];
            let count = GetWindowTextW(self.edit, units.as_mut_ptr(), size);
            units.truncate(count as usize);
            units
        }
    }

    fn input(&self) {
        if self.updating.get() || self.composing.get() || !self.alive.get() {
            return;
        }
        let (mut start, mut end) = (0u32, 0u32);
        // SAFETY: EDIT writes full-width offsets to these two DWORDs.
        unsafe {
            SendMessageW(
                self.edit,
                EM_GETSEL,
                (&mut start as *mut u32) as WPARAM,
                (&mut end as *mut u32) as LPARAM,
            );
        }
        self.changed.set(true);
        let change = windows_text::decode(&self.read(), start as usize..end as usize);
        self.send.send(Event::Input(change));
    }

    fn key(&self, key: u16) -> bool {
        if self.composing.get() {
            return false;
        }
        // SAFETY: read virtual keys from the UI thread's input queue.
        let pressed = |k: u16| unsafe { GetKeyState(k as i32) < 0 };
        let modifiers = Modifiers {
            shift: pressed(VK_SHIFT),
            control: pressed(VK_CONTROL),
            alt: pressed(VK_MENU),
            ..Default::default()
        };
        let name = match key {
            VK_ESCAPE => "escape",
            VK_TAB => "tab",
            VK_RETURN if !self.multiline || (self.submit && !modifiers.shift) => "enter",
            VK_UP if self.arrows => "up",
            VK_DOWN if self.arrows => "down",
            VK_A if modifiers.control && !modifiers.alt => {
                // SAFETY: -1 is the standard end-of-text sentinel.
                unsafe { SendMessageW(self.edit, EM_SETSEL, 0, -1) };
                return true;
            }
            _ => return false,
        };
        self.send.send(Event::Key(name, modifiers))
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let id = self.id();
        let _ = FIELDS.try_with(|map| map.borrow_mut().remove(&id));
        // SAFETY: uninstall our callbacks before destroying the host and
        // its child. The owner destroys owned windows automatically on exit.
        unsafe {
            RemoveWindowSubclass(self.owner, Some(message), id);
            if self.alive.get() {
                RemoveWindowSubclass(self.edit, Some(message), id);
                RemoveWindowSubclass(self.host, Some(message), id);
                if GetFocus() == self.edit {
                    SetFocus(self.owner);
                }
                DestroyWindow(self.host);
            }
            if !self.font.get().is_null() {
                DeleteObject(self.font.get());
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
        }
    }
}

unsafe extern "system" fn message(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let editor = FIELDS
        .try_with(|map| map.borrow().get(&id).and_then(Weak::upgrade))
        .ok()
        .flatten();
    // SAFETY: comctl32 calls us on the installing thread, with valid
    // arguments for this message. Unhandled messages are forwarded once.
    unsafe {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(message), id);
            if let Some(editor) = &editor {
                editor.alive.set(false);
            }
        }
        let Some(e) = editor.filter(|e| e.alive.get()) else {
            return DefSubclassProc(hwnd, msg, w, l);
        };
        if hwnd == e.owner && msg == WM_WINDOWPOSCHANGED {
            let result = DefSubclassProc(hwnd, msg, w, l);
            e.place();
            return result;
        }
        if hwnd == e.host {
            match msg {
                WM_COMMAND if (w >> 16) as u32 == EN_CHANGE && l as HWND == e.edit => {
                    e.input();
                    return 0;
                }
                WM_CTLCOLOREDIT if !e.brush.is_null() => {
                    SetTextColor(w as _, e.text);
                    SetBkColor(w as _, e.background);
                    return e.brush as LRESULT;
                }
                WM_CLOSE => {
                    PostMessageW(e.owner, WM_CLOSE, 0, 0);
                    return 0;
                }
                _ => {}
            }
        } else if hwnd == e.edit {
            match msg {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if msg == WM_KEYDOWN && e.key(w as u16) {
                        return 0;
                    }
                    // GPUI translates keys in its own window procedure,
                    // not in its message pump. Produce WM_CHAR for EDIT.
                    TranslateMessage(&MSG {
                        hwnd,
                        message: msg,
                        wParam: w,
                        lParam: l,
                        ..MSG::default()
                    });
                }
                WM_IME_STARTCOMPOSITION => e.composing.set(true),
                WM_IME_ENDCOMPOSITION => {
                    let result = DefSubclassProc(hwnd, msg, w, l);
                    e.composing.set(false);
                    e.input();
                    return result;
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL if !e.multiline => {
                    PostMessageW(e.owner, msg, w, l);
                    return 0;
                }
                _ => {}
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub(super) struct Control {
    editor: Option<Rc<Editor>>,
    last: Previous,
    inner: Frame,
    font_height: i32,
}

impl Control {
    pub(super) fn new(window: &Window, field: &Field, send: Sender, cx: &mut gpui::App) -> Self {
        let editor = owner(window).and_then(|owner| Editor::create(owner, field, send));
        if editor.is_none() {
            // Do not leave a blank field when the desktop is out of handles.
            UNAVAILABLE.set(true);
            cx.defer(|cx| cx.refresh_windows());
        }
        Self {
            editor,
            last: None,
            inner: Frame::default(),
            font_height: 0,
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
        let Some(e) = self.editor.as_ref().filter(|e| e.alive.get()) else {
            return;
        };
        let scale = window.scale_factor();
        let mut outer = Frame::new(visible, scale);
        let mut inner = Frame::new(bounds, scale);
        let font_height = (f32::from(font) * scale).round().max(1.) as i32;
        if !e.multiline {
            // Center the line without exposing a strip of the host above it.
            let inset = ((inner.height - (font_height * 5 / 4)) / 2).max(0);
            inner.y += inset;
            inner.height -= inset;
            let clipped = (inner.y - outer.y).max(0);
            outer.y += clipped;
            outer.height -= clipped;
        }
        inner.x -= outer.x;
        inner.y -= outer.y;
        let previous = e.frame.replace(outer);
        let was_hidden = previous.width <= 0 || previous.height <= 0;
        // SAFETY: all positions are physical pixels. The edit control
        // borrows the GDI font until the next WM_SETFONT or destruction.
        unsafe {
            if outer.width <= 0 || outer.height <= 0 {
                if !was_hidden {
                    ShowWindow(e.host, SW_HIDE);
                }
                return;
            }
            if font_height != self.font_height {
                let font = CreateFontW(
                    -font_height,
                    0,
                    0,
                    0,
                    FW_NORMAL as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    w!("Segoe UI"),
                );
                if !font.is_null() {
                    SendMessageW(e.edit, WM_SETFONT, font as WPARAM, 1);
                    let old = e.font.replace(font);
                    if !old.is_null() {
                        DeleteObject(old);
                    }
                    SendMessageW(
                        e.edit,
                        EM_SETMARGINS,
                        (EC_LEFTMARGIN | EC_RIGHTMARGIN) as WPARAM,
                        0,
                    );
                    self.font_height = font_height;
                }
            }
            if self.inner != inner {
                SetWindowPos(
                    e.edit,
                    null_mut(),
                    inner.x,
                    inner.y,
                    inner.width,
                    inner.height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                self.inner = inner;
            }
            if !e.composing.get() {
                let dirty = e.changed.replace(false);
                if dirty
                    || self.last.as_ref().is_none_or(|(text, selection)| {
                        text != &field.text || selection != &field.selection
                    })
                {
                    let (mut text, mut selection) =
                        windows_text::encode(&field.text, &field.selection);
                    if self.last.is_none() && field.select_on_focus {
                        selection = 0..text.len();
                    }
                    let replace = e.read() != text;
                    if replace {
                        text.push(0);
                        e.updating.set(true);
                        SetWindowTextW(e.edit, text.as_ptr());
                        e.updating.set(false);
                    }
                    if replace || super::sync_selection(&self.last, &field.text, &field.selection) {
                        SendMessageW(e.edit, EM_SETSEL, selection.start, selection.end as LPARAM);
                        SendMessageW(e.edit, EM_SCROLLCARET, 0, 0);
                    }
                    self.last = Some((field.text.clone(), field.selection.clone()));
                }
            }
            if outer != previous {
                e.place();
            }
            if was_hidden {
                SetFocus(e.edit);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Controls::EM_REPLACESEL;

    #[test]
    fn edit_notifies_the_model_and_retires_with_its_owner() {
        let (channel, mut events) = futures::channel::mpsc::unbounded();
        let send = Sender {
            channel,
            pending: Rc::default(),
        };
        let field = Field {
            text: "".into(),
            selection: 0..0,
            select_on_focus: false,
            label: None,
            placeholder: None,
            multiline: true,
            submit: false,
            arrows: false,
            align_end: false,
            colors: Default::default(),
        };
        // SAFETY: this test owns the three hidden windows on one thread.
        // No input is sent to the user's desktop or the clipboard.
        unsafe {
            let owner = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                100,
                50,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!owner.is_null());
            let e = Editor::create(owner, &field, send).unwrap();
            SendMessageW(e.edit, EM_REPLACESEL, 1, w!("A🪨\r\nB") as LPARAM);
            let Event::Input(change) = events.try_recv().expect("missing EN_CHANGE") else {
                panic!("expected an EDIT change");
            };
            assert_eq!(change.text, "A🪨\nB");
            assert_eq!(change.selection, change.text.len()..change.text.len());
            let id = e.id();
            DestroyWindow(owner);
            assert!(!e.alive.get());
            drop(e);
            assert!(!FIELDS.with_borrow(|fields| fields.contains_key(&id)));
        }
    }
}
