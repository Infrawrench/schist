//! Rendering the menu bar and its drop-downs, and running the item a
//! click lands on.

use super::*;
use schist_i18n::t;

/// Check state for the toggling menu items.
pub(super) fn app_item_checked(ws: &Workspace, item: AppItem) -> Option<bool> {
    Some(match item {
        AppItem::ToggleRulers => ws.rulers_shown(),
        AppItem::ToggleGrid => ws.view.grid,
        AppItem::ToggleGuides => ws.view.guides,
        AppItem::ToggleNotes => ws.view.notes,
        AppItem::ToggleAi => ws.ai_panel_shown(),
        AppItem::ToggleExtras => ws.view.extras,
        AppItem::ToggleSnap => ws.view.snap,
        AppItem::ProofColors => ws.color.proof.is_some(),
        AppItem::VisionSimulation(i) => ws.vision_index() == i,
        AppItem::VisionSeverity(i) => ws.view.vision_severity == i,
        AppItem::ToggleClipping => ws.overlays.clipping,
        AppItem::ToggleFocusPeaking => ws.overlays.focus_peaking,
        AppItem::PeakingColor(i) => ws.view.peaking_color == i,
        AppItem::PeakingSensitivity(i) => ws.view.peaking_sensitivity == i,
        AppItem::PasteboardSpread => {
            ws.design_mode() && ws.design.mode == crate::design::PasteboardMode::Spread
        }
        AppItem::PasteboardSinglePage => {
            ws.design_mode() && ws.design.mode == crate::design::PasteboardMode::SinglePage
        }
        _ => return None,
    })
}

/// Shared by dispatch and search; raster-only actions cannot target a hidden photo.
pub(crate) fn app_item_available_in_design(item: AppItem) -> bool {
    matches!(
        item,
        AppItem::New
            | AppItem::Close
            | AppItem::Open
            | AppItem::OpenRecent(_)
            | AppItem::Save
            | AppItem::SaveAs
            | AppItem::Quit
            | AppItem::Search
            | AppItem::ZoomIn
            | AppItem::ZoomOut
            | AppItem::ZoomFit
            | AppItem::ZoomActual
            | AppItem::DesignPlace
            | AppItem::DesignImportPages
            | AppItem::DesignRefreshLinks
            | AppItem::DesignOutput
            | AppItem::DesignTextVariables
            | AppItem::PasteboardSpread
            | AppItem::PasteboardSinglePage
            | AppItem::OpenGallery
            | AppItem::Workspaces
            | AppItem::WorkspaceSave
            | AppItem::WorkspaceUpdate
            | AppItem::WorkspaceRename
            | AppItem::WorkspaceDelete
            | AppItem::WorkspaceReset
            | AppItem::WorkspaceStarter(_)
            | AppItem::WorkspaceSelect(_)
            | AppItem::Preferences
            | AppItem::ScreenModeItem
    )
}

pub(crate) fn run_app_item(
    ws: &mut Workspace,
    item: AppItem,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if ws.design_mode() && !app_item_available_in_design(item) {
        ws.status = t("design.command_unavailable").into();
        cx.notify();
        return;
    }
    if matches!(
        item,
        AppItem::CloudSignIn
            | AppItem::CloudGenerate
            | AppItem::CloudBrowse
            | AppItem::CloudSignOut
            | AppItem::CloudUpload
    ) && !crate::feature_enabled("schist-cloud")
    {
        return;
    }
    match item {
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::PhotoMerge => ws.open_photo_merge(cx),
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        AppItem::ImageTo3d => ws.open_image_to_3d(cx),
        AppItem::RecordedActions => ws.open_actions(cx),
        AppItem::Search => ws.show_spotlight(window, cx),
        AppItem::CloudGenerate => {
            ws.cloud_generate_open(cx);
        }
        AppItem::CloudSignIn => {
            ws.cloud_sign_in(cx);
        }
        AppItem::CloudBrowse => {
            ws.cloud_browse(schist_cloud::Scope::Library, cx);
        }
        AppItem::CloudSignOut => {
            ws.cloud_sign_out(cx);
        }
        AppItem::CloudUpload => {
            ws.cloud_upload_document(cx);
        }
        AppItem::New => {
            if ws.design_mode() {
                ws.request_design_transition(crate::design::lifecycle::Transition::New, cx)
            } else {
                ws.open_new_file_picker(cx)
            }
        }
        AppItem::Open => crate::keymap::open_file_dialog(ws, window, cx),
        AppItem::Close => ws.request_close_tab(ws.active_tab(), cx),
        AppItem::Save => ws.save_current(window, cx),
        AppItem::SaveAs => crate::keymap::save_file_dialog(ws, window, cx),
        AppItem::Quit => ws.request_quit(cx),
        AppItem::ZoomIn => {
            ws.zoom_by(1.25, None);
            ws.view_gesture_event(cx);
        }
        AppItem::ZoomOut => {
            ws.zoom_by(0.8, None);
            ws.view_gesture_event(cx);
        }
        AppItem::ZoomFit => ws.fit_to_view(),
        AppItem::ZoomActual => {
            if ws.design_mode() {
                ws.set_zoom(1.0);
            } else {
                ws.zoom = 1.0;
                ws.editor.zoom = 1.0;
                ws.center();
            }
        }
        AppItem::ImageSize => {
            if let Some(doc) = ws.doc.as_ref() {
                let modal = Modal::ImageSize {
                    width: doc.width,
                    height: doc.height,
                    resample: schist_tools_transform::Resample::Classic(ws.editor.resample),
                    link: true,
                };
                ws.open_modal(modal, cx);
            }
        }
        AppItem::CanvasSize => {
            if let Some(doc) = ws.doc.as_ref() {
                let modal = Modal::CanvasSize {
                    width: doc.width,
                    height: doc.height,
                    anchor: (0.5, 0.5),
                };
                ws.open_modal(modal, cx);
            }
        }
        // Unreachable on the web — the entries are filtered out of the
        // menu — but the match must still cover the variants.
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::Plugins => ws.open_modal(Modal::PluginManager, cx),
        #[cfg(target_arch = "wasm32")]
        AppItem::Plugins => {}
        AppItem::Print => ws.open_printing(Vec::new(), cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::ContactSheet => ws.open_contact_sheet(cx),
        AppItem::Export => {
            let codec = ws
                .registry
                .codecs()
                .find(|c| c.can_export() && c.extensions().contains(&"png"))
                .or_else(|| ws.registry.codecs().find(|c| c.can_export()))
                .map(|c| c.id());
            if let Some(codec) = codec {
                ws.open_modal(
                    Modal::Export {
                        codec,
                        options: schist_plugin_api::ExportOptions::default(),
                    },
                    cx,
                );
            }
        }
        AppItem::AssignProfile => ws.open_modal(
            Modal::Profile {
                convert: false,
                // The document's own profile, not always sRGB: opening on
                // the wrong entry invited an accidental assign to sRGB on
                // a document that was not in it.
                selected: ws.current_profile_index(),
            },
            cx,
        ),
        AppItem::ConvertProfile => ws.open_modal(
            Modal::Profile {
                convert: true,
                selected: ws.current_profile_index(),
            },
            cx,
        ),
        AppItem::ProofColors => {
            let profile = schist_colormgmt::Profile::srgb();
            ws.toggle_proof(profile, cx);
        }
        AppItem::VisionSimulation(i) => ws.set_vision(i, cx),
        AppItem::VisionSeverity(i) => ws.set_vision_severity(i, cx),
        AppItem::ToggleClipping => ws.toggle_clipping(cx),
        AppItem::ToggleFocusPeaking => ws.toggle_focus_peaking(cx),
        AppItem::PeakingColor(i) => ws.set_peaking(Some(i), None, cx),
        AppItem::PeakingSensitivity(i) => ws.set_peaking(None, Some(i), cx),
        AppItem::ToggleRulers => ws.toggle_rulers(cx),
        AppItem::ToggleGrid => ws.toggle_grid(cx),
        AppItem::ToggleGuides => ws.toggle_guides(cx),
        AppItem::ToggleNotes => ws.toggle_notes(cx),
        AppItem::ToggleAi => ws.toggle_ai_panel(cx),
        AppItem::Workspaces => ws.open_modal(
            Modal::Workspaces {
                primary: None,
                selected: None,
                name: String::new(),
                error: None,
            },
            cx,
        ),
        AppItem::WorkspaceSave => {
            ws.open_workspace_command(crate::workspace::WorkspaceEdit::Save, cx)
        }
        AppItem::WorkspaceUpdate => {
            ws.open_workspace_command(crate::workspace::WorkspaceEdit::Update, cx)
        }
        AppItem::WorkspaceRename => {
            ws.open_workspace_command(crate::workspace::WorkspaceEdit::Rename, cx)
        }
        AppItem::WorkspaceDelete => {
            ws.open_workspace_command(crate::workspace::WorkspaceEdit::Delete, cx)
        }
        AppItem::WorkspaceReset => {
            ws.open_workspace_command(crate::workspace::WorkspaceEdit::Reset, cx)
        }
        AppItem::WorkspaceStarter(index) => {
            // The Design starter is not just a dock layout: it is the mode
            // itself, so applying it has to switch bodies or the user
            // would get a Pages panel in a photo editor.
            if index == 3 {
                ws.set_mode(crate::design::WorkspaceMode::Design, cx);
            }
            ws.apply_workspace(schist_app_settings::workspaces::starter(index), cx)
        }
        AppItem::WorkspaceSelect(index) => {
            if let Some(preset) = ws.view.workspaces.saved.get(index) {
                ws.apply_workspace(preset.layout.clone(), cx);
            }
        }
        AppItem::PasteboardSpread => {
            ws.set_pasteboard_mode(crate::design::PasteboardMode::Spread, cx)
        }
        AppItem::PasteboardSinglePage => {
            ws.set_pasteboard_mode(crate::design::PasteboardMode::SinglePage, cx)
        }
        AppItem::DesignPlace => ws.pick_design_graphic(
            crate::workspace::design_graphics::Destination::Page(ws.design.current_page()),
            cx,
        ),
        AppItem::DesignImportPages => {
            ws.pick_design_graphic(crate::workspace::design_graphics::Destination::Pages, cx)
        }
        AppItem::DesignRefreshLinks => ws.refresh_design_graphics(cx),
        AppItem::DesignOutput => ws.open_design_output(cx),
        AppItem::DesignTextVariables => ws.open_text_variables(cx),
        AppItem::ToggleExtras => ws.toggle_extras(cx),
        AppItem::ToggleSnap => ws.toggle_snap(cx),
        AppItem::ClearGuides => ws.clear_guides(cx),
        AppItem::ScreenModeItem => ws.cycle_screen_mode(cx),
        AppItem::Preferences => {
            ws.snapshot_preferences();
            ws.open_modal(Modal::Preferences, cx)
        }
        AppItem::ModeRgb => ws.set_color_mode(schist_color::ColorMode::Rgb, cx),
        AppItem::ModeGrayscale => ws.set_color_mode(schist_color::ColorMode::Grayscale, cx),
        AppItem::ModeCmyk => ws.set_color_mode(schist_color::ColorMode::Cmyk, cx),
        AppItem::ModeLab => ws.set_color_mode(schist_color::ColorMode::Lab, cx),
        AppItem::ModeIndexed => ws.set_color_mode(schist_color::ColorMode::Indexed, cx),
        AppItem::AutoTone => ws.auto_adjust(crate::workspace::AutoMode::Tone, cx),
        AppItem::AutoContrast => ws.auto_adjust(crate::workspace::AutoMode::Contrast, cx),
        AppItem::AutoColor => ws.auto_adjust(crate::workspace::AutoMode::Color, cx),
        AppItem::RotateCw => ws.transform_canvas(crate::workspace::CanvasTransform::Cw90, cx),
        AppItem::RotateCcw => ws.transform_canvas(crate::workspace::CanvasTransform::Ccw90, cx),
        AppItem::Rotate180 => ws.transform_canvas(crate::workspace::CanvasTransform::Rotate180, cx),
        AppItem::FlipCanvasH => ws.transform_canvas(crate::workspace::CanvasTransform::FlipH, cx),
        AppItem::FlipCanvasV => ws.transform_canvas(crate::workspace::CanvasTransform::FlipV, cx),
        AppItem::Trim => ws.trim(cx),
        AppItem::ApplyAdjustment(kind) => ws.apply_adjustment_destructive(kind, cx),
        AppItem::StrokeItem => ws.open_modal(
            Modal::Stroke {
                width: 3.0,
                position: schist_core::StrokePosition::Center,
            },
            cx,
        ),
        AppItem::FillItem => ws.open_modal(
            Modal::Fill {
                source: crate::workspace::FillSource::Foreground,
                opacity: 1.0,
            },
            cx,
        ),
        AppItem::ContentAwareFill => ws.content_aware_fill(cx),
        AppItem::RemoveBackground => ws.remove_background(cx),
        AppItem::ContentAwareScaleItem => {
            let (w, h) = ws
                .doc
                .as_ref()
                .map(|d| (d.width, d.height))
                .unwrap_or((1, 1));
            ws.open_modal(
                Modal::ContentAwareScale {
                    width: w,
                    height: h,
                },
                cx,
            )
        }
        AppItem::FilterGalleryItem => ws.show_filter_gallery(cx),
        AppItem::ManageModels => ws.open_modal(Modal::ModelManager, cx),
        AppItem::ManageFonts => ws.show_missing_fonts(cx),
        AppItem::NewLayerComp => ws.new_layer_comp(cx),
        AppItem::ApplyLayerComp(i) => ws.apply_layer_comp(i, cx),
        AppItem::DeleteLayerComp(i) => ws.delete_layer_comp(i, cx),
        AppItem::ExportArtboards => ws.export_regions(false, window, cx),
        AppItem::ExportAnimation => ws.open_export_animation(cx),
        AppItem::ToggleAnimationPlayback => ws.toggle_playback(cx),
        AppItem::ExportSlices => ws.export_regions(true, window, cx),
        AppItem::ExportLut => ws.open_export_lut(cx),
        #[cfg(target_os = "ios")]
        AppItem::SaveToPhotos => ws.save_to_photos(cx),
        #[cfg(not(target_os = "ios"))]
        AppItem::SaveToPhotos => {}
        AppItem::RotateViewCw => ws.rotate_view(std::f32::consts::FRAC_PI_8, cx),
        AppItem::RotateViewCcw => ws.rotate_view(-std::f32::consts::FRAC_PI_8, cx),
        AppItem::ResetView => ws.reset_view_rotation(cx),
        AppItem::ClearNotes => ws.clear_notes(cx),
        AppItem::ClearCounts => {
            if let Some(doc) = ws.doc.as_mut() {
                if !doc.counts.is_empty() {
                    doc.counts.clear();
                    doc.mark_dirty();
                    doc.damage_all();
                }
            }
            ws.after_change(cx);
        }
        AppItem::LiquifyItem => ws.activate_tool("liquify", cx),
        AppItem::PuppetWarpItem => ws.activate_tool("puppet_warp", cx),
        AppItem::VanishingPointItem => ws.activate_tool("vanishing_point", cx),
        AppItem::TransformSelection => {
            if ws.doc.as_ref().is_some_and(|d| d.selection.is_empty()) {
                ws.status = t("menu.status.transform_selection_needs_selection").into();
                cx.notify();
            } else {
                ws.activate_tool("transform.selection", cx);
            }
        }
        // Gallery items. Unreachable on the web — the entries are
        // filtered out of the menus and the view never opens — but the
        // match must still cover the variants.
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::OpenGallery => ws.toggle_gallery(cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryAddFolder => ws.gallery_add_folder(window, cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryImportCamera => ws.gallery_import_camera(cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryRefresh => ws.library_rescan(cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryEditSelected => {
            if let Some(path) = ws.library.lead_selected().cloned() {
                ws.open_from_gallery(path, cx);
            } else {
                ws.status = t("menu.status.select_photo_to_edit").into();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryMapFilter => ws.open_map_filter(cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryFindDuplicates => ws.open_duplicate_finder(cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryGeotag => {
            let photos = ws.library.selected.clone();
            ws.open_geotag(photos, cx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GallerySlideshow => ws.gallery_slideshow(cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::GalleryNewSmartAlbum => ws.gallery_new_smart_album(cx),
        #[cfg(not(target_arch = "wasm32"))]
        AppItem::OpenRecent(i) => {
            if let Some(path) = ws.library.recents.get(i).cloned() {
                ws.load_file(path, cx);
            }
        }
        #[cfg(target_arch = "wasm32")]
        AppItem::OpenGallery
        | AppItem::GalleryAddFolder
        | AppItem::GalleryImportCamera
        | AppItem::GalleryRefresh
        | AppItem::GalleryEditSelected
        | AppItem::GalleryMapFilter
        | AppItem::GalleryFindDuplicates
        | AppItem::GalleryGeotag
        | AppItem::GallerySlideshow
        | AppItem::GalleryNewSmartAlbum
        | AppItem::OpenRecent(_) => {}
        AppItem::PathFill => ws.use_active_path(crate::workspace::PathOp::Fill, cx),
        AppItem::PathStroke => ws.use_active_path(crate::workspace::PathOp::Stroke, cx),
        AppItem::PathToSelection => ws.use_active_path(crate::workspace::PathOp::Select, cx),
        AppItem::PathDelete => ws.use_active_path(crate::workspace::PathOp::Delete, cx),
        AppItem::SelectExpand => ws.open_modal(
            Modal::SelectModify {
                kind: crate::workspace::ModifyKind::Expand,
                amount: 4.0,
            },
            cx,
        ),
        AppItem::SelectContract => ws.open_modal(
            Modal::SelectModify {
                kind: crate::workspace::ModifyKind::Contract,
                amount: 4.0,
            },
            cx,
        ),
        AppItem::SelectBorder => ws.open_modal(
            Modal::SelectModify {
                kind: crate::workspace::ModifyKind::Border,
                amount: 6.0,
            },
            cx,
        ),
        AppItem::SelectSmooth => ws.open_modal(
            Modal::SelectModify {
                kind: crate::workspace::ModifyKind::Smooth,
                amount: 4.0,
            },
            cx,
        ),
        AppItem::SelectFeatherItem => ws.open_modal(
            Modal::SelectModify {
                kind: crate::workspace::ModifyKind::Feather,
                amount: 2.0,
            },
            cx,
        ),
        AppItem::RefineMask => ws.open_mask_refine(cx),
        AppItem::ColorRangeItem => {
            let fg = ws.editor.foreground;
            ws.open_modal(
                Modal::ColorRange {
                    tolerance: 40.0,
                    target: fg,
                },
                cx,
            )
        }
        AppItem::SmartEditContents => ws.edit_smart_contents(cx),
        AppItem::SmartUpdateLinked => ws.update_linked_smart(cx),
        AppItem::SmartPlaceEmbedded => ws.pick_smart_source(false, false, cx),
        AppItem::SmartPlaceLinked => ws.pick_smart_source(true, false, cx),
        AppItem::SmartReplaceContents => ws.pick_smart_source(false, true, cx),
        AppItem::SmartRelink => ws.pick_smart_source(true, true, cx),
        AppItem::LayerStyleItem => {
            if let Some(id) = ws.doc.as_ref().and_then(|d| d.active_layer) {
                ws.show_layer_style(id, cx);
            }
        }
        #[cfg(not(sandboxed))]
        AppItem::CheckForUpdates => ws.check_for_update(cx),
        #[cfg(sandboxed)]
        AppItem::CheckForUpdates => {}
        AppItem::FreeTransform => ws.activate_tool("transform", cx),
        AppItem::Crop => {
            let rect = ws
                .doc
                .as_ref()
                .filter(|d| !d.selection.is_empty())
                .map(|d| d.selection.bounds().intersect(&d.canvas_rect()));
            match rect {
                Some(rect) if !rect.is_empty() => {
                    if let Some(doc) = ws.doc.as_mut() {
                        schist_tools_transform::crop_to(doc, rect);
                    }
                    ws.after_change(cx);
                    ws.fit_to_view();
                }
                _ => ws.status = t("menu.status.crop_needs_selection").into(),
            }
        }
    }
    cx.notify();
}

pub(super) fn menu_row_checked(
    label: String,
    hint: String,
    checked: Option<bool>,
    on_click: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    MenuItem::new(SharedString::from(label.clone()), label)
        .hint(hint)
        .checked(checked)
        .on_click(cx.listener(on_click))
}

pub(super) fn menu_row(
    label: String,
    hint: String,
    on_click: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    MenuItem::new(SharedString::from(label.clone()), label)
        .hint(hint)
        .on_click(cx.listener(on_click))
}

pub fn menu_bar(
    ws: &mut Workspace,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let open = ws.open_popup;
    let m = ui::metrics();
    let _ = window;
    // On a touch screen the bar scrolls sideways: a phone-width window
    // has no room for eight titles, and a swipe along the bar brings the
    // rest into reach.
    let bar = div()
        .id("menu-bar")
        .flex()
        .flex_row()
        .items_center()
        .h(px(m.menu_bar_h))
        .flex_none()
        .w_full()
        .min_w(px(0.0))
        .px_1()
        .bg(gpui::rgb(palette().panel_bg))
        .border_b_1()
        .border_color(gpui::rgb(palette().panel_edge))
        .when(ui::touch(), |bar| bar.overflow_x_scroll());
    let title_button = |title: &'static str| {
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .px_2()
            .h(px(m.menu_title_h))
            .rounded_sm()
            .text_size(px(m.row_text))
            .whitespace_nowrap()
            .hover(|s| s.bg(gpui::rgb(palette().hover)))
            .child(title)
    };
    bar.children(
        menus(ws)
            .into_iter()
            .enumerate()
            .map(|(i, (title, entries))| {
                // Fingers cannot hover, and the drop-downs open their
                // submenus on hover, so on iOS the touch chrome shows each
                // menu as the platform's own popover instead. On a tap,
                // not a press: a press that goes on to swipe the bar is a
                // scroll, and must not open anything.
                if cfg!(target_os = "ios") {
                    return title_button(title)
                        .id(("menu-title", i))
                        .on_click(cx.listener(move |ws, ev: &gpui::ClickEvent, window, _cx| {
                            ws.open_native_menu(i, ev.position(), window);
                        }))
                        .into_any_element();
                }
                let is_open = open == Some(Popup::Menu(i));
                let panel = is_open.then(|| {
                    deferred(
                        menu_panel(ws, entries, &[i], 24.0, 0.0, cx)
                            .on_dismiss(cx.listener(|ws, _e, _w, cx| ws.close_popup(cx))),
                    )
                });
                let button = title_button(title).when_active(is_open).children(panel);
                // Android has no native menus, so its bar opens the
                // desktop's own drop-downs, whose submenu rows open on a
                // tap as well as on hover. A tap for the title too, so a
                // swipe along the bar stays a scroll.
                if ui::touch() {
                    button
                        .id(("menu-title", i))
                        .on_click(
                            cx.listener(move |ws, _e, _w, cx| ws.toggle_popup(Popup::Menu(i), cx)),
                        )
                        .into_any_element()
                } else {
                    button
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |ws, _e, _w, cx| ws.toggle_popup(Popup::Menu(i), cx)),
                        )
                        .into_any_element()
                }
            }),
    )
}

/// One menu panel: the rows of `entries`, plus any submenu that is open
/// beneath them.
///
/// `path` identifies this panel in the menu tree, so hovering a row can
/// name the submenu to open without the panels needing to know about each
/// other. `top`/`left` place the panel relative to whatever opened it.
pub(super) fn menu_panel(
    ws: &mut Workspace,
    entries: Vec<MenuEntry>,
    path: &[usize],
    top: f32,
    left: f32,
    cx: &mut Context<Workspace>,
) -> Popover {
    let rows: Vec<gpui::AnyElement> = entries
        .into_iter()
        .enumerate()
        .map(|(row, entry)| menu_entry_row(ws, entry, path, row, cx))
        .collect();
    // Keyed by depth: one menu and one chain of submenus is open at a
    // time, so depth tells the panels apart.
    Popover::new(("menu-panel", path.len()))
        .top(px(top))
        .left(px(left))
        .w(px(ui::metrics().menu_w))
        .children(rows)
}

pub(super) fn menu_entry_row(
    ws: &mut Workspace,
    entry: MenuEntry,
    path: &[usize],
    row: usize,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    match entry {
        MenuEntry::Sep => menu_separator().into_any_element(),
        MenuEntry::Cmd(id) => {
            let (label, hint) = command_presentation(ws, id)
                .map(|(title, binding)| (title.to_string(), keybind_hint(binding)))
                .unwrap_or_else(|| (id.to_string(), String::new()));
            menu_row(
                label,
                hint,
                move |ws, _e, _w, cx| {
                    ws.close_popup(cx);
                    ws.run_command(id, cx);
                },
                cx,
            )
            .into_any_element()
        }
        MenuEntry::Adjustment(kind) => menu_row(
            crate::ui::adjustment_name(kind).to_string(),
            String::new(),
            move |ws, _e, _w, cx| {
                ws.close_popup(cx);
                ws.add_adjustment(kind, cx);
            },
            cx,
        )
        .into_any_element(),
        MenuEntry::Filter(id) => {
            let name = filter_menu_label(ws, id);
            menu_row(
                name,
                String::new(),
                move |ws, _e, _w, cx| {
                    ws.close_popup(cx);
                    ws.open_filter_dialog(id, cx);
                },
                cx,
            )
            .into_any_element()
        }
        MenuEntry::Dynamic(label, item) => menu_row(
            label,
            String::new(),
            move |ws, _e, window, cx| {
                ws.close_popup(cx);
                run_app_item(ws, item, window, cx);
            },
            cx,
        )
        .into_any_element(),
        MenuEntry::App(label, item, kb) => menu_row_checked(
            label.to_string(),
            keybind_hint(kb),
            app_item_checked(ws, item),
            move |ws, _e, window, cx| {
                ws.close_popup(cx);
                run_app_item(ws, item, window, cx);
            },
            cx,
        )
        .into_any_element(),
        MenuEntry::Sub(label, children) => {
            let mut here = path.to_vec();
            here.push(row);
            let open = ws.open_submenu == here;
            let hover_path = here.clone();
            let tap_path = here.clone();
            let mut root = div().relative().child(
                MenuItem::new(label, label)
                    .submenu()
                    .highlighted(open)
                    // Photoshop opens submenus on hover, and the pointer has
                    // to cross the parent row to reach the child panel anyway.
                    .on_hover(cx.listener(move |ws, hovered, _w, cx| {
                        if *hovered && ws.open_submenu != hover_path {
                            ws.open_submenu = hover_path.clone();
                            cx.notify();
                        }
                    }))
                    // A finger cannot hover, so a tap opens it too (a
                    // finger's press lands the pointer on the row, which
                    // hovers it, but the tap is the gesture a finger means).
                    .on_click(cx.listener(move |ws, _e, _w, cx| {
                        if ws.open_submenu != tap_path {
                            ws.open_submenu = tap_path.clone();
                            cx.notify();
                        }
                    })),
            );
            if open {
                // Sits alongside its own row, clear of this panel's width.
                // Not wrapped in `deferred`: the panel containing this row
                // already is, and GPUI does not allow nesting them.
                let beside = ui::metrics().menu_w - 6.0;
                root = root.child(menu_panel(ws, children, &here, -4.0, beside, cx));
            }
            root.into_any_element()
        }
    }
}

// ===== sliders =====
