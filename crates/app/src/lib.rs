//! Schist — a plugin-first image editor on GPUI.
//!
//! This crate assembles the app; editor and services live in separate crates.
//! `src/main.rs` is the one-line executable
//! that calls [`main`]. Android has no executable: the activity loads the
//! same crate as a shared library and enters through `android_main`, which
//! `gpui::android_main!` defines at the bottom of this file.

#[cfg(target_os = "android")]
mod android_sync;

use schist_app_actions as actions;
#[cfg(not(sandboxed))]
use schist_app_ai as ai;
#[cfg(target_os = "android")]
use schist_app_platform::android;
use schist_app_platform::assets;
#[cfg(target_os = "linux")]
use schist_app_platform::vulkan;
#[cfg(target_arch = "wasm32")]
use schist_app_platform::web;
#[cfg(not(target_arch = "wasm32"))]
use schist_app_services::crash;
#[cfg(not(target_arch = "wasm32"))]
use schist_app_services::telemetry;
use schist_editor::{keymap, workspace};

use actions::{HideApp, HideOthers, Quit, ShowAll};
use gpui::{
    px, size, App, AppContext as _, Application, AsyncApp, Bounds, TitlebarOptions, WindowBounds,
    WindowHandle, WindowOptions,
};
use schist_plugin_api::{PluginManifest, PluginRegistry};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use workspace::Workspace;

pub use schist_app_settings::feature_enabled;
pub use schist_codecs_common::{PsdCodec, PsdPlugin};

/// Whether an opt-in diagnostic is on: the preference, or the environment
/// variable that overrides it for one run.
#[cfg(not(target_arch = "wasm32"))]
fn opted_in(preference: bool, var: &str) -> bool {
    preference || std::env::var(var).is_ok_and(|v| v == "1")
}

/// Assemble the first-party plugin set. Every entry here is optional — the
/// app boots (to an empty shell) with any or all of them removed.
///
/// The two third-party hosts need what a browser tab lacks — a JIT for the
/// sandboxed wasm plugins, subprocesses and dlopen for the Photoshop ones —
/// so the web build assembles only the first-party registry.
#[cfg(not(sandboxed))]
type Hosts = (
    PluginRegistry,
    schist_plugin_host_wasm::PluginManager,
    schist_plugin_host_8bf::manager::PluginManager,
);
#[cfg(sandboxed)]
type Hosts = PluginRegistry;

fn build_registry() -> Hosts {
    let mut registry = PluginRegistry::new();
    let manifests: Vec<Box<dyn PluginManifest>> = vec![
        Box::new(schist_tools_basic::BasicToolsPlugin),
        Box::new(schist_tools_paint::PaintToolsPlugin),
        Box::new(schist_tools_retouch::RetouchToolsPlugin),
        Box::new(schist_tools_warp::WarpToolsPlugin),
        Box::new(schist_tools_doc::DocToolsPlugin),
        Box::new(schist_tools_select::SelectToolsPlugin),
        Box::new(schist_tools_transform::TransformToolsPlugin),
        Box::new(schist_tools_vector::VectorToolsPlugin),
        Box::new(schist_tools_type::TypeToolsPlugin),
        Box::new(schist_commands_core::CoreCommandsPlugin),
        Box::new(schist_filters_core::CoreFiltersPlugin),
        Box::new(schist_codecs_common::CommonCodecsPlugin),
        Box::new(PsdPlugin),
    ];
    for manifest in manifests {
        log::info!("loading plugin {}", manifest.id());
        manifest.register(&mut registry);
    }
    #[cfg(not(sandboxed))]
    {
        // Third-party WebAssembly plugins, sandboxed.
        let manager = match schist_plugin_host_wasm::PluginManager::plugin_dir() {
            Some(dir) => schist_plugin_host_wasm::PluginManager::load_dir(&dir, &mut registry),
            None => schist_plugin_host_wasm::PluginManager::default(),
        };
        log_8bf_support();
        // Photoshop plug-ins, each run in a helper process. `Interactive::Yes`
        // because a `.8bf` carries its own dialog, and in the app there is
        // someone to answer it — which is the whole of its parameter UI.
        let photoshop = schist_plugin_host_8bf::manager::PluginManager::load_dirs(
            &schist_plugin_host_8bf::manager::PluginManager::search_dirs(),
            &mut registry,
            schist_plugin_host_8bf::manager::Interactive::Yes,
        );
        (registry, manager, photoshop)
    }
    #[cfg(sandboxed)]
    registry
}

#[cfg(not(sandboxed))]
/// Report which Photoshop plug-in helpers this build carries.
///
/// They are binaries for architectures other than this one, so they ride
/// inside the executable and are unpacked to the cache the first time a
/// plug-in actually needs one — which for most people is never. Nothing
/// is written here; this only says what is available, because that is
/// the first question when a `.8bf` will not load.
fn log_8bf_support() {
    use schist_plugin_host_8bf::bundled;
    let carried: Vec<&str> = bundled::names().collect();
    if carried.is_empty() {
        log::info!(
            "no Photoshop plug-in helpers bundled; .8bf support needs them \
             installed beside the binary"
        );
    } else {
        log::info!("Photoshop plug-in helpers carried: {}", carried.join(", "));
    }
}

/// Documents the platform hands over outside argv, and the window they are
/// destined for. The handler has to be installed before the app runs, so at
/// launch the window may not exist yet; anything that arrives that early
/// waits here until it does.
#[derive(Default)]
struct OpenRequests {
    window: Option<(AsyncApp, WindowHandle<Workspace>)>,
    queued: Vec<PathBuf>,
}

/// A `file://` URL as a local path, or `None` for anything that is not one.
///
/// macOS opens documents by handing the app percent-encoded URLs; every
/// other platform Schist is associated on passes a plain path on argv.
fn path_from_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // An empty authority and "localhost" both mean this machine; anything
    // else is a remote file we cannot open by path anyway.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    // "file:///C:/..." -- the drive letter, not the root, starts the path.
    // Only when a drive letter really follows: "file:///tmp/a.psb" is a
    // rooted path, and dropping its slash would silently make it relative.
    #[cfg(windows)]
    let rest = match rest.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &rest[1..],
        _ => rest,
    };

    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            // A truncated or non-hex escape means this is not a URL we
            // understand, so decline it rather than guessing at the bytes.
            let hex = bytes.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

fn startup_window_size(display: Option<gpui::Size<gpui::Pixels>>) -> gpui::Size<gpui::Pixels> {
    let preferred = size(px(1440.0), px(900.0));
    // GPUI exposes the full display, including space occupied by the dock,
    // taskbar and window decorations. Leave room for them on smaller screens.
    match display {
        Some(screen) if !cfg!(sandboxed) => {
            preferred.min(&size(screen.width * 0.9, screen.height * 0.9))
        }
        _ => preferred,
    }
}

/// Runs the app: the body of the executable's `main`, and of Android's
/// `android_main`.
pub fn main() {
    #[cfg(target_os = "android")]
    android::prepare_environment();
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(callback) = std::env::args()
        .skip(1)
        .find(|arg| arg.starts_with("schist://"))
    {
        if !feature_enabled("schist-cloud") {
            return;
        }
        let dir = schist_gallery::state_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("schist/cloud");
        if let Err(error) = schist_cloud::auth::forward_callback(&callback, &dir) {
            eprintln!("Cloud sign-in callback failed: {error}");
            std::process::exit(1);
        }
        return;
    }

    // `schist --mcp-bridge <addr>` is not a GUI launch at all: it is the
    // stdio pump an agent harness spawns as its "MCP server", forwarding
    // into the running app's loopback endpoint. Handled before anything
    // else so no window, logger or driver probe gets in the way.
    #[cfg(not(sandboxed))]
    {
        let mut args = std::env::args().skip(1);
        if args.next().as_deref() == Some("--mcp-bridge") {
            let Some(addr) = args.next() else {
                eprintln!("usage: schist --mcp-bridge <addr>");
                std::process::exit(2);
            };
            ai::endpoint::run_bridge(&addr);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    #[cfg(target_arch = "wasm32")]
    {
        // Panics land on the browser console instead of the void, and the
        // loading page is told so it can say something went wrong rather
        // than sit at a full progress bar forever.
        std::panic::set_hook(Box::new(|info| {
            console_error_panic_hook::hook(info);
            web::loading_failed(&info.to_string());
        }));
        console_log::init_with_level(log::Level::Info).ok();
        if web::is_worker() {
            return;
        }
    }
    // The language, before anything builds a label: the plugin registry
    // below asks every command for its title as it registers, and the
    // menus are built from those. The OS's preference list, except on
    // Android, where the activity's configuration knows about a per-app
    // language the system properties do not; `SCHIST_LANG` overrides
    // either for one run.
    #[cfg(target_os = "android")]
    schist_i18n::init_from_tags(android::locale_tags());
    #[cfg(not(target_os = "android"))]
    schist_i18n::init();
    // A Finder/desktop launch gets launchd's bare PATH, not the one the
    // AI panel's CLIs live on. Start asking the login shell for its PATH
    // now and collect the answer later: it is a shell startup, and the
    // window must not wait on it.
    #[cfg(not(sandboxed))]
    ai::path::start();
    // Before anything else: a system with no Vulkan driver cannot open a
    // window, and saying so plainly beats the panic that follows from
    // deep inside GPUI's renderer.
    #[cfg(target_os = "linux")]
    vulkan::check();
    // The browser exposes no fonts to scan, so the faces the loading page
    // fetched have to be registered before anything shapes text — the
    // text engine's for the type tool here, gpui's own inside `run`.
    #[cfg(target_arch = "wasm32")]
    web::install_fonts();
    let options = workspace::load_view_options();
    // Both diagnostics are opt-in, and separately so: writing a report to
    // this machine and sending one to ours are not the same decision.
    // SCHIST_CRASH_REPORTS=1 and SCHIST_CRASH_UPLOAD=1 turn them on for a
    // single run without touching preferences.
    //
    // Sentry goes first because it installs a panic hook and
    // `install_handler` chains in front of whichever hook it finds: the
    // local report is written before the upload is attempted, so a failing
    // network never costs the user the report on disk. `_reporter` has to
    // outlive the app -- dropping it is what flushes the queue.
    #[cfg(not(target_arch = "wasm32"))]
    let _reporter = crash::start_reporting(opted_in(options.crash_upload, "SCHIST_CRASH_UPLOAD"));
    #[cfg(not(target_arch = "wasm32"))]
    crash::install_handler(opted_in(options.crash_reports, "SCHIST_CRASH_REPORTS"));
    // On Android this waits on its own thread: opening the compositor's
    // Vulkan device and compiling its kernels can take a while (minutes on
    // the emulator's software Vulkan), and the activity's main thread is
    // blocked until `main` reaches gpui's loop, which Android reads as
    // the app not responding. The CPU compositor serves until the GPU one
    // is installed; the backend swap is made for that (the Preferences
    // toggle does the same at runtime).
    #[cfg(target_os = "android")]
    {
        let prefer_gpu = options.gpu_compositing;
        std::thread::Builder::new()
            .name("gpu-compositor-init".into())
            .spawn(move || workspace::init_compositor_backend(prefer_gpu))
            .ok();
    }
    #[cfg(not(target_os = "android"))]
    workspace::init_compositor_backend(options.gpu_compositing);
    // Starts the opt-out telemetry handler. After the compositor, so the
    // first ping can say which adapter it settled on (on Android the
    // adapter may not be known yet, and the ping says so).
    #[cfg(not(target_arch = "wasm32"))]
    telemetry::start(workspace::schist_folder(), workspace::gpu_info);
    #[cfg(not(sandboxed))]
    let (registry, plugin_manager, photoshop_plugins) = build_registry();
    #[cfg(sandboxed)]
    let registry = build_registry();

    // The camera-roll backup's background task: its handler has to be
    // registered before the app finishes launching, so before gpui
    // starts UIKit at all.
    #[cfg(target_os = "ios")]
    workspace::camera_sync_ios::register_background_task();

    let requests: Rc<RefCell<OpenRequests>> = Rc::default();
    let app = Application::new().with_assets(assets::Assets);
    // Finder does not use argv: a double-clicked document arrives as an Apple
    // event, both at launch and while Schist is already running.
    app.on_open_urls({
        let requests = requests.clone();
        move |urls| {
            #[cfg(not(target_arch = "wasm32"))]
            for callback in urls.iter().filter(|url| url.starts_with("schist://")) {
                if !feature_enabled("schist-cloud") {
                    continue;
                }
                let dir = schist_gallery::state_dir()
                    .unwrap_or_else(std::env::temp_dir)
                    .join("schist/cloud");
                if let Err(error) = schist_cloud::auth::forward_callback(callback, &dir) {
                    log::error!("Cloud callback failed: {error}");
                }
            }
            let paths: Vec<PathBuf> = urls.iter().filter_map(|u| path_from_url(u)).collect();
            if paths.is_empty() {
                return;
            }
            let window = requests.borrow().window.clone();
            match window {
                Some((async_cx, window)) => {
                    let opened = async_cx.update(|cx| open_all(paths, window, cx));
                    if let Err(err) = opened {
                        log::error!("open failed: {err:#}");
                    }
                }
                None => requests.borrow_mut().queued.extend(paths),
            }
        }
    });

    #[cfg(target_os = "ios")]
    workspace::install_ios_window_scene_fix();

    app.run(move |cx: &mut App| {
        // gpui's font database starts empty in a browser; feed it the same
        // faces the text engine got. Its default `.SystemUIFont` resolves
        // to "IBM Plex Sans" on the web backend, which the loading page
        // fetches for exactly that reason.
        #[cfg(target_arch = "wasm32")]
        {
            let faces = web::font_faces();
            if !faces.is_empty() {
                if let Err(err) = cx.text_system().add_fonts(faces) {
                    log::error!("failed to register fonts: {err:#}");
                }
            }
        }
        cx.bind_keys(keymap::build_bindings(&registry));
        // The macOS application menu, which is reachable with no window
        // open, so these are global rather than on the workspace.
        cx.on_action(|_: &HideApp, cx: &mut App| cx.hide());
        cx.on_action(|_: &HideOthers, cx: &mut App| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx: &mut App| cx.unhide_other_apps());
        let display = cx.primary_display().map(|display| display.bounds().size);
        let bounds = Bounds::centered(None, startup_window_size(display), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Schist".into()),
                        // AppKit keeps the traffic lights while allowing
                        // the workspace to paint a title bar matching its
                        // own light or dark theme.
                        appears_transparent: cfg!(target_os = "macos"),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |_window, cx| {
                    cx.new(|cx| {
                        #[cfg(not(sandboxed))]
                        let mut ws =
                            Workspace::new(registry, plugin_manager, photoshop_plugins, cx);
                        #[cfg(sandboxed)]
                        #[allow(unused_mut)]
                        let mut ws = Workspace::new(registry, cx);
                        // Recovery runs whatever else is happening: opening
                        // a document from the shell or the file manager is
                        // not a reason to leave a previous session's
                        // unsaved work stranded on disk.
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            let recoveries = Workspace::pending_recoveries();
                            if !recoveries.is_empty() {
                                log::info!("recovering {} snapshot(s)", recoveries.len());
                                ws.recover_all(recoveries, cx);
                            }
                            if let Some(path) = std::env::args().nth(1) {
                                let path = path_from_url(&path).unwrap_or_else(|| path.into());
                                ws.load_file(path, cx);
                            } else if ws.tab_count() == 0 {
                                // Picasa boot: a launch with nothing to
                                // open lands in the gallery, empty or
                                // not. Recovered tabs win — unsaved
                                // work is more urgent than browsing.
                                // Through the toggle so the open does
                                // everything an interactive open does
                                // (rescan, camera discovery on macOS).
                                ws.toggle_gallery(cx);
                            }
                        }
                        ws
                    })
                },
            )
            .expect("failed to open window");

        let _ = window.update(cx, |_ws, win, cx| {
            // Repaint when the system appearance changes, even while
            // idle; the render resolves the selected theme's palette.
            cx.observe_window_appearance(win, |_ws, _win, cx| cx.notify())
                .detach();
            #[cfg(any(target_os = "ios", target_os = "android"))]
            cx.observe_window_activation(win, |ws, win, cx| {
                if !win.is_window_active() {
                    ws.pause_mobile_video(cx);
                }
            })
            .detach();
        });

        // Quit routes through the workspace so unsaved documents get a
        // prompt. Registered here rather than before `open_window` because
        // it needs the window to ask. With no window there is nothing to
        // lose, so quitting outright is correct.
        cx.on_action(move |_: &Quit, cx: &mut App| {
            if window
                .update(cx, |ws, _window, cx| ws.request_quit(cx))
                .is_err()
            {
                cx.quit();
            }
        });
        // The platform close button and the window manager come through
        // here. The hook is synchronous, so a dirty workspace vetoes the
        // close and `request_quit` drives the prompts.
        let _ = window.update(cx, |_ws, win, cx| {
            win.on_window_should_close(cx, move |win, cx| {
                // This window is already leased to the callback. Reach the
                // workspace through it: updating the window handle again
                // here fails, and that failure used to allow closing a window
                // with unsaved changes without asking.
                let close = win.root::<Workspace>().flatten().is_none_or(|workspace| {
                    workspace.update(cx, |ws, cx| {
                        if ws.has_unsaved_changes() {
                            ws.request_quit(cx);
                            false
                        } else {
                            true
                        }
                    })
                });
                // Story Editor and Text Variables belong to this workspace.
                // Left open, they cannot act on anything and keep a session
                // alive that the backends would otherwise end with the last
                // window. Close them after this window has gone.
                if close {
                    let main = window.window_id();
                    cx.defer(move |cx| {
                        for other in cx.windows() {
                            if other.window_id() != main {
                                let _ = other.update(cx, |_, window, _| window.remove_window());
                            }
                        }
                    });
                }
                close
            });
        });

        let queued = {
            let mut requests = requests.borrow_mut();
            requests.window = Some((cx.to_async(), window));
            std::mem::take(&mut requests.queued)
        };
        open_all(queued, window, cx);
        // The window is open and will paint on the next animation frame;
        // fade the loading page out from over it.
        #[cfg(target_arch = "wasm32")]
        web::loading_done();
        cx.activate(true);
        // Prepare background models on a dedicated worker; iOS only unpacks
        // bundled assets, macOS warms GPU sessions, and Linux/Windows prepare
        // their reusable inference plans without running predictions.
        // Dropping its handle detaches it; the window never waits for models.
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "linux",
            target_os = "windows"
        ))]
        drop(workspace::preload_background_removal());
        // Closing the last window ends the session. The X11, Wayland and
        // Windows backends already stop themselves once no window is left;
        // AppKit instead keeps a window-less app sitting in the dock, and
        // Schist has nothing to offer in that state — no menu item opens a
        // second window. Quitting from anywhere but macOS would panic
        // besides: `Platform::quit` is synchronous on Linux and re-enters
        // the client state this callback is already dispatching from.
        if cfg!(target_os = "macos") {
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        }
    });
}

fn open_all(paths: Vec<PathBuf>, window: WindowHandle<Workspace>, cx: &mut App) {
    // On iOS a file handed over by another app is as likely meant for
    // the gallery as for the editor, so the workspace asks first.
    #[cfg(target_os = "ios")]
    if let Err(err) = window.update(cx, |ws, _window, cx| ws.offer_shared_files(paths, cx)) {
        log::error!("open failed: {err:#}");
    }
    #[cfg(not(target_os = "ios"))]
    for path in paths {
        if let Err(err) = window.update(cx, |ws, _window, cx| ws.load_file(path, cx)) {
            log::error!("open failed: {err:#}");
        }
    }
}

// The Android entry point: NativeActivity calls `android_main`, which runs
// `main` above. Expands to nothing on every other platform.
gpui::android_main!(main);

#[cfg(test)]
mod tests {
    use super::path_from_url;
    use std::path::PathBuf;

    #[cfg(not(sandboxed))]
    #[test]
    fn startup_window_fits_laptop_and_keeps_desktop_size() {
        use super::{px, size, startup_window_size};
        let laptop = size(px(1366.0), px(768.0));
        let small = startup_window_size(Some(laptop));
        assert!(small.width < laptop.width && small.height < laptop.height);
        let desktop = size(px(1920.0), px(1080.0));
        let preferred = size(px(1440.0), px(900.0));
        assert_eq!(startup_window_size(Some(desktop)), preferred);
        assert_eq!(startup_window_size(None), preferred);
    }

    #[test]
    fn finder_urls_become_paths() {
        assert_eq!(
            path_from_url("file:///Users/astrid/Pictures/moss.afphoto"),
            Some(PathBuf::from("/Users/astrid/Pictures/moss.afphoto"))
        );
        // Spaces and non-ASCII arrive percent-encoded.
        assert_eq!(
            path_from_url("file:///tmp/two%20words/gr%C3%BCn.afdesign"),
            Some(PathBuf::from("/tmp/two words/grün.afdesign"))
        );
        assert_eq!(
            path_from_url("file://localhost/tmp/a.psb"),
            Some(PathBuf::from("/tmp/a.psb"))
        );
    }

    // Explorer hands over "file:///C:/...", where the root belongs to the
    // drive rather than the path.
    #[cfg(windows)]
    #[test]
    fn drive_letters_lose_the_leading_slash() {
        assert_eq!(
            path_from_url("file:///C:/Users/astrid/Pictures/moss.afphoto"),
            Some(PathBuf::from(r"C:/Users/astrid/Pictures/moss.afphoto"))
        );
    }

    #[test]
    fn anything_that_is_not_a_local_file_is_declined() {
        assert_eq!(path_from_url("https://example.com/a.psd"), None);
        assert_eq!(path_from_url("schist://open"), None);
        assert_eq!(path_from_url("file://server/share/a.psd"), None);
        // A truncated escape is malformed, not a path with a stray '%'.
        assert_eq!(path_from_url("file:///tmp/a%2"), None);
    }
}
