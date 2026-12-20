//! Android owns the EditText on its UI thread. GPUI and its field handler
//! live on NativeActivity's Rust thread. Only owned events cross the queue.
use super::{from_native, to_native, Event, Field, Previous, Sender};
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui::{Bounds, Modifiers, Pixels, Window};
use jni::{
    jni_sig, jni_str,
    objects::{JClass, JObject, JString, JValue},
    refs::Global,
    Env, EnvUnowned, JavaVM, NativeMethod,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        atomic::{AtomicI64, Ordering},
        Mutex, OnceLock,
    },
};

struct Active {
    id: i64,
    tx: UnboundedSender<(i64, Event)>,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
static NEXT_ID: AtomicI64 = AtomicI64::new(1);

fn with_activity(f: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<()>) -> bool {
    let Some(app) = gpui::android::app() else {
        return false;
    };
    // SAFETY: AndroidApp holds the VM and the activity's global reference
    // for the duration of the call. No local references escape the frame.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jni::sys::jobject;
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { env.as_cast_raw::<Global<JObject<'static>>>(&activity)? };
        let result = f(env, &activity);
        if env.exception_check() {
            env.exception_clear();
        }
        result
    })
    .is_ok()
}

pub(crate) fn supported(_: &Window) -> bool {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        with_activity(|env, activity| {
            let class = env.get_object_class(activity)?;
            // SAFETY: SchistActivity.textFieldEvent is a static method with
            // exactly the signature below. The callback is valid for the VM's life.
            unsafe {
                let callback = NativeMethod::from_raw_parts(
                    jni_str!("textFieldEvent"),
                    jni_str!("(JJLjava/lang/String;IIIZ)V"),
                    event as *mut std::ffi::c_void,
                );
                env.register_native_methods(class, &[callback])
            }
        })
    })
}

extern "system" fn event<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    id: i64,
    revision: i64,
    text: JString<'local>,
    start: i32,
    end: i32,
    key: i32,
    shift: bool,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(field) = active.as_ref().filter(|f| f.id == id) else {
            return Ok(());
        };
        let event = if key == 0 {
            let start = start.max(0) as usize;
            let end = end.max(0) as usize;
            Event::Input(from_native(
                text.try_to_string(env)?,
                start.min(end)..start.max(end),
            ))
        } else {
            // KeyEvent.KEYCODE_* from the platform keyboard.
            let key = match key {
                66 => "enter",
                111 => "escape",
                61 => "tab",
                19 => "up",
                20 => "down",
                _ => return Ok(()),
            };
            Event::Key(
                key,
                Modifiers {
                    shift,
                    ..Default::default()
                },
            )
        };
        let _ = field.tx.unbounded_send((revision, event));
        Ok(())
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

pub(super) struct Control {
    id: i64,
    revision: Rc<Cell<i64>>,
    _relay: gpui::Task<()>,
    last: Previous,
    layout: Option<([i32; 12], i64)>,
}

impl Control {
    pub(super) fn new(_: &Window, _: &Field, send: Sender, cx: &mut gpui::App) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let (tx, mut events) = unbounded();
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Active { id, tx });
        let revision = Rc::new(Cell::new(0));
        let current = revision.clone();
        let relay = cx.spawn(async move |_| {
            while let Some((revision, event)) = events.next().await {
                current.set(revision);
                send.send(event);
            }
        });
        Self {
            id,
            revision,
            _relay: relay,
            last: None,
            layout: None,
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
        let px = |value: Pixels| (f32::from(value) * window.scale_factor()).round() as i32;
        let flags = i32::from(field.multiline)
            | (i32::from(field.submit) << 1)
            | (i32::from(field.arrows) << 2)
            | (i32::from(field.align_end) << 3);
        // Physical pixels, matching the NativeActivity surface. Keep in
        // sync with SchistTextField.update. Only post changed layouts.
        let layout = [
            px(bounds.left()),
            px(bounds.top()),
            px(bounds.size.width),
            px(bounds.size.height),
            px(visible.left()),
            px(visible.top()),
            px(visible.size.width),
            px(visible.size.height),
            px(font),
            field.colors.text as i32,
            field.colors.placeholder as i32,
            flags,
        ];
        let revision = self.revision.get();
        if self.layout == Some((layout, revision))
            && self.last.as_ref().is_some_and(|(text, selection)| {
                text == &field.text && selection == &field.selection
            })
        {
            return;
        }
        let selection = if self.last.is_none() && field.select_on_focus {
            0..field.text.encode_utf16().count()
        } else {
            to_native(&field.text, &field.selection)
        };
        let reset = super::sync_selection(&self.last, &field.text, &field.selection);
        if with_activity(|env, activity| {
            let text = env.new_string(field.text.as_ref())?;
            let label = env.new_string(field.label.as_ref().map_or("", |v| v.as_ref()))?;
            let hint = env.new_string(field.placeholder.as_ref().map_or("", |v| v.as_ref()))?;
            let frame = env.new_int_array(layout.len())?;
            frame.set_region(env, 0, &layout)?;
            env.call_method(
                activity, jni_str!("updateTextField"),
                jni_sig!((id: long, revision: long, text: JString, label: JString, hint: JString, start: int, end: int, reset: boolean, frame: [int])),
                &[JValue::Long(self.id), JValue::Long(revision), JValue::Object(&text), JValue::Object(&label),
                  JValue::Object(&hint), JValue::Int(selection.start as i32), JValue::Int(selection.end as i32),
                  JValue::Bool(reset), JValue::Object(&frame)],
            )?;
            Ok(())
        }) {
            self.layout = Some((layout, revision));
            self.last = Some((field.text.clone(), field.selection.clone()));
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        {
            let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            if active.as_ref().is_some_and(|f| f.id == self.id) {
                *active = None;
            }
        }
        with_activity(|env, activity| {
            env.call_method(
                activity,
                jni_str!("closeTextField"),
                jni_sig!((id: long)),
                &[JValue::Long(self.id)],
            )?;
            Ok(())
        });
    }
}
