//! The macOS menu bar.
//!
//! macOS puts an application's menus in the system bar at the top of the
//! screen rather than inside its windows, so on that platform the in-window
//! bar `panels::menu_bar` draws is replaced by this one. Both are built from
//! the same `panels::menus` description, so the two cannot drift apart.
//!
//! Everything here compiles on every platform — only `sync` is a no-op off
//! macOS — so a change to the menus is type-checked wherever Schist builds.

use crate::actions::*;
use crate::panels::{self, MenuEntry};
use crate::workspace::Workspace;
use gpui::{Action, Context, Menu, MenuItem, SystemMenuType};
use schist_i18n::{t, tf};

/// The bold first menu, named after the app.
const APP_NAME: &str = "Schist";

/// Rebuild the system menu bar, if anything it shows has changed since the
/// last frame. Cheap to call from `render`: the check is a small string
/// compare, and `NSMenu` is only rebuilt when a label or an entry differs.
/// On iPadOS the same menus are the menu bar and the hardware keyboard's
/// Command-key overlay; the in-window bar stays too, for iPhones.
pub fn sync(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    if !cfg!(any(target_os = "macos", target_os = "ios")) {
        return;
    }
    let signature = signature(ws);
    if ws.native_menu.as_deref() == Some(signature.as_str()) {
        return;
    }
    ws.native_menu = Some(signature);
    cx.set_menus(build(ws));
}

/// What the built menus depend on beyond the (fixed) plugin registry: the
/// toggle labels, and the layer comps the Layer menu lists.
fn signature(ws: &Workspace) -> String {
    let v = &ws.view;
    let mut out = format!(
        "{}{}{}{}{}{}{}{}{}{}",
        v.rulers as u8,
        v.grid as u8,
        v.guides as u8,
        v.extras as u8,
        v.snap as u8,
        ws.color.proof.is_some() as u8,
        ws.overlays.clipping as u8,
        ws.overlays.focus_peaking as u8,
        // The gallery swaps the whole menu set out.
        ws.gallery_open() as u8,
        // Camera Raw changes its label when the active layer carries an
        // original capture, so switching documents/layers must rebuild it.
        ws.is_raw_redevelopment("filter.camera_raw") as u8,
    );
    // The chosen colour vision and overlay options are marked in their
    // labels.
    out.push_str(&format!(
        "{}{}{}{}",
        ws.vision_index(),
        v.vision_severity,
        v.peaking_color,
        v.peaking_sensitivity
    ));
    // Design replaces the menu set even when no raster tab or gallery state changes.
    out.push_str(ws.mode.as_str());
    if let Some(doc) = ws.doc.as_ref() {
        for comp in &doc.layer_comps {
            out.push('\u{1f}');
            out.push_str(&comp.name);
        }
    }
    for preset in &v.workspaces.saved {
        out.push('\u{1e}');
        out.push_str(&preset.name);
    }
    // The recents render as menu rows, so a change to them has to
    // rebuild the bar.
    #[cfg(not(target_arch = "wasm32"))]
    for recent in &ws.library.recents {
        out.push('\u{1f}');
        out.push_str(&recent.to_string_lossy());
    }
    #[cfg(not(target_arch = "wasm32"))]
    out.push_str(if ws.cloud.account.is_some() {
        "cloud-in"
    } else {
        "cloud-out"
    });
    out
}

fn build(ws: &Workspace) -> Vec<Menu> {
    let mut menus = vec![app_menu()];
    menus.extend(
        panels::menus(ws)
            .into_iter()
            .map(|(title, entries)| Menu {
                name: title.into(),
                items: items(ws, entries),
            })
            // A menu whose every item moved to the application menu —
            // the gallery's View, which holds only Preferences — would
            // open onto nothing; drop it instead.
            .filter(|menu| !menu.items.is_empty()),
    );
    menus
}

/// The items macOS expects under the application's own menu. Preferences,
/// Quit and Check for Updates live here rather than in File/View, and are
/// dropped from those menus by `item`.
fn app_menu() -> Menu {
    Menu {
        name: APP_NAME.into(),
        items: vec![
            // No About box to open yet; the update check is the other item
            // macOS keeps here.
            MenuItem::action(
                t("menu.file.check_for_updates"),
                RunAppItem {
                    item: AppItem::CheckForUpdates,
                },
            ),
            MenuItem::separator(),
            MenuItem::action(t("common.preferences"), ShowPreferences),
            MenuItem::separator(),
            MenuItem::os_submenu(t("menu.app.services"), SystemMenuType::Services),
            MenuItem::separator(),
            // No key equivalents: ⌘H is View ▸ Extras here, as it is in
            // Photoshop, and the menu would take the keystroke first.
            MenuItem::action(tf!("menu.app.hide", app = APP_NAME), HideApp),
            MenuItem::action(t("menu.app.hide_others"), HideOthers),
            MenuItem::action(t("menu.app.show_all"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(tf!("menu.app.quit", app = APP_NAME), Quit),
        ],
    }
}

/// The gpui menu items for a menu's entries; also what the touch chrome
/// hands to a native popover or sheet.
pub(crate) fn menu_items(ws: &Workspace, entries: Vec<MenuEntry>) -> Vec<MenuItem> {
    items(ws, entries)
}

fn items(ws: &Workspace, entries: Vec<MenuEntry>) -> Vec<MenuItem> {
    let converted = entries.into_iter().filter_map(|e| item(ws, e)).collect();
    trim_separators(converted)
}

fn item(ws: &Workspace, entry: MenuEntry) -> Option<MenuItem> {
    Some(match entry {
        MenuEntry::Sep => MenuItem::Separator,
        MenuEntry::Cmd(id) => {
            let label = panels::command_presentation(ws, id)
                .map(|(title, _)| title.to_string())
                .unwrap_or_else(|| id.to_string());
            if ws.design_mode() {
                action_item(
                    label,
                    Box::new(RunDesignCommand {
                        command: DesignCommand::from_id(id)?,
                    }),
                )
            } else {
                action_item(label, Box::new(RunCommand { id: id.to_string() }))
            }
        }
        MenuEntry::Adjustment(kind) => action_item(
            crate::ui::adjustment_name(kind).to_string(),
            Box::new(AddAdjustment {
                kind: adjustment_id(kind)?.to_string(),
            }),
        ),
        MenuEntry::Filter(id) => {
            let name = panels::filter_menu_label(ws, id);
            action_item(name, Box::new(OpenFilter { id: id.to_string() }))
        }
        MenuEntry::Dynamic(label, item) => action_item(label, Box::new(RunAppItem { item })),
        MenuEntry::App(label, item, _) => {
            action_item(label_for(ws, label, item), action_for(item)?)
        }
        MenuEntry::Sub(label, children) => MenuItem::submenu(Menu {
            name: label.into(),
            items: items(ws, children),
        }),
    })
}

fn action_item(name: String, action: Box<dyn Action>) -> MenuItem {
    MenuItem::Action {
        name: name.into(),
        action,
        // Cut/Copy/Paste are plugin commands operating on the document, not
        // on a focused text field, so none of them want the OS selector:
        // that would send them down the responder chain instead.
        os_action: None,
    }
}

/// The action a menu item dispatches. GPUI reads each item's key equivalent
/// out of the keymap by matching on the action, so items that already have a
/// binding must name the same action that binding does — otherwise the
/// shortcut would not show beside them.
///
/// `None` drops the item: it belongs in the application menu instead.
fn action_for(item: AppItem) -> Option<Box<dyn Action>> {
    Some(match item {
        AppItem::Quit | AppItem::CheckForUpdates => return None,
        // The application menu holds Preferences on macOS. iOS has no
        // application menu a finger can reach (the iPadOS menu bar only
        // comes with a hardware keyboard), so View keeps it there.
        AppItem::Preferences if !cfg!(target_os = "ios") => return None,
        AppItem::Search => Box::new(ShowSearch),
        AppItem::New => Box::new(NewFile),
        AppItem::Open => Box::new(OpenFile),
        AppItem::Close => Box::new(CloseTab),
        AppItem::Save => Box::new(SaveFile),
        AppItem::SaveAs => Box::new(SaveFileAs),
        AppItem::ZoomIn => Box::new(ZoomIn),
        AppItem::ZoomOut => Box::new(ZoomOut),
        AppItem::ZoomFit => Box::new(ZoomFit),
        AppItem::ZoomActual => Box::new(ZoomActual),
        AppItem::ImageSize => Box::new(ShowImageSize),
        AppItem::CanvasSize => Box::new(ShowCanvasSize),
        AppItem::LayerStyleItem => Box::new(ShowLayerStyle),
        AppItem::FreeTransform => Box::new(ActivateTool {
            id: "transform".into(),
        }),
        // Named so the keymap's cmd-shift-g shows beside the item.
        AppItem::OpenGallery => Box::new(ToggleGallery),
        AppItem::ToggleRulers => Box::new(ToggleRulers),
        AppItem::ToggleGrid => Box::new(ToggleGrid),
        AppItem::ToggleGuides => Box::new(ToggleGuides),
        AppItem::ToggleNotes => Box::new(ToggleNotes),
        AppItem::ToggleExtras => Box::new(ToggleExtras),
        AppItem::ToggleSnap => Box::new(ToggleSnap),
        AppItem::ClearGuides => Box::new(ClearGuides),
        // Deliberately not `CycleScreenMode`: its only binding is a bare
        // "f", and a key equivalent without modifiers is swallowed by the
        // menu before the letter can reach a tool that is taking typing.
        other => Box::new(RunAppItem { item: other }),
    })
}

/// GPUI's menus have no check marks, and the macOS convention for a toggle
/// without one is a label that says what the click will do — Finder's "Hide
/// Sidebar" / "Show Sidebar". The in-window bar keeps its check marks.
fn label_for(ws: &Workspace, label: &'static str, item: AppItem) -> String {
    let toggled = |on: bool, (off_key, on_key): (&str, &str)| t(if on { on_key } else { off_key });
    match item {
        AppItem::ToggleRulers => toggled(
            ws.rulers_shown(),
            ("menu.view.show_rulers", "menu.view.hide_rulers"),
        ),
        AppItem::ToggleGrid => {
            toggled(ws.view.grid, ("menu.view.show_grid", "menu.view.hide_grid"))
        }
        AppItem::ToggleGuides => toggled(
            ws.view.guides,
            ("menu.view.show_guides", "menu.view.hide_guides"),
        ),
        AppItem::ToggleNotes => toggled(
            ws.view.notes,
            ("menu.view.show_notes", "menu.view.hide_notes"),
        ),
        AppItem::ToggleExtras => toggled(
            ws.view.extras,
            ("menu.view.show_extras", "menu.view.hide_extras"),
        ),
        AppItem::ToggleSnap => toggled(
            ws.view.snap,
            ("menu.view.enable_snapping", "menu.view.disable_snapping"),
        ),
        AppItem::ProofColors => toggled(
            ws.color.proof.is_some(),
            (
                "menu.view.enable_proof_colors",
                "menu.view.disable_proof_colors",
            ),
        ),
        AppItem::ToggleClipping => toggled(
            ws.overlays.clipping,
            ("menu.view.show_clipping", "menu.view.hide_clipping"),
        ),
        AppItem::ToggleFocusPeaking => toggled(
            ws.overlays.focus_peaking,
            (
                "menu.view.show_focus_peaking",
                "menu.view.hide_focus_peaking",
            ),
        ),
        // The choices in a set have no check mark to show which is in
        // effect, so the current one is marked in its label.
        AppItem::VisionSimulation(i) if ws.vision_index() == i => return format!("• {label}"),
        AppItem::VisionSeverity(i) if ws.view.vision_severity == i => return format!("• {label}"),
        AppItem::PeakingColor(i) if ws.view.peaking_color == i => return format!("• {label}"),
        AppItem::PeakingSensitivity(i) if ws.view.peaking_sensitivity == i => {
            return format!("• {label}")
        }
        _ => return label.to_string(),
    }
    .to_string()
}

/// Drop the separators left hanging by items that moved to the application
/// menu — a menu must not open or close on a divider, or show two in a row.
fn trim_separators(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
    for item in items {
        let separator = matches!(item, MenuItem::Separator);
        if separator && matches!(out.last(), None | Some(MenuItem::Separator)) {
            continue;
        }
        out.push(item);
    }
    if matches!(out.last(), Some(MenuItem::Separator)) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(items: &[MenuItem]) -> String {
        items
            .iter()
            .map(|item| match item {
                MenuItem::Separator => '-',
                _ => 'x',
            })
            .collect()
    }

    #[test]
    fn separators_do_not_open_close_or_double_up() {
        let items = vec![
            MenuItem::Separator,
            MenuItem::action("a", Quit),
            MenuItem::Separator,
            MenuItem::Separator,
            MenuItem::action("b", Quit),
            MenuItem::Separator,
        ];
        assert_eq!(shape(&trim_separators(items)), "x-x");
    }

    #[test]
    fn a_menu_of_nothing_but_separators_is_empty() {
        let items = vec![MenuItem::Separator, MenuItem::Separator];
        assert!(trim_separators(items).is_empty());
    }

    #[test]
    fn the_application_menu_holds_what_the_other_menus_drop() {
        // Quit and Preferences belong in the app menu; `action_for`
        // returning None is what keeps them out of File and View.
        for item in [AppItem::Quit, AppItem::CheckForUpdates] {
            assert!(action_for(item).is_none(), "{item:?} would be duplicated");
        }
        // Except on iOS, where View is the only menu that can hold it.
        assert_eq!(
            action_for(AppItem::Preferences).is_none(),
            !cfg!(target_os = "ios")
        );
        assert!(action_for(AppItem::New).is_some());
        assert_eq!(shape(&app_menu().items), "x-x-x-xxx-x");
    }
}
