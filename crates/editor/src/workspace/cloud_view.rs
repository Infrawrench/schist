//! The Schist Cloud gallery: the same room as the local library — the
//! strip, the sidebar, the grouped grid, the tray, the right-click menu
//! — showing a remote library over the workspace socket. Everything
//! visual comes from `gallery_chrome`; what this file adds is the
//! remote half: cloud folders and buckets in the sidebar, assets
//! grouped by month or folder in the grid, the server-side search box,
//! and the dialogs behind the mutations. The browser build, which has
//! no local gallery, composes its whole gallery from these parts.
use super::cloud::CloudContext;
use super::gallery_chrome::{
    self as chrome, cell_frame, empty_note, grid_column, grid_frame, lead_probe, menu_frame,
    menu_row, menu_sep, pal, search_field, section_header, sidebar_link, sidebar_row_frame,
    DragGhost, GroupBy, MenuAction, PressExt as _, TrayInfo,
};
#[cfg(target_arch = "wasm32")]
use super::gallery_chrome::{group_chips, sidebar_caption, sidebar_column};
#[cfg(not(target_arch = "wasm32"))]
use super::library::GalleryDrag;
use super::*;
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct GalleryDrag {
    paths: Vec<PathBuf>,
}

use crate::ui;
use gpui::{AppContext as _, StatefulInteractiveElement as _};
use schist_cloud::{
    protocol::{map, value},
    Asset, Bucket, Filters, Folder, Rule, Scope, Value,
};
use schist_i18n::{t, tf, tn};
use schist_ui::{Heading, ProgressBar, Radio, TextInput};
use std::collections::BTreeMap;

/// A drag of remote items — assets or a folder — headed for a bucket.
#[derive(Clone)]
struct RemoteDrag {
    items: Vec<Value>,
    label: String,
}
pub(crate) struct DragLabel(pub String);
#[derive(Clone)]
pub(crate) struct LocalFolderDrag {
    pub path: PathBuf,
}
impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .bg(gpui::rgb(ui::palette().accent))
            .text_color(gpui::rgb(0xffffff))
            .child(self.0.clone())
    }
}
fn caption(text: impl Into<SharedString>) -> Heading {
    Heading::new(text)
}
fn form(
    ws: &mut Workspace,
    kind: &'static str,
    fields: Vec<(&'static str, String, String)>,
    cx: &mut Context<Workspace>,
) {
    ws.open_modal(Modal::Cloud { kind, fields }, cx);
}
fn field(
    key: &'static str,
    label: &str,
    value: impl Into<String>,
) -> (&'static str, String, String) {
    (key, label.into(), value.into())
}
/// How many of a rule's filters are set, for the bucket header.
fn filter_count(f: &Filters) -> usize {
    [
        f.mime_types.is_some(),
        f.tags.is_some(),
        f.edited.is_some(),
        f.content.is_some(),
        f.captured_after.is_some(),
        f.captured_before.is_some(),
        f.min_rating.is_some(),
        f.flag.is_some(),
        f.label.is_some(),
        f.bounds.is_some(),
    ]
    .into_iter()
    .filter(|set| *set)
    .count()
}

/// A smart bucket's rule as a header subtitle: the query in quotes,
/// then how many filters it adds.
fn rule_label(rule: &Rule) -> String {
    let mut parts = Vec::new();
    if !rule.text.trim().is_empty() {
        parts.push(format!("\u{201c}{}\u{201d}", rule.text.trim()));
    }
    match filter_count(&rule.filters) {
        0 => {}
        n => parts.push(tn("cloud.gallery.n_filters", n as u64)),
    }
    if parts.is_empty() {
        t("cloud.gallery.smart_bucket").to_string()
    } else {
        parts.join(" · ")
    }
}

/// A cloud folder's name, and its path from the top for a subtitle.
fn folder_names(folders: &[Folder], id: &str) -> (String, String) {
    let find = |id: &str| folders.iter().find(|f| f.id == id);
    let Some(folder) = find(id) else {
        return (t("common.folder").to_string(), String::new());
    };
    let mut path = vec![folder.name.clone()];
    let mut parent = folder.parent_id.clone();
    // A bounded walk: a cycle in the catalogue must not hang the
    // render.
    for _ in 0..32 {
        let Some(next) = parent.as_deref().and_then(find) else {
            break;
        };
        path.push(next.name.clone());
        parent = next.parent_id.clone();
    }
    path.reverse();
    (folder.name.clone(), path.join(" / "))
}

/// The folders as a tree: children under their parent, siblings by
/// name, as the file manager would show them, each with its depth. A
/// folder whose parent is off this page of the catalogue would
/// otherwise vanish, so orphans list at the top level.
fn folder_tree(folders: &[Folder]) -> Vec<(usize, Folder)> {
    fn walk(
        parent: Option<&str>,
        depth: usize,
        folders: &[Folder],
        out: &mut Vec<(usize, Folder)>,
    ) {
        if depth > 16 {
            return;
        }
        let mut children: Vec<&Folder> = folders
            .iter()
            .filter(|f| f.parent_id.as_deref() == parent)
            .collect();
        children.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        for child in children {
            out.push((depth, child.clone()));
            walk(Some(&child.id), depth + 1, folders, out);
        }
    }
    let mut ordered = Vec::new();
    walk(None, 0, folders, &mut ordered);
    let listed: std::collections::HashSet<&str> =
        ordered.iter().map(|(_, f)| f.id.as_str()).collect();
    let orphans: Vec<(usize, Folder)> = folders
        .iter()
        .filter(|f| !listed.contains(f.id.as_str()))
        .map(|f| (0, f.clone()))
        .collect();
    ordered.extend(orphans);
    ordered
}

/// The loaded assets grouped for the grid: a bucket or a search as
/// one strip, otherwise by month (newest first, a photo without a
/// capture time filing under its upload time) or by folder (the
/// unfiled last).
fn group_assets(
    assets: &[Asset],
    folders: &[Folder],
    buckets: &[Bucket],
    scope: &Scope,
    text: &str,
    group_by: GroupBy,
) -> Vec<(String, String, Vec<Asset>)> {
    if let Scope::Bucket { id } = scope {
        let bucket = buckets.iter().find(|b| &b.id == id);
        let name = bucket
            .map(|b| b.name.clone())
            .unwrap_or_else(|| t("cloud.gallery.bucket").to_string());
        let rule = bucket
            .and_then(|b| b.rule.as_ref())
            .map(rule_label)
            .unwrap_or_default();
        let title = if text.trim().is_empty() {
            tf!("cloud.gallery.bucket_title", name = name)
        } else {
            tf!("cloud.gallery.bucket_search_title", name = name)
        };
        return vec![(title, rule, assets.to_vec())];
    }
    if !text.trim().is_empty() {
        let title = match scope {
            Scope::Folder { id, .. } => {
                tf!(
                    "cloud.gallery.folder_search_title",
                    name = folder_names(folders, id).0
                )
            }
            _ => t("cloud.gallery.search_results").to_string(),
        };
        return vec![(title, String::new(), assets.to_vec())];
    }
    match group_by {
        GroupBy::Folder => {
            let mut groups: BTreeMap<(bool, String, String), Vec<Asset>> = BTreeMap::new();
            for asset in assets {
                let key = match &asset.folder_id {
                    Some(id) => {
                        let (name, path) = folder_names(folders, id);
                        (false, name, path)
                    }
                    None => (true, t("cloud.gallery.unfiled").to_string(), String::new()),
                };
                groups.entry(key).or_default().push(asset.clone());
            }
            groups
                .into_iter()
                .map(|((_, name, path), assets)| (name, path, assets))
                .collect()
        }
        GroupBy::Place => {
            // Keep the provider's north-to-south order as pages arrive.
            // A city can recur across pages, so remember its first position.
            let mut places = BTreeMap::new();
            let mut groups: Vec<(String, String, Vec<Asset>)> = Vec::new();
            let mut unlocated = Vec::new();
            for asset in assets {
                let Some(name) = &asset.place_name else {
                    unlocated.push(asset.clone());
                    continue;
                };
                let index = *places.entry(name).or_insert_with(|| {
                    groups.push((name.clone(), String::new(), Vec::new()));
                    groups.len() - 1
                });
                groups[index].2.push(asset.clone());
            }
            if !unlocated.is_empty() {
                groups.push((
                    t("cloud.gallery.no_location").into(),
                    String::new(),
                    unlocated,
                ));
            }
            groups
        }
        GroupBy::Date => {
            // The modification time can be the import date for an entire library.
            let mut months: BTreeMap<String, Vec<Asset>> = BTreeMap::new();
            for asset in assets {
                let key = asset
                    .captured_at
                    .map(|t| {
                        let minutes = asset.metadata.capture_offset_minutes.unwrap_or(0);
                        chrome::month_key((t as i64).saturating_add(i64::from(minutes) * 60))
                    })
                    .unwrap_or_default();
                months.entry(key).or_default().push(asset.clone());
            }
            months
                .into_iter()
                .rev()
                .map(|(key, mut assets)| {
                    assets.sort_by_key(|a| std::cmp::Reverse(a.captured_at));
                    (chrome::month_title(&key), String::new(), assets)
                })
                .collect()
        }
    }
}

impl Workspace {
    /// The order the provider sorts a page in: by relevance while
    /// searching, newest first by date, north to south by place,
    /// or by name under folder headers.
    pub(crate) fn cloud_sort(&self) -> String {
        if !self.cloud.query.text.trim().is_empty() {
            "relevance"
        } else {
            match self.gallery_group_by() {
                GroupBy::Date => "captured_desc",
                GroupBy::Place => "location",
                GroupBy::Folder => "name",
            }
        }
        .into()
    }

    /// The strip's Refresh: the folder and bucket lists and the current
    /// page, again.
    pub(crate) fn cloud_refresh(&mut self, cx: &mut Context<Self>) {
        self.cloud.gallery.close();
        self.cloud_refresh_catalogue();
        self.cloud_watch_assets(true);
        cx.notify();
    }

    /// The lead of the selection — what Enter opens and the tray names.
    pub(crate) fn cloud_lead_asset(&self) -> Option<Asset> {
        let id = self.cloud.selected.last()?;
        self.cloud.assets.iter().find(|a| &a.id == id).cloned()
    }

    fn cloud_asset(&self, id: &str) -> Option<Asset> {
        self.cloud.assets.iter().find(|a| a.id == id).cloned()
    }

    fn cloud_is_selected(&self, id: &str) -> bool {
        self.cloud.selected.iter().any(|s| s == id)
    }

    pub(crate) fn cloud_select_single(&mut self, id: String) {
        self.cloud.select_anchor = Some(id.clone());
        self.cloud.selected = vec![id];
    }

    fn cloud_toggle_selected(&mut self, id: String) {
        if let Some(at) = self.cloud.selected.iter().position(|s| s == &id) {
            self.cloud.selected.remove(at);
        } else {
            self.cloud.select_anchor = Some(id.clone());
            self.cloud.selected.push(id);
        }
    }

    /// Shift-click: select the display-order range from the anchor to
    /// this asset, which becomes the lead.
    fn cloud_select_range_to(&mut self, id: String) {
        let flat = self.cloud_flat_order();
        let anchor = self
            .cloud
            .select_anchor
            .clone()
            .unwrap_or_else(|| id.clone());
        let (Some(a), Some(b)) = (
            flat.iter().position(|p| p == &anchor),
            flat.iter().position(|p| p == &id),
        ) else {
            self.cloud_select_single(id);
            return;
        };
        let (lo, hi) = (a.min(b), a.max(b));
        let mut range: Vec<String> = flat[lo..=hi].to_vec();
        if a > b {
            range.reverse();
        }
        self.cloud.select_anchor = Some(anchor);
        self.cloud.selected = range;
    }

    /// Every asset the grid is showing, in display order — what arrows
    /// walk and Shift-clicks span.
    pub(crate) fn cloud_flat_order(&self) -> Vec<String> {
        self.cloud_grouped()
            .into_iter()
            .flat_map(|(_, _, assets)| assets)
            .map(|a| a.id)
            .collect()
    }

    /// The loaded photos grouped the way the sidebar's chips ask — the same
    /// readings the local grid has. A bucket or a search shows as one strip,
    /// exactly as locally.
    pub(crate) fn cloud_grouped(&self) -> Vec<(String, String, Vec<Asset>)> {
        group_assets(
            &self.cloud.assets,
            &self.cloud.folders,
            &self.cloud.buckets,
            &self.cloud.query.scope,
            &self.cloud.query.text,
            self.gallery_group_by(),
        )
    }

    /// A keystroke while the cloud search box has the keyboard.
    pub(crate) fn cloud_search_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::ui::LineEditKey;
        match self.cloud.search.key(ev, cx) {
            LineEditKey::Ignored => return false,
            LineEditKey::Changed => self.cloud_search_changed(cx),
            // Enter asks now rather than after the pause.
            LineEditKey::Submitted => self.cloud_search_apply(cx),
            LineEditKey::Moved => cx.notify(),
        }
        self.reset_caret_phase();
        true
    }

    /// The text changed: ask the provider after a short pause, so a
    /// word typed at speed is one query rather than six. Each change
    /// supersedes the last.
    fn cloud_search_changed(&mut self, cx: &mut Context<Self>) {
        self.cloud.search_seq += 1;
        let seq = self.cloud.search_seq;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |ws, cx| {
                if ws.cloud.search_seq == seq {
                    ws.cloud_search_apply(cx);
                }
            });
        })
        .detach();
    }

    /// Make the box's text the query.
    fn cloud_search_apply(&mut self, cx: &mut Context<Self>) {
        let text = self.cloud.search.text.trim().to_string();
        if self.cloud.query.text != text {
            self.cloud.query.text = text;
            self.cloud.query.offset = 0;
            self.cloud_watch_assets(true);
        }
        cx.notify();
    }

    /// Leave the search: clear the box and show the folder again.
    /// Wired into the always-on Escape path. Returns whether there was
    /// a search to leave.
    pub(crate) fn cloud_search_clear(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cloud.context.take().is_some() {
            cx.notify();
            return true;
        }
        let searching = self.cloud.search.active
            || !self.cloud.search.text.is_empty()
            || !self.cloud.query.text.is_empty();
        if !searching {
            return false;
        }
        self.cloud.search.clear();
        self.cloud.search_seq += 1;
        if !self.cloud.query.text.is_empty() {
            self.cloud.query.text.clear();
            self.cloud.query.offset = 0;
            self.cloud_watch_assets(true);
        }
        cx.notify();
        true
    }

    /// An arrow key while the cloud gallery has the keyboard: move the
    /// selection through the page in display order — left/right by
    /// one, up/down by a visual row.
    pub(crate) fn cloud_nav_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.cloud.search.active {
            return false;
        }
        if ev.keystroke.key == "space" {
            self.cloud_people_view(cx);
            return true;
        }
        let columns = self.cloud.grid.columns(self.gallery_thumb_px()) as isize;
        let step: isize = match ev.keystroke.key.as_str() {
            "left" => -1,
            "right" => 1,
            "up" => -columns,
            "down" => columns,
            _ => return false,
        };
        let flat = self.cloud_flat_order();
        if flat.is_empty() {
            return false;
        }
        let next = match self
            .cloud
            .selected
            .last()
            .and_then(|lead| flat.iter().position(|p| p == lead))
        {
            Some(at) => (at as isize + step).clamp(0, flat.len() as isize - 1) as usize,
            // Nothing selected yet: any arrow lands on the first photo.
            None => 0,
        };
        let lead = flat[next].clone();
        if ev.keystroke.modifiers.shift {
            // Shift+arrow: the range from the anchor to wherever the
            // lead moved, in display order.
            let anchor = self
                .cloud
                .select_anchor
                .clone()
                .unwrap_or_else(|| lead.clone());
            let a = flat.iter().position(|p| p == &anchor).unwrap_or(next);
            let (lo, hi) = (a.min(next), a.max(next));
            let mut range: Vec<String> = flat[lo..=hi].to_vec();
            if a > next {
                // The lead must stay last, so arrows keep moving it.
                range.reverse();
            }
            self.cloud.select_anchor = Some(anchor);
            self.cloud.selected = range;
        } else {
            self.cloud_select_single(lead);
        }
        self.cloud.grid.reveal = true;
        cx.notify();
        true
    }

    /// Nudge the grid until the keyboard-moved selection is on screen.
    pub(crate) fn cloud_reveal_tick(&mut self, cx: &mut Context<Self>) {
        if self.cloud.grid.reveal_tick() {
            cx.notify();
        }
    }

    /// Everything the right-click menu acts on: the selection when the
    /// clicked photo is in it, that photo alone otherwise.
    fn cloud_acting(&self, id: &str) -> Vec<String> {
        if self.cloud_is_selected(id) {
            self.cloud.selected.clone()
        } else {
            vec![id.to_string()]
        }
    }

    fn cloud_add_to_bucket(&mut self, bucket: String, ids: &[String]) {
        let items = ids
            .iter()
            .map(|id| map([("kind", "asset".into()), ("id", id.clone().into())]))
            .collect();
        self.cloud_drop_remote(bucket, items);
    }

    fn cloud_remove_from_bucket(&mut self, bucket: String, ids: &[String]) {
        self.cloud_mutate(
            "bucket.remove",
            vec![("id", bucket.into()), ("asset_ids", value(ids.to_vec()))],
        );
    }
}

/// The map-filter chip in the strip, when the cloud query carries a
/// drawn area — the one filter the gallery still offers beyond search.
pub(crate) fn filter_chip(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Option<gpui::AnyElement> {
    #[cfg(not(target_arch = "wasm32"))]
    if ws.cloud.query.filters.bounds.is_some() {
        return Some(
            chrome::filter_chip(
                t("cloud.gallery.map_filter_drawn_area").to_string(),
                |ws, cx| ws.open_map_filter(cx),
                |ws, cx| ws.clear_map_filter(cx),
                cx,
            )
            .into_any_element(),
        );
    }
    let _ = (ws, cx);
    None
}

/// The search box in the strip: the provider ranks the page by it.
pub(crate) fn search_box(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let placeholder: SharedString = if ws.cloud.connected {
        t("cloud.gallery.search_placeholder").into()
    } else {
        t("cloud.gallery.connecting").into()
    };
    search_field(
        ws,
        placeholder,
        |ws| &mut ws.cloud.search,
        Workspace::cloud_search_changed,
        |ws, _cx| ws.cloud.search.focus(),
        |ws, cx| {
            ws.cloud_search_clear(cx);
        },
        cx,
    )
}

/// What the tray says about the cloud gallery: the lead photo's name,
/// its Edit and Download buttons, the page's count.
pub(crate) fn tray_info(ws: &Workspace) -> TrayInfo {
    let lead = ws.cloud_lead_asset();
    let one = ws.cloud.selected.len() == 1;
    let mut notes = Vec::new();
    if ws.gallery_compact && ws.cloud.screening.pending > 0 {
        notes.push(tn(
            "cloud.gallery.screening_uploads",
            ws.cloud.screening.pending,
        ));
    }
    if ws.cloud.screening.blocked > 0 {
        notes.push(tn(
            "cloud.gallery.uploads_blocked",
            ws.cloud.screening.blocked,
        ));
    }
    if lead.as_ref().is_some_and(|a| a.edited) {
        notes.push(t("cloud.gallery.edited_note").to_string());
    }
    type Act = chrome::TrayAction;
    TrayInfo {
        edit: lead.clone().map(|asset| {
            Box::new(
                move |ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>| {
                    ws.cloud_open(asset.clone(), cx)
                },
            ) as Act
        }),
        extra: one.then(|| {
            (
                t("cloud.gallery.download"),
                Box::new(
                    |ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>| {
                        ws.cloud_download_selected(cx)
                    },
                ) as Act,
            )
        }),
        name: lead.map(|a| {
            if ws.cloud.opening.contains_key(&a.id) {
                tf!("cloud.status.opening", name = a.name)
            } else if let Some((_, error)) =
                ws.cloud.open_error.as_ref().filter(|(id, _)| id == &a.id)
            {
                tf!("cloud.error.named", name = a.name, error = error)
            } else {
                a.name
            }
        }),
        selected: ws.cloud.selected.len(),
        notes,
        count: if ws.cloud.load_error.is_some() && !ws.cloud.loaded {
            t("cloud.gallery.photos_unavailable").to_string()
        } else if ws.cloud.loaded {
            chrome::photo_count(ws.cloud.total as usize)
        } else if ws.cloud.connected {
            t("common.loading").to_string()
        } else {
            ws.cloud.message.clone()
        },
    }
}

/// A row for a remote folder or bucket that takes drops: local gallery
/// photos, a watched local folder and files from the file manager
/// upload; remote items add by reference to a bucket.
fn droppable(
    row: gpui::Stateful<gpui::Div>,
    bucket: Option<String>,
    folder: Option<String>,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let (b1, f1) = (bucket.clone(), folder.clone());
    let (b2, f2) = (bucket.clone(), folder.clone());
    let (b3, f3) = (bucket.clone(), folder.clone());
    let mut row = row
        .drag_over::<GalleryDrag>(|s, _, _, _| s.bg(gpui::rgb(pal().select_border)))
        .drag_over::<LocalFolderDrag>(|s, _, _, _| s.bg(gpui::rgb(pal().select_border)))
        .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(gpui::rgb(pal().select_border)))
        .on_drop(cx.listener(move |ws, drag: &GalleryDrag, _, cx| {
            cx.stop_propagation();
            ws.cloud_drop_local(b1.clone(), f1.clone(), drag.paths.clone(), cx)
        }))
        .on_drop(cx.listener(move |ws, drag: &LocalFolderDrag, _, cx| {
            cx.stop_propagation();
            ws.cloud_drop_local(b2.clone(), f2.clone(), vec![drag.path.clone()], cx)
        }))
        .on_drop(cx.listener(move |ws, drag: &ExternalPaths, _, cx| {
            cx.stop_propagation();
            ws.cloud_drop_local(b3.clone(), f3.clone(), drag.paths().to_vec(), cx)
        }));
    if let Some(bucket) = bucket {
        row = row
            .drag_over::<RemoteDrag>(|s, _, _, _| s.bg(gpui::rgb(pal().select_border)))
            .on_drop(cx.listener(move |ws, drag: &RemoteDrag, _, cx| {
                cx.stop_propagation();
                ws.cloud_drop_remote(bucket.clone(), drag.items.clone());
                cx.notify();
            }));
    }
    row
}

/// The cloud rows' badge: the one thing that tells a cloud folder or
/// bucket from a local one in the same list.
pub(crate) const CLOUD_GLYPH: &str = "\u{2601}";

/// The "+ New folder" answer for the cloud.
pub(crate) fn new_cloud_folder(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    form(
        ws,
        "new-folder",
        vec![field("cloud-name", t("cloud.dialog.folder_name"), "")],
        cx,
    )
}

/// The "+ New bucket" answer for the cloud: the same dialog as a local
/// bucket — name, search, an area on the map — sent to the provider.
/// The browser, which has no map, gets the name and search fields.
pub(crate) fn new_cloud_bucket(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    ws.cloud.form_target = None;
    ws.cloud.form_scope = match &ws.cloud.query.scope {
        Scope::Bucket { .. } => Scope::Library,
        s => s.clone(),
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A fresh rule: no leftover area from the import dialog or the
        // map filter can pass as this bucket's.
        ws.library.map.selection = None;
        ws.library.map.selection_name = None;
        ws.open_modal(
            Modal::BucketName {
                name: String::new(),
                query: String::new(),
                exclude_query: String::new(),
                photos: Vec::new(),
                editing: None,
                cloud: true,
                exclude_nsfw: false,
            },
            cx,
        );
        ws.focus_field("bucket-name", "");
    }
    #[cfg(target_arch = "wasm32")]
    form(
        ws,
        "new-bucket",
        vec![
            field("cloud-name", t("cloud.dialog.bucket_name"), ""),
            field("cloud-query", t("common.search"), ""),
            field(
                "cloud-check-exclude-nsfw",
                t("dialog.prefs.hide_flagged"),
                "",
            ),
        ],
        cx,
    );
}

/// Reopen the bucket dialog on a cloud bucket: rename it, give it a
/// rule, change or remove the one it has.
pub(crate) fn edit_cloud_bucket(ws: &mut Workspace, bucket: Bucket, cx: &mut Context<Workspace>) {
    ws.cloud.form_target = Some((bucket.id.clone(), bucket.revision));
    ws.cloud.form_scope = bucket
        .rule
        .as_ref()
        .map(|r| r.scope.clone())
        .unwrap_or(Scope::Library);
    let text = bucket
        .rule
        .as_ref()
        .map(|r| r.text.clone())
        .unwrap_or_default();
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Show the rule being edited: the shared map takes the
        // bucket's area (and jumps to it), or clears.
        match bucket.rule.as_ref().and_then(|r| r.filters.bounds.as_ref()) {
            Some(b) => ws.library.map.jump_to(
                t("cloud.dialog.saved_area"),
                crate::workspace::GeoBounds {
                    south: b.south,
                    north: b.north,
                    west: b.west,
                    east: b.east,
                },
            ),
            None => {
                ws.library.map.selection = None;
                ws.library.map.selection_name = None;
            }
        }
        ws.open_modal(
            Modal::BucketName {
                name: bucket.name.clone(),
                query: text,
                exclude_query: String::new(),
                photos: Vec::new(),
                editing: None,
                cloud: true,
                exclude_nsfw: bucket.exclude_nsfw,
            },
            cx,
        );
    }
    #[cfg(target_arch = "wasm32")]
    form(
        ws,
        "edit-bucket",
        vec![
            field(
                "cloud-name",
                t("cloud.dialog.bucket_name"),
                bucket.name.clone(),
            ),
            field("cloud-query", t("common.search"), text),
            field(
                "cloud-check-exclude-nsfw",
                t("dialog.prefs.hide_flagged"),
                if bucket.exclude_nsfw { "1" } else { "" },
            ),
        ],
        cx,
    );
}

/// Show the most immediate work first. Screening and face detection run
/// after an upload and have their own counts, independent of transfer bytes.
#[derive(Debug, PartialEq)]
struct LibraryActivity {
    label: String,
    fraction: Option<f32>,
    busy: bool,
}

fn library_activity(cloud: &super::cloud::CloudState) -> Option<LibraryActivity> {
    let mut fraction = None;
    let label = if !cloud.connected {
        if !cloud.loaded && cloud.load_error.is_none() {
            return None; // The cloud root already shows its initial spinner.
        }
        t("cloud.sidebar.offline").to_string()
    } else if let Some((done, total, label)) = cloud.transfer_progress() {
        if total > 0 {
            fraction = Some((done as f32 / total as f32).min(1.0));
        }
        label
    } else if cloud.screening.pending > 0 {
        tn("cloud.gallery.screening_uploads", cloud.screening.pending)
    } else if cloud.docs.values().any(|doc| !doc.detached && doc.sending) {
        t("cloud.status.saving").to_string()
    } else {
        let people = cloud.people.as_ref().filter(|p| p.pending > 0)?;
        tn("cloud.people.finding_faces", people.pending)
    };
    Some(LibraryActivity {
        label,
        fraction,
        busy: cloud.connected,
    })
}

fn activity_row(activity: LibraryActivity) -> impl IntoElement {
    div()
        .id("cloud-library-activity")
        .flex_none()
        .flex()
        .flex_col()
        .pl(px(20.0))
        .pr_2()
        .py_1()
        .gap_1()
        .text_size(px(11.0))
        .text_color(gpui::rgb(pal().text_dim))
        .tooltip(crate::ui::tip(activity.label.clone(), None))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .children(
                    activity
                        .busy
                        .then(|| chrome::loading_spinner("cloud-library-busy")),
                )
                .child(div().min_w_0().truncate().child(activity.label)),
        )
        .children(activity.fraction.map(|ratio| {
            ProgressBar::new(ratio)
                .colors(chrome::track_colors())
                .h(px(3.0))
        }))
}

/// The Schist Cloud rows of the FOLDERS list: the library itself as a
/// root, its folders as a tree beneath it, the page links — or, signed
/// out, the way in.
pub(crate) fn folder_rows(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Vec<gpui::AnyElement> {
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    if !crate::feature_enabled("schist-cloud") {
        return rows;
    }
    if ws.cloud.account.is_none() {
        rows.push(
            sidebar_link(
                format!("{CLOUD_GLYPH} {}", t("menu.cloud.sign_in")),
                |ws, _w, cx| ws.cloud_sign_in(cx),
                cx,
            )
            .into_any_element(),
        );
        return rows;
    }
    let showing = ws.cloud.show;
    let scope = ws.cloud.query.scope.clone();
    let activity = library_activity(&ws.cloud);
    // The whole library, the root the folders hang from.
    {
        let selected = showing && scope == Scope::Library;
        let row = sidebar_row_frame(
            "cloud-library",
            format!("{CLOUD_GLYPH} Schist Cloud"),
            ws.cloud
                .library_total
                .and_then(|count| usize::try_from(count).ok()),
            selected,
            0,
        )
        .children(
            (activity.is_none() && ws.cloud.library_total.is_none() && ws.cloud.is_loading())
                .then(|| chrome::loading_spinner("cloud-library-loading")),
        )
        .on_press(cx, |ws, _e: &chrome::Press, _w, cx| {
            ws.cloud.query.filters.person_id = None;
            ws.cloud_browse(Scope::Library, cx)
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|ws, ev: &MouseDownEvent, _w, cx| {
                ws.cloud.context = Some((ev.position, CloudContext::Library));
                #[cfg(not(target_arch = "wasm32"))]
                {
                    ws.library.context = None;
                }
                cx.notify();
            }),
        );
        rows.push(droppable(row, None, None, cx).into_any_element());
    }
    if let Some(activity) = activity {
        rows.push(activity_row(activity).into_any_element());
    }
    // The camera-roll backup's line, under the root it feeds.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(status) = ws.camera_sync_status() {
        rows.push(
            div()
                .pl(px(28.0))
                .pr_2()
                .pb_1()
                .text_size(px(10.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(status)
                .into_any_element(),
        );
    }
    let ordered = folder_tree(&ws.cloud.folders);
    for (i, (depth, folder)) in ordered.into_iter().enumerate() {
        let selected = showing && matches!(&scope, Scope::Folder { id, .. } if id == &folder.id);
        let browse = folder.id.clone();
        let context = folder.id.clone();
        let drag = RemoteDrag {
            items: vec![map([
                ("kind", "folder".into()),
                ("id", folder.id.clone().into()),
                ("recursive", true.into()),
            ])],
            label: folder.name.clone(),
        };
        let row = sidebar_row_frame(
            ("cloud-folder", i),
            format!("\u{25b8} {}", folder.name),
            folder
                .asset_count
                .and_then(|count| usize::try_from(count).ok()),
            selected,
            depth + 1,
        )
        .on_press(cx, move |ws, _e: &chrome::Press, _w, cx| {
            ws.cloud.query.filters.person_id = None;
            ws.cloud_browse(
                Scope::Folder {
                    id: browse.clone(),
                    recursive: true,
                },
                cx,
            )
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
                ws.cloud.context = Some((ev.position, CloudContext::Folder(context.clone())));
                #[cfg(not(target_arch = "wasm32"))]
                {
                    ws.library.context = None;
                }
                cx.notify();
            }),
        )
        .on_drag(drag, |drag, _, _, cx| {
            cx.new(|_| DragLabel(drag.label.clone()))
        });
        rows.push(droppable(row, None, Some(folder.id.clone()), cx).into_any_element());
    }
    rows.extend(catalogue_pages(true, ws, cx));
    rows
}

/// The Schist Cloud rows of the BUCKETS list, after the local ones.
pub(crate) fn bucket_rows(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Vec<gpui::AnyElement> {
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    if !crate::feature_enabled("schist-cloud") || ws.cloud.account.is_none() {
        return rows;
    }
    let showing = ws.cloud.show;
    let scope = ws.cloud.query.scope.clone();
    for (i, bucket) in ws.cloud.buckets.clone().into_iter().enumerate() {
        let this = Scope::Bucket {
            id: bucket.id.clone(),
        };
        let selected = showing && scope == this;
        let browse = bucket.id.clone();
        let context = bucket.id.clone();
        let label = if bucket.rule.is_some() {
            format!("{CLOUD_GLYPH} \u{2726} {}", bucket.name)
        } else {
            format!("{CLOUD_GLYPH} {}", bucket.name)
        };
        let row = sidebar_row_frame(
            ("cloud-bucket", i),
            label,
            bucket
                .asset_count
                .and_then(|count| usize::try_from(count).ok()),
            selected,
            0,
        )
        .on_press(cx, move |ws, _e: &chrome::Press, _w, cx| {
            ws.cloud.query.filters.person_id = None;
            ws.cloud_browse(Scope::Bucket { id: browse.clone() }, cx)
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
                ws.cloud.context = Some((ev.position, CloudContext::Bucket(context.clone())));
                #[cfg(not(target_arch = "wasm32"))]
                {
                    ws.library.context = None;
                }
                cx.notify();
            }),
        );
        rows.push(droppable(row, Some(bucket.id.clone()), None, cx).into_any_element());
    }
    rows.extend(catalogue_pages(false, ws, cx));
    // A library with more folders or buckets than one page lists gets
    // the finder; a smaller one has them all on screen already.
    if ws.cloud.folders_total > 500
        || ws.cloud.buckets_total > 500
        || !ws.cloud.catalogue.is_empty()
    {
        rows.push(
            sidebar_link(
                if ws.cloud.catalogue.is_empty() {
                    t("cloud.sidebar.find_folders_buckets").to_string()
                } else {
                    tf!("cloud.sidebar.showing", text = ws.cloud.catalogue)
                },
                |ws, _w, cx| {
                    form(
                        ws,
                        "catalogue",
                        vec![field(
                            "cloud-query",
                            t("cloud.dialog.name_contains"),
                            ws.cloud.catalogue.clone(),
                        )],
                        cx,
                    )
                },
                cx,
            )
            .into_any_element(),
        );
    }
    rows
}

/// Previous/More links under a folder or bucket list that overflows
/// one page of the catalogue.
fn catalogue_pages(
    folders: bool,
    ws: &Workspace,
    cx: &mut Context<Workspace>,
) -> Vec<gpui::AnyElement> {
    let (offset, total) = if folders {
        (ws.cloud.folders_offset, ws.cloud.folders_total)
    } else {
        (ws.cloud.buckets_offset, ws.cloud.buckets_total)
    };
    let mut links = Vec::new();
    if offset > 0 {
        links.push(
            sidebar_link(
                t("cloud.sidebar.previous"),
                move |ws, _w, cx| {
                    if folders {
                        ws.cloud.folders_offset = offset.saturating_sub(500);
                    } else {
                        ws.cloud.buckets_offset = offset.saturating_sub(500);
                    }
                    ws.cloud_refresh_catalogue();
                    cx.notify();
                },
                cx,
            )
            .into_any_element(),
        );
    }
    if offset + 500 < total {
        links.push(
            sidebar_link(
                t("cloud.sidebar.more"),
                move |ws, _w, cx| {
                    if folders {
                        ws.cloud.folders_offset = offset + 500;
                    } else {
                        ws.cloud.buckets_offset = offset + 500;
                    }
                    ws.cloud_refresh_catalogue();
                    cx.notify();
                },
                cx,
            )
            .into_any_element(),
        );
    }
    links
}

/// Why the cloud grid is bare.
fn empty_reason(ws: &Workspace) -> String {
    if let Some(error) = &ws.cloud.load_error {
        return tf!("cloud.gallery.could_not_load", error = error);
    }
    if !ws.cloud.connected {
        return ws.cloud.message.clone();
    }
    if !ws.cloud.loaded {
        return t("common.loading").into();
    }
    if !ws.cloud.query.text.trim().is_empty() {
        return t("cloud.gallery.empty_search").into();
    }
    if ws.cloud.query.filters.bounds.is_some() {
        return t("cloud.gallery.empty_map_filter").into();
    }
    if ws.cloud.query.filters.person_id.is_some() {
        return t("library.gallery.empty_person").into();
    }
    match &ws.cloud.query.scope {
        Scope::Bucket { id } => {
            let smart = ws
                .cloud
                .buckets
                .iter()
                .any(|b| &b.id == id && b.rule.is_some());
            if smart {
                t("cloud.gallery.empty_smart_bucket")
            } else {
                t("cloud.gallery.empty_bucket")
            }
        }
        Scope::Folder { .. } => t("cloud.gallery.empty_folder"),
        Scope::Library => t("cloud.gallery.empty_library"),
    }
    .into()
}

fn load_failure(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .child(empty_note(empty_reason(ws)))
        .child(chrome::gallery_button(
            t("common.refresh"),
            false,
            |ws, _, cx| ws.cloud_retry_assets(cx),
            cx,
        ))
}

/// The grid: month or folder headers with a rule, then wrapped
/// thumbnails, loading another batch as the end approaches the viewport.
pub(crate) fn grid(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    if ws.cloud.gallery.view.is_some() {
        super::cloud_gallery::view(ws, cx)
    } else {
        cloud_grid(ws, cx)
    }
}

fn cloud_grid(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    ws.cloud.begin_grid_frame();
    let cell = ws.gallery_thumb_px();
    let selected = ws.cloud.selected.clone();
    let mut sections = ws.cloud_grouped();
    if let Some(id) = &ws.cloud.query.filters.person_id {
        let name = if id == "unnamed" {
            t("cloud.people.unnamed_faces")
        } else {
            ws.cloud
                .people
                .as_ref()
                .and_then(|p| p.people.iter().find(|p| &p.id == id))
                .map(|p| {
                    if p.name.is_empty() {
                        t("cloud.people.skipped")
                    } else {
                        p.name.as_str()
                    }
                })
                .unwrap_or(t("cloud.people.person"))
        };
        for (title, _, _) in &mut sections {
            *title = tf!("cloud.gallery.people_title", name = name, title = title);
        }
    }
    let access: chrome::GridAccess = |ws| &mut ws.cloud.grid;
    let mut column = grid_column("cloud-grid", &ws.cloud.grid, access, cx);
    if ws.cloud.is_loading() {
        column = column.child(chrome::loading_note());
    }
    // Bucket/search grouping creates a section even with no assets. Do not
    // render its zero count until the first snapshot confirms it is empty.
    if !ws.cloud.loaded && ws.cloud.assets.is_empty() {
        if ws.cloud.load_error.is_some() {
            column = column.child(load_failure(ws, cx));
        } else if !ws.cloud.is_loading() {
            column = column.child(empty_note(empty_reason(ws)));
        }
        return grid_frame(column, &ws.cloud.grid, access, cx).into_any_element();
    }
    if sections.is_empty() && ws.cloud.load_error.is_none() {
        column = column.child(empty_note(empty_reason(ws)));
    }
    let columns = ws.cloud.grid.columns(cell);
    for (title, subtitle, assets) in sections {
        let detail = if !ws.cloud.loaded {
            t("cloud.gallery.updating").to_string()
        } else if subtitle.is_empty() {
            chrome::photo_count(assets.len())
        } else {
            tf!(
                "cloud.gallery.section_detail",
                subtitle = subtitle,
                n = assets.len()
            )
        };
        column = column.child(section_header(title, detail));
        let mut body = div().flex().flex_col();
        for row_assets in assets.chunks(columns) {
            let mut row = div().flex().flex_row().gap_2().mb_2();
            for asset in row_assets {
                row = row.child(cloud_cell(ws, asset.clone(), cell, &selected, cx));
            }
            body = body.child(row);
        }
        column = column.child(body);
    }
    if ws.cloud.load_error.is_some() {
        column = column.child(load_failure(ws, cx));
    } else if ws.cloud.is_loading_more() {
        column = column.child(chrome::loading_note());
    }
    // Prepaint covers wheel/touch scrolling, scrollbar drags, keyboard
    // navigation and a viewport that is taller than the loaded results.
    let entity = cx.entity();
    column = column.child(
        gpui::canvas(
            move |bounds, _window, cx| {
                entity.update(cx, |ws, cx| {
                    let view = ws.cloud.grid.bounds;
                    if view.size.height > px(0.0)
                        && bounds.origin.y <= view.origin.y + view.size.height * 2.5
                    {
                        ws.cloud_load_more(cx);
                    }
                });
            },
            |_, _, _, _| {},
        )
        .h(px(1.0))
        .w_full()
        .flex_shrink_0(),
    );
    grid_frame(column, &ws.cloud.grid, access, cx).into_any_element()
}

/// One remote photo's square: its thumbnail once fetched, the same
/// selection, drag and menu behaviour as a local cell.
fn cloud_cell(
    ws: &mut Workspace,
    asset: Asset,
    cell: f32,
    selected: &[String],
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let thumb = ws
        .cloud
        .thumbnails
        .get(&asset.id)
        .map(|(_, image)| image.clone());
    let layout = chrome::layout_tile(std::path::Path::new(&asset.name), cell, thumb.as_ref());
    let failed = layout.is_none()
        && (asset.thumbnail_url.is_none() || ws.cloud.thumbnail_failed.contains(&asset.id));
    let ghost_thumb = thumb.clone();
    let is_selected = selected.iter().any(|id| id == &asset.id);
    let is_lead = selected.last() == Some(&asset.id);
    let click = asset.clone();
    let context = asset.id.clone();
    let probe_id = asset.id.clone();
    let probe_entity = cx.entity();
    // Dragging carries the whole selection when the pressed cell is in
    // it, and just the pressed cell otherwise.
    let carried: Vec<String> = if is_selected {
        selected.to_vec()
    } else {
        vec![asset.id.clone()]
    };
    let drag = RemoteDrag {
        items: carried
            .iter()
            .map(|id| map([("kind", "asset".into()), ("id", id.clone().into())]))
            .collect(),
        label: if carried.len() == 1 {
            asset.name.clone()
        } else {
            tn("common.n_photos", carried.len() as u64)
        },
    };
    cell_frame(
        SharedString::from(format!("cloud-cell-{}", asset.id)),
        cell,
        is_selected,
        if layout.is_some() { None } else { thumb },
        failed,
        asset.edited,
        asset.mime_type.starts_with("video/"),
    )
    .children(layout)
    .child(
        gpui::canvas(
            move |bounds, _window, cx| {
                probe_entity.update(cx, |ws, _| {
                    let view = ws.cloud.grid.bounds;
                    let top = bounds.origin.y - view.origin.y;
                    ws.cloud.buffer_grid_tile(
                        &probe_id,
                        top.into(),
                        (top + bounds.size.height).into(),
                        view.size.height.into(),
                    );
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full(),
    )
    .children(super::cloud_gallery::badge(&asset))
    .children(ws.cloud.opening.contains_key(&asset.id).then(|| {
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000080))
            .child(schist_ui::Spinner::new("cloud-open-spinner").color(0xffffff))
    }))
    .on_drag(drag, move |drag, _offset, _window, cx| {
        let label = drag.label.clone();
        let count = drag.items.len();
        let thumb = ghost_thumb.clone();
        cx.new(|_| DragGhost {
            label,
            thumb,
            count,
            size: cell,
        })
    })
    .on_press(cx, move |ws, ev: &chrome::Press, _w, cx| {
        ws.cloud.search.active = false;
        let id = click.id.clone();
        if ev.modifiers.platform || ev.modifiers.control {
            // ⌘-click: in or out, keeping the rest.
            ws.cloud_toggle_selected(id);
        } else if ev.modifiers.shift {
            ws.cloud_select_range_to(id);
        } else if ev.click_count >= 2 {
            ws.cloud_select_single(id);
            ws.cloud_open(click.clone(), cx);
        } else if !ws.cloud_is_selected(&id) {
            // A plain press on an unselected photo selects it —
            // and on a selected one keeps the selection, so a
            // drag can carry the lot.
            ws.cloud_select_single(id);
        }
        ws.cloud.context = None;
        cx.notify();
    })
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
            ws.cloud.search.active = false;
            // Right-click acts on the selection when it lands in
            // it, on this photo alone otherwise.
            if !ws.cloud_is_selected(&context) {
                ws.cloud_select_single(context.clone());
            }
            ws.cloud.context = Some((ev.position, CloudContext::Photo(context.clone())));
            #[cfg(not(target_arch = "wasm32"))]
            {
                ws.library.context = None;
            }
            cx.notify();
        }),
    )
    .children(is_lead.then(|| lead_probe(|ws| &mut ws.cloud.grid, cx)))
}

/// The cloud gallery's right-click menu: on a photo, a folder row or a
/// bucket row.
pub(crate) fn context_menu(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Option<gpui::AnyElement> {
    if !crate::feature_enabled("schist-cloud") {
        return None;
    }
    let (position, target) = ws.cloud.context.clone()?;
    let dismiss: fn(&mut Workspace) = |ws| ws.cloud.context = None;
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    let row = |rows: &mut Vec<gpui::AnyElement>,
               label: String,
               act: MenuAction,
               cx: &mut Context<Workspace>| {
        rows.push(menu_row(label, dismiss, act, cx));
    };
    let share_rows = |rows: &mut Vec<gpui::AnyElement>,
                      kind: &'static str,
                      id: &str,
                      cx: &mut Context<Workspace>| {
        for (label, revoke) in [
            (t("cloud.share.copy"), false),
            (t("cloud.share.stop"), true),
        ] {
            let id = id.to_owned();
            row(
                rows,
                label.into(),
                std::rc::Rc::new(move |ws, _, cx| {
                    ws.cloud_gallery_link(kind, &id, revoke);
                    cx.notify();
                }),
                cx,
            );
        }
        rows.push(menu_sep());
    };
    match target {
        CloudContext::Photo(id) => {
            let acting = ws.cloud_acting(&id);
            let n = acting.len();
            if let Some(asset) = ws.cloud_asset(&id) {
                let full = asset.clone();
                row(
                    &mut rows,
                    t("dialog.open.open_in_editor").into(),
                    std::rc::Rc::new(move |ws, _, cx| {
                        ws.cloud_open_in(full.clone(), GalleryTarget::Editor, cx)
                    }),
                    cx,
                );
                row(
                    &mut rows,
                    t("common.edit").into(),
                    std::rc::Rc::new(move |ws, _w, cx| ws.cloud_open(asset.clone(), cx)),
                    cx,
                );
            }
            if n == 1 {
                row(
                    &mut rows,
                    t("cloud.menu.view_people").into(),
                    std::rc::Rc::new(|ws, _, cx| ws.cloud_people_view(cx)),
                    cx,
                );
                row(
                    &mut rows,
                    t("cloud.gallery.download").into(),
                    std::rc::Rc::new(|ws, _w, cx| ws.cloud_download_selected(cx)),
                    cx,
                );
            }
            super::cloud_gallery::menu(ws, &mut rows, cx);
            rows.push(menu_sep());
            for bucket in ws.cloud.buckets.clone() {
                let add = acting.clone();
                row(
                    &mut rows,
                    tf!("cloud.menu.add_to_bucket", name = bucket.name),
                    std::rc::Rc::new(move |ws, _w, _cx| {
                        ws.cloud_add_to_bucket(bucket.id.clone(), &add)
                    }),
                    cx,
                );
            }
            row(
                &mut rows,
                t("cloud.menu.add_to_new_bucket").into(),
                std::rc::Rc::new(|ws, _w, cx| new_cloud_bucket(ws, cx)),
                cx,
            );
            if let Scope::Bucket { id: bucket } = ws.cloud.query.scope.clone() {
                let remove = acting.clone();
                row(
                    &mut rows,
                    if n > 1 {
                        tf!("cloud.menu.remove_n_from_bucket", n = n)
                    } else {
                        t("cloud.menu.remove_from_bucket").into()
                    },
                    std::rc::Rc::new(move |ws, _w, _cx| {
                        ws.cloud_remove_from_bucket(bucket.clone(), &remove)
                    }),
                    cx,
                );
            }
            rows.push(menu_sep());
            if let Some(asset) = ws.cloud_asset(&id) {
                row(
                    &mut rows,
                    t("cloud.menu.delete_from_cloud").into(),
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.cloud.form_target = Some((asset.id.clone(), asset.revision));
                        form(ws, "delete-asset", vec![], cx)
                    }),
                    cx,
                );
            }
        }
        CloudContext::Library => {
            row(
                &mut rows,
                t("cloud.menu.upload_files_here").into(),
                std::rc::Rc::new(|ws, _w, cx| ws.cloud_pick_upload_to(None, None, false, cx)),
                cx,
            );
            row(
                &mut rows,
                t("cloud.menu.upload_folder_here").into(),
                std::rc::Rc::new(|ws, _w, cx| ws.cloud_pick_upload_to(None, None, true, cx)),
                cx,
            );
            #[cfg(not(target_arch = "wasm32"))]
            row(
                &mut rows,
                t("cloud.menu.download_everything").into(),
                std::rc::Rc::new(|ws, _w, cx| ws.cloud_download_scope(Scope::Library, cx)),
                cx,
            );
            rows.push(menu_sep());
            row(
                &mut rows,
                t("cloud.menu.new_folder").into(),
                std::rc::Rc::new(|ws, _w, cx| {
                    ws.cloud.form_target = None;
                    new_cloud_folder(ws, cx)
                }),
                cx,
            );
            #[cfg(any(target_os = "ios", target_os = "android"))]
            {
                rows.push(menu_sep());
                row(
                    &mut rows,
                    t("cloud.sync.menu").into(),
                    std::rc::Rc::new(|ws, _w, cx| ws.camera_sync_prompt(cx)),
                    cx,
                );
            }
        }
        CloudContext::Folder(id) => {
            let folder = ws.cloud.folders.iter().find(|f| f.id == id).cloned()?;
            share_rows(&mut rows, "folder", &id, cx);
            let into_files = folder.id.clone();
            row(
                &mut rows,
                t("cloud.menu.upload_files_here").into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.cloud_pick_upload_to(None, Some(into_files.clone()), false, cx)
                }),
                cx,
            );
            let into_dir = folder.id.clone();
            row(
                &mut rows,
                t("cloud.menu.upload_folder_here").into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.cloud_pick_upload_to(None, Some(into_dir.clone()), true, cx)
                }),
                cx,
            );
            #[cfg(not(target_arch = "wasm32"))]
            {
                let download = folder.id.clone();
                row(
                    &mut rows,
                    t("cloud.menu.download_folder").into(),
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.cloud_download_scope(
                            Scope::Folder {
                                id: download.clone(),
                                recursive: true,
                            },
                            cx,
                        )
                    }),
                    cx,
                );
            }
            rows.push(menu_sep());
            let rename = folder.clone();
            row(
                &mut rows,
                t("cloud.menu.rename").into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.cloud.form_target = Some((rename.id.clone(), rename.revision));
                    form(
                        ws,
                        "rename-folder",
                        vec![field("cloud-name", t("common.name"), rename.name.clone())],
                        cx,
                    )
                }),
                cx,
            );
            let parent = folder.id.clone();
            row(
                &mut rows,
                t("cloud.menu.new_folder_inside").into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.cloud.form_target = Some((parent.clone(), 0));
                    form(
                        ws,
                        "new-subfolder",
                        vec![field("cloud-name", t("cloud.dialog.folder_name"), "")],
                        cx,
                    )
                }),
                cx,
            );
            rows.push(menu_sep());
            let delete = folder;
            row(
                &mut rows,
                t("cloud.menu.delete").into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.cloud.form_target = Some((delete.id.clone(), delete.revision));
                    form(
                        ws,
                        "delete-folder",
                        vec![(
                            "cloud-check-contents",
                            t("cloud.dialog.delete_contents_check").into(),
                            String::new(),
                        )],
                        cx,
                    )
                }),
                cx,
            );
        }
        CloudContext::Cluster(ids) => {
            rows.push(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(11.0))
                    .text_color(gpui::rgb(ui::palette().text_dim))
                    .child(tn("cloud.menu.photos_in_marker", ids.len() as u64))
                    .into_any_element(),
            );
            for bucket in ws.cloud.buckets.clone() {
                let add = ids.clone();
                row(
                    &mut rows,
                    tf!("cloud.menu.add_all_to_bucket", name = bucket.name),
                    std::rc::Rc::new(move |ws, _w, _cx| {
                        ws.cloud_add_to_bucket(bucket.id.clone(), &add)
                    }),
                    cx,
                );
            }
            row(
                &mut rows,
                t("cloud.menu.add_all_to_new_bucket").into(),
                std::rc::Rc::new(|ws, _w, cx| new_cloud_bucket(ws, cx)),
                cx,
            );
        }
        CloudContext::Person(id) => {
            let person = ws
                .cloud
                .people
                .as_ref()
                .and_then(|p| p.people.iter().find(|p| p.id == id))
                .cloned()?;
            let rename = person.clone();
            row(
                &mut rows,
                t("cloud.menu.rename_or_merge").into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.open_modal(
                        Modal::Cloud {
                            kind: "people-rename",
                            fields: vec![
                                ("cloud-person-id", "".into(), rename.id.clone()),
                                ("cloud-name", t("common.name").into(), rename.name.clone()),
                            ],
                        },
                        cx,
                    )
                }),
                cx,
            );
            let visibility = person.clone();
            row(
                &mut rows,
                if person.hidden {
                    t("cloud.people.show")
                } else {
                    t("cloud.people.hide")
                }
                .into(),
                std::rc::Rc::new(move |ws, _, cx| {
                    ws.cloud_mutate(
                        "people.visibility",
                        vec![
                            ("id", visibility.id.clone().into()),
                            ("hidden", (!visibility.hidden).into()),
                        ],
                    );
                    if ws.cloud.query.filters.person_id.as_ref() == Some(&visibility.id) {
                        ws.cloud_person(None, cx);
                    }
                    cx.notify();
                }),
                cx,
            );
            rows.push(menu_sep());
            row(
                &mut rows,
                if person.name.is_empty() {
                    t("cloud.people.restore")
                } else {
                    t("cloud.menu.forget_person")
                }
                .into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.cloud_mutate("people.forget", vec![("id", person.id.clone().into())]);
                    cx.notify();
                }),
                cx,
            );
        }
        CloudContext::Bucket(id) => {
            let bucket = ws.cloud.buckets.iter().find(|b| b.id == id).cloned()?;
            share_rows(&mut rows, "bucket", &id, cx);
            let edit = bucket.clone();
            row(
                &mut rows,
                t("cloud.menu.edit_bucket").into(),
                std::rc::Rc::new(move |ws, _w, cx| edit_cloud_bucket(ws, edit.clone(), cx)),
                cx,
            );
            // How many the bucket holds: the row's count, or the page
            // total when the bucket is the one on screen.
            let on_screen = ws.cloud.show
                && ws.cloud.loaded
                && matches!(&ws.cloud.query.scope, Scope::Bucket { id: on } if on == &bucket.id);
            let count = if on_screen {
                Some(ws.cloud.total)
            } else {
                bucket.asset_count
            };
            let counted = |label: &str| match count {
                Some(n) => tf!("cloud.menu.counted", label = label, n = n),
                None => label.to_string(),
            };
            let select = bucket.id.clone();
            row(
                &mut rows,
                counted(t("cloud.menu.select_all")),
                std::rc::Rc::new(move |ws, _w, cx| ws.cloud_select_all_bucket(select.clone(), cx)),
                cx,
            );
            if !ws.cloud.selected.is_empty() {
                let add = ws.cloud.selected.clone();
                let into = bucket.id.clone();
                row(
                    &mut rows,
                    tf!("cloud.menu.add_selected", n = add.len()),
                    std::rc::Rc::new(move |ws, _w, _cx| ws.cloud_add_to_bucket(into.clone(), &add)),
                    cx,
                );
            }
            rows.push(menu_sep());
            #[cfg(not(target_arch = "wasm32"))]
            {
                let zip = bucket.clone();
                row(
                    &mut rows,
                    counted(t("cloud.menu.save_all_zip")),
                    std::rc::Rc::new(move |ws, _w, cx| ws.cloud_zip_bucket(zip.clone(), cx)),
                    cx,
                );
                let batch = bucket.clone();
                row(
                    &mut rows,
                    counted(t("cloud.menu.process_all")),
                    std::rc::Rc::new(move |ws, _w, cx| ws.cloud_process_bucket(batch.clone(), cx)),
                    cx,
                );
            }
            let moving = bucket.clone();
            row(
                &mut rows,
                t("cloud.menu.move_all_to_folder").into(),
                std::rc::Rc::new(move |ws, _w, cx| ws.cloud_move_bucket(&moving, cx)),
                cx,
            );
            rows.push(menu_sep());
            // A smart bucket's matches come back on the next pass; only
            // the hand-added photos are the user's to clear.
            let clear = bucket.clone();
            row(
                &mut rows,
                if bucket.rule.is_some() {
                    t("cloud.menu.clear_added").into()
                } else {
                    t("cloud.menu.clear_bucket").into()
                },
                std::rc::Rc::new(move |ws, _w, _cx| ws.cloud_clear_bucket(&clear)),
                cx,
            );
            let delete = bucket;
            row(
                &mut rows,
                t("cloud.menu.delete_bucket").into(),
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.cloud.form_target = Some((delete.id.clone(), delete.revision));
                    form(ws, "delete-bucket", vec![], cx)
                }),
                cx,
            );
        }
    }
    Some(menu_frame(position, rows, dismiss, cx))
}

/// The same offer on first launch, explicit sign-in and signed-out uploads.
/// Only the secondary link needs a provider domain.
fn cloud_welcome(cx: &mut Context<Workspace>) -> gpui::AnyElement {
    let palette = ui::palette();
    let benefit = |icon: &'static str, text: &'static str| {
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .child(schist_ui::icon(icon, 20., palette.link)),
            )
            .child(div().flex_1().min_w_0().text_size(px(14.)).child(text))
    };
    let body = div()
        .flex()
        .flex_col()
        .px_2()
        .py_2()
        .gap_3()
        .child(
            div()
                .text_size(px(22.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .pb_1()
                .child(t("cloud.welcome.headline")),
        )
        .child(benefit("photo-camera", t("cloud.welcome.backup")))
        .child(benefit("search", t("cloud.welcome.search")))
        .child(benefit("photo-editor", t("cloud.welcome.edit")))
        .child(
            ui::button(
                t("cloud.dialog.sign_in_title"),
                true,
                |ws, _, cx| {
                    ws.close_modal(cx);
                    ws.cloud_login(schist_cloud::DEFAULT_DOMAIN.into(), cx);
                },
                cx,
            )
            .mt_2()
            .w_full()
            .h(px(44.))
            .rounded_md()
            .text_size(px(15.))
            .font_weight(gpui::FontWeight::SEMIBOLD),
        );
    let actions = div()
        .w_full()
        .px_2()
        .flex()
        .items_center()
        .justify_between()
        .child(
            schist_ui::Link::new("cloud-custom-provider", t("cloud.welcome.custom"))
                .text_size(px(12.))
                .py_2()
                .on_click(cx.listener(|ws, _, _, cx| {
                    form(
                        ws,
                        "sign-in",
                        vec![field("cloud-domain", t("cloud.dialog.domain"), "")],
                        cx,
                    );
                    ws.focus_field("cloud-domain", "");
                })),
        )
        .child(ui::button(
            t("cloud.sync.not_now"),
            false,
            |ws, _, cx| ws.close_modal(cx),
            cx,
        ));
    ui::modal_frame(t("menu.file.schist_cloud"), 448., body, actions).into_any_element()
}

pub(crate) fn dialog(
    ws: &mut Workspace,
    kind: &'static str,
    fields: Vec<(&'static str, String, String)>,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    #[cfg(not(target_arch = "wasm32"))]
    if kind == "camera-sync" {
        return super::camera_sync::form(ws, &fields, cx);
    }
    if kind == "cloud-welcome" {
        return cloud_welcome(cx);
    }
    if kind == "metadata" {
        return super::cloud_gallery::metadata_dialog(ws, fields, cx);
    }
    if kind == "storage-warning" {
        let message = fields
            .first()
            .map(|(_, _, value)| value.clone())
            .unwrap_or_default();
        let body = div().child(message);
        let actions = ui::button(t("common.ok"), true, |ws, _, cx| ws.close_modal(cx), cx);
        return ui::modal_frame(t("cloud.dialog.storage_title"), 540.0, body, actions)
            .into_any_element();
    }
    if kind == "people-view" {
        return super::cloud_people::viewer(ws, fields, cx);
    }
    let title = match kind {
        "people-rename" => t("cloud.dialog.people_rename_title"),
        "face-name" | "face-add" => t("cloud.dialog.face_name_title"),
        "sign-in" => t("cloud.welcome.custom"),
        "search" => t("cloud.dialog.search_title"),
        "catalogue" => t("cloud.dialog.catalogue_title"),
        "new-folder" | "new-subfolder" => t("cloud.dialog.new_folder_title"),
        "new-bucket" => t("cloud.dialog.new_bucket_title"),
        "edit-bucket" => t("cloud.dialog.edit_bucket_title"),
        "rename-folder" => t("cloud.dialog.rename_folder_title"),
        "delete-folder" => t("cloud.dialog.delete_folder_title"),
        "delete-bucket" => t("cloud.dialog.delete_bucket_title"),
        "delete-asset" => t("cloud.dialog.delete_asset_title"),
        "upload-layout" => t("cloud.design.title"),
        "upload-document" => t("cloud.dialog.upload_document_title"),
        "move-items" => t("cloud.dialog.move_items_title"),
        "upload-folder" => t("cloud.dialog.upload_folder_title"),
        "download" => t("cloud.dialog.download_title"),
        _ => "Schist Cloud",
    };
    let mut body = div().flex().flex_col().gap_2();
    if kind == "sign-in" {
        body = body.child(t("cloud.welcome.domain_hint"));
    }
    if matches!(kind, "face-name" | "face-add") {
        if let Some(preview) = super::cloud_people::naming_preview(ws, &fields) {
            body = body.child(preview);
        }
    }
    if kind == "face-name" {
        let get = |key: &str| {
            fields
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, _, v)| v.clone())
                .unwrap_or_default()
        };
        let person = get("cloud-person-id");
        let identity = ws
            .cloud
            .people
            .as_ref()
            .and_then(|s| s.people.iter().find(|p| p.id == person));
        let hidden = identity.is_some_and(|p| p.hidden);
        let skip = if person.is_empty() {
            Some(("face.skip", t("cloud.people.skip")))
        } else if identity.is_some_and(|p| p.name.is_empty()) {
            Some(("people.forget", t("cloud.people.restore")))
        } else {
            None
        };
        let visibility = if hidden {
            ("face.show", t("cloud.people.show"))
        } else {
            ("face.hide", t("cloud.people.hide"))
        };
        for (method, label) in skip.into_iter().chain([visibility]) {
            let id = person.clone();
            let asset = get("cloud-asset-id");
            let revision = get("cloud-revision").parse::<u64>().unwrap_or_default();
            let face = get("cloud-face-id");
            body = body.child(chrome::gallery_button(
                label,
                false,
                move |ws, _, cx| {
                    if method == "people.forget" {
                        ws.cloud_mutate(method, vec![("id", id.clone().into())]);
                    } else {
                        ws.cloud_mutate(
                            method,
                            vec![
                                ("asset_id", asset.clone().into()),
                                ("revision", revision.into()),
                                ("face_id", face.clone().into()),
                            ],
                        );
                    }
                    ws.close_modal(cx);
                    if !id.is_empty() && ws.cloud.query.filters.person_id.as_ref() == Some(&id) {
                        ws.cloud_person(None, cx);
                    }
                },
                cx,
            ));
        }
    }
    if kind == "people-rename" {
        let id = fields
            .iter()
            .find(|(k, _, _)| *k == "cloud-person-id")
            .map(|(_, _, v)| v.clone())
            .unwrap_or_default();
        body = body
            .child(t("cloud.dialog.people_rename_note"))
            .child(chrome::gallery_button(
                t("cloud.dialog.forget_person"),
                false,
                move |ws, _, cx| {
                    ws.cloud_mutate("people.forget", vec![("id", id.clone().into())]);
                    ws.close_modal(cx);
                },
                cx,
            ));
    }
    if kind.starts_with("delete-") {
        body = body.child(caption(match kind {
            "delete-folder" => t("cloud.dialog.delete_folder_note"),
            "delete-asset" => t("cloud.dialog.delete_asset_note"),
            _ => t("cloud.dialog.delete_bucket_note"),
        }));
    }
    if kind == "upload-layout" {
        body = body.child(t("cloud.design.note"));
    }
    if kind == "upload-folder" {
        body = body.child(caption(t("cloud.dialog.upload_folder_note")));
    }
    if kind == "move-items" {
        body = body.child(caption(t("cloud.dialog.move_items_note")));
    }
    if kind.ends_with("bucket") && !kind.starts_with("delete") {
        body = body.child(caption(t("cloud.dialog.bucket_rule_note")));
    }
    let mut invalid_domain = false;
    for (key, label, committed) in fields {
        if label.is_empty() {
            continue;
        }
        if key.starts_with("cloud-check-") {
            // A yes/no field: "1" when ticked, empty otherwise.
            let entity = cx.entity();
            body = body.child(
                schist_ui::Checkbox::new(key, label.clone(), committed == "1").on_change(
                    move |checked, _window, cx| {
                        let value = if *checked { "1" } else { "" }.to_string();
                        entity.update(cx, |ws, cx| {
                            ws.update_modal(|modal| {
                                if let Modal::Cloud { fields, .. } = modal {
                                    if let Some((_, _, v)) =
                                        fields.iter_mut().find(|(k, _, _)| *k == key)
                                    {
                                        *v = value.clone();
                                    }
                                }
                            });
                            cx.notify();
                        });
                    },
                ),
            );
            continue;
        }
        if key == "cloud-download-format" {
            let mut options = vec![(String::new(), t("cloud.dialog.format_current").to_string())];
            if let Some(capabilities) = &ws.cloud.capabilities {
                if capabilities.original_download {
                    options.push(("original".into(), t("cloud.dialog.format_original").into()));
                }
                let mut seen = std::collections::HashSet::new();
                for format in &capabilities.formats {
                    if !format.can_export {
                        continue;
                    }
                    for extension in &format.extensions {
                        if extension != "original"
                            && schist_cloud::transfer::valid_format(extension)
                            && seen.insert(extension.clone())
                        {
                            options.push((
                                extension.clone(),
                                tf!(
                                    "cloud.dialog.format_with_extension",
                                    name = format.name,
                                    extension = extension
                                ),
                            ));
                        }
                    }
                }
            }
            let mut choices = div()
                .id("cloud-download-formats")
                .flex()
                .flex_col()
                .gap_1()
                .max_h(px(320.0))
                .overflow_y_scroll();
            for (id, name) in options {
                choices = choices.child(
                    Radio::new(
                        SharedString::from(format!("radio-{id}")),
                        name,
                        id == committed,
                    )
                    .on_select(cx.listener(move |ws, _e, _w, cx| {
                        ws.update_modal(|modal| {
                            if let Modal::Cloud { fields, .. } = modal {
                                if let Some((_, _, selected)) = fields
                                    .iter_mut()
                                    .find(|(key, _, _)| *key == "cloud-download-format")
                                {
                                    *selected = id.clone();
                                }
                            }
                        });
                        cx.notify();
                    })),
                );
            }
            body = body.child(ui::field_row(t("cloud.dialog.format"), choices));
            continue;
        }
        if key == "cloud-folder" {
            let mut choices = div().flex().flex_col().gap_1();
            for (id, name) in
                std::iter::once((String::new(), t("cloud.gallery.unfiled").to_string())).chain(
                    ws.cloud
                        .folders
                        .iter()
                        .map(|f| (f.id.clone(), f.name.clone())),
                )
            {
                choices = choices.child(
                    Radio::new(
                        SharedString::from(format!("radio-{id}")),
                        name,
                        id == committed,
                    )
                    .on_select(cx.listener(move |ws, _e, _w, cx| {
                        ws.update_modal(|modal| {
                            if let Modal::Cloud { fields, .. } = modal {
                                if let Some((_, _, v)) =
                                    fields.iter_mut().find(|(k, _, _)| *k == "cloud-folder")
                                {
                                    *v = id.clone();
                                }
                            }
                        });
                        cx.notify();
                    })),
                );
            }
            body = body.child(ui::field_row(t("common.folder"), choices));
            continue;
        }
        let active = ws.focused_field == Some(key);
        let shown = if active {
            ws.field_buffer.clone()
        } else {
            committed.clone()
        };
        let domain_error = if key == "cloud-domain" {
            let error = schist_cloud::auth::domain(&shown).err();
            invalid_domain = error.is_some();
            error.filter(|_| !shown.trim().is_empty())
        } else {
            None
        };
        let input = TextInput::new(key, shown)
            .label(label.clone())
            .on_change(cx.listener(crate::workspace::Workspace::field_changed))
            .cursor(ws.field_cursor)
            .selection(ws.field_selection())
            .active(active)
            .caret_on(ws.caret_on())
            .on_focus(cx.listener(move |ws, press: &ui::TextPress, _, cx| {
                ws.press_field(key, committed.clone(), press);
                cx.notify();
            }))
            .on_select_to(cx.listener(move |ws, offset: &usize, _, cx| {
                ws.drag_field(key, *offset);
                cx.notify();
            }));
        if key == "cloud-domain" {
            body = body.child(input.w_full().placeholder(label));
            if let Some(error) = domain_error {
                body = body.child(
                    div()
                        .text_color(gpui::rgb(ui::palette().warning))
                        .child(error.to_string()),
                );
            }
        } else {
            body = body.child(ui::field_row(label, input.w(px(270.0))));
        }
    }
    let actions = div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children((kind == "sign-in").then(|| {
            ui::button(
                t("common.back"),
                false,
                |ws, _, cx| form(ws, "cloud-welcome", vec![], cx),
                cx,
            )
        }))
        .child(ui::button(
            t("common.cancel"),
            false,
            |ws, _, cx| ws.close_modal(cx),
            cx,
        ))
        .child(
            ui::button(
                if kind == "sign-in" {
                    t("cloud.dialog.continue_in_browser")
                } else if kind == "download" {
                    t("cloud.gallery.download")
                } else if kind == "move-items" {
                    t("cloud.dialog.move")
                } else if matches!(kind, "upload-folder" | "upload-document" | "upload-layout") {
                    t("cloud.dialog.upload")
                } else if kind.starts_with("delete-") {
                    t("common.delete")
                } else {
                    t("common.apply")
                },
                true,
                move |ws, _, cx| {
                    if invalid_domain {
                        return;
                    }
                    ws.commit_focused_field();
                    let Some(Modal::Cloud { fields, .. }) = ws.modal.clone() else {
                        return;
                    };
                    match ws.cloud_submit(kind, fields, cx) {
                        Ok(()) => ws.close_modal(cx),
                        Err(e) => {
                            ws.status = e.to_string().into();
                            ws.cloud.message = e.to_string();
                            cx.notify();
                        }
                    }
                },
                cx,
            )
            .disabled(invalid_domain),
        );
    let width = if kind == "sign-in" { 448. } else { 620. };
    ui::modal_frame(title, width, body, actions).into_any_element()
}

/// The browser's gallery: the cloud room on its own, since the web has
/// no watched folders. The same strip, sidebar, grid and tray.
#[cfg(target_arch = "wasm32")]
pub(super) fn browser_gallery(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    let context_menu = context_menu(ws, cx);
    let sidebar = sidebar_column("cloud-sidebar")
        .child(group_chips(ws.gallery_group_by(), &GroupBy::ALL, cx))
        .child(sidebar_caption(t("cloud.sidebar.folders")))
        .children(folder_rows(ws, cx))
        .child(sidebar_link(
            t("cloud.sidebar.new_folder"),
            |ws, _w, cx| new_cloud_folder(ws, cx),
            cx,
        ))
        .child(sidebar_caption(t("cloud.sidebar.buckets")))
        .children(bucket_rows(ws, cx))
        .children(super::cloud_people::rows(ws, cx))
        .child(sidebar_link(
            t("cloud.sidebar.new_bucket"),
            |ws, _w, cx| new_cloud_bucket(ws, cx),
            cx,
        ));
    let root = div()
        .flex()
        .flex_col()
        .flex_grow()
        .min_h(px(0.0))
        .bg(gpui::rgb(pal().grid_bg))
        .text_color(gpui::rgb(pal().text))
        .track_focus(&ws.focus)
        .on_key_down(cx.listener(|ws, ev: &gpui::KeyDownEvent, window, cx| {
            if ws.modal_key(ev, window, cx) {
                return;
            }
            if ws.gallery_key(ev, cx) {
                cx.stop_propagation();
            }
        }))
        .child(chrome::top_strip(ws, cx))
        .children(
            (ws.cloud.account.is_none() && ws.cloud.message != t("cloud.msg.not_signed_in")).then(
                || {
                    div()
                        .px_3()
                        .py_2()
                        .text_size(px(12.0))
                        .child(ws.cloud.message.clone())
                },
            ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_grow()
                .min_h(px(0.0))
                .child(sidebar)
                .child(grid(ws, cx)),
        )
        .child(chrome::tray(ws, cx))
        .children(context_menu)
        .into_any_element();
    ws.cloud_reveal_tick(cx);
    root
}

#[cfg(test)]
mod grouping_tests {
    use super::*;

    #[test]
    fn sidebar_activity_tracks_actual_work_and_disappears_when_idle() {
        let mut cloud = super::super::cloud::CloudState::default();
        assert_eq!(library_activity(&cloud), None);
        cloud.connected = true;
        cloud.loaded = true;
        cloud.people = Some(schist_cloud::People {
            enabled: true,
            pending: 3,
            failed: 1,
            ..Default::default()
        });
        cloud.screening.pending = 7;
        cloud.progress = Some((2, 8, "Transfer".into()));
        let activity = library_activity(&cloud).unwrap();
        assert!(activity.busy);
        assert_eq!(activity.label, "Transfer");
        assert_eq!(activity.fraction, Some(0.25));
        cloud.connected = false;
        assert!(!library_activity(&cloud).unwrap().busy);
        cloud.connected = true;
        cloud.progress = Some((0, 0, "Checking".into()));
        assert!(library_activity(&cloud).unwrap().fraction.is_none());
        cloud.progress = None;
        assert_eq!(
            library_activity(&cloud).unwrap().label,
            tn("cloud.gallery.screening_uploads", 7)
        );
        cloud.screening.pending = 0;
        assert_eq!(
            library_activity(&cloud).unwrap().label,
            tn("cloud.people.finding_faces", 3)
        );
        cloud.people.as_mut().unwrap().pending = 0;
        assert_eq!(library_activity(&cloud), None);
    }

    #[test]
    fn places_preserve_provider_order_with_unlocated_photos_last() {
        let mut older = asset("older", None, Some(10), 100);
        older.place_name = Some("New York City".into());
        let mut newer = asset("newer", None, Some(20), 50);
        newer.place_name = older.place_name.clone();
        let mut tokyo = asset("tokyo", None, None, 30);
        tokyo.place_name = Some("Tokyo".into());
        let assets = [asset("missing", None, None, 40), tokyo, older, newer];
        let groups = group_assets(&assets, &[], &[], &Scope::Library, "", GroupBy::Place);
        assert_eq!(
            groups.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(),
            ["Tokyo", "New York City", "No location"]
        );
        assert_eq!(
            groups[1]
                .2
                .iter()
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>(),
            ["older", "newer"]
        );
    }

    fn asset(id: &str, folder: Option<&str>, captured: Option<u64>, modified: u64) -> Asset {
        Asset {
            metadata: Default::default(),
            faces: Vec::new(),
            moderation: None,
            id: id.into(),
            folder_id: folder.map(str::to_string),
            name: format!("{id}.jpg"),
            mime_type: "image/jpeg".into(),
            revision: 1,
            size: 1,
            edited: false,
            tags: vec![],
            rating: 0,
            captured_at: captured,
            modified_at: modified,
            thumbnail_url: None,
            place_name: None,
            location: None,
        }
    }
    fn folder(id: &str, parent: Option<&str>, name: &str) -> Folder {
        Folder {
            id: id.into(),
            parent_id: parent.map(str::to_string),
            name: name.into(),
            revision: 1,
            asset_count: Some(0),
        }
    }
    const MARCH_2024: u64 = 1_710_504_000;
    const APRIL_2024: u64 = 1_713_096_000;
    const JAN_2023: u64 = 1_673_000_000;

    #[test]
    fn months_come_newest_first_and_missing_capture_dates_stay_undated() {
        let assets = vec![
            asset("old", None, Some(JAN_2023), APRIL_2024),
            asset("march-a", None, Some(MARCH_2024), 0),
            asset("undated-april", None, None, APRIL_2024),
            asset("march-b", None, Some(MARCH_2024 + 60), 0),
        ];
        let groups = group_assets(&assets, &[], &[], &Scope::Library, "", GroupBy::Date);
        let titles: Vec<&str> = groups.iter().map(|(t, _, _)| t.as_str()).collect();
        assert_eq!(
            titles,
            ["March 2024", "January 2023", t("library.month.undated")]
        );
        let march: Vec<&str> = groups[0].2.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(march, ["march-b", "march-a"], "newest first inside a month");
        assert_eq!(groups[2].2[0].id, "undated-april");
    }

    #[test]
    fn date_groups_keep_the_month_recorded_by_the_camera() {
        let mut photo = asset("late-september", None, Some(1790816400), 0);
        photo.metadata.capture_offset_minutes = Some(-420);
        let groups = group_assets(&[photo], &[], &[], &Scope::Library, "", GroupBy::Date);
        assert_eq!(groups[0].0, "September 2026");
    }

    #[test]
    fn folders_group_by_name_with_their_path_and_the_unfiled_last() {
        let folders = vec![
            folder("root", None, "Trips"),
            folder("child", Some("root"), "Alps"),
            folder("zoo", None, "Zoo"),
        ];
        let assets = vec![
            asset("z", Some("zoo"), None, 1),
            asset("loose", None, None, 1),
            asset("a", Some("child"), None, 1),
            asset("gone", Some("missing"), None, 1),
        ];
        let groups = group_assets(&assets, &folders, &[], &Scope::Library, "", GroupBy::Folder);
        let heads: Vec<(&str, &str)> = groups
            .iter()
            .map(|(t, s, _)| (t.as_str(), s.as_str()))
            .collect();
        assert_eq!(
            heads,
            [
                ("Alps", "Trips / Alps"),
                ("Folder", ""),
                ("Zoo", "Zoo"),
                ("Unfiled", ""),
            ]
        );
    }

    #[test]
    fn a_bucket_or_a_search_is_one_strip() {
        let buckets = vec![Bucket {
            exclude_nsfw: false,
            id: "b".into(),
            name: "Summer".into(),
            revision: 1,
            asset_count: Some(2),
            rule: Some(Rule {
                scope: Scope::Library,
                text: "beach".into(),
                filters: Filters {
                    min_rating: Some(3),
                    ..Default::default()
                },
            }),
        }];
        let assets = vec![
            asset("x", None, Some(JAN_2023), 0),
            asset("y", None, Some(APRIL_2024), 0),
        ];
        let scope = Scope::Bucket { id: "b".into() };
        let groups = group_assets(&assets, &[], &buckets, &scope, "", GroupBy::Date);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "Bucket · Summer");
        assert_eq!(groups[0].1, "\u{201c}beach\u{201d} · 1 filter");
        assert_eq!(groups[0].2.len(), 2, "the provider's order is kept");
        let folders = vec![folder("f", None, "Trips")];
        let scope = Scope::Folder {
            id: "f".into(),
            recursive: true,
        };
        let groups = group_assets(&assets, &folders, &[], &scope, "sun", GroupBy::Folder);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "Trips · Search results");
    }

    #[test]
    fn the_sidebar_tree_nests_children_sorts_siblings_and_keeps_orphans() {
        let folders = vec![
            folder("b", None, "Beta"),
            folder("a", None, "Alpha"),
            folder("a2", Some("a"), "Zed"),
            folder("a1", Some("a"), "Apple"),
            folder("lost", Some("off-page"), "Lost"),
        ];
        let tree = folder_tree(&folders);
        let tree: Vec<(usize, &str)> = tree.iter().map(|(d, f)| (*d, f.name.as_str())).collect();
        assert_eq!(
            tree,
            [
                (0, "Alpha"),
                (1, "Apple"),
                (1, "Zed"),
                (0, "Beta"),
                (0, "Lost")
            ]
        );
    }
}
