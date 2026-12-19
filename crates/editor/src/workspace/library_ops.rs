//! Bulk actions on gallery photos: move them to a folder (sidecars in
//! tow — the versioning invariant is that edits live beside their
//! photo), pack them into a ZIP, revert them to their originals, and
//! run the batch dialog's recipe (turn, upscale, adjust) over them as
//! versioned edits or flat copies. Everything here runs on the
//! background executor with the tray narrating.

use super::library::backing_psd;
use super::*;
use schist_i18n::{t, tf, tn};
use std::path::Path;

impl Workspace {
    /// Move photos into a folder, each with its edit sidecar and
    /// versions, then rescan. The gallery's drag-to-folder.
    pub(super) fn move_photos_to(
        &mut self,
        paths: Vec<PathBuf>,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let selected: std::collections::HashSet<_> = paths.iter().cloned().collect();
        let paths: Vec<_> = paths
            .into_iter()
            .filter(|path| {
                schist_gallery::variants::original(path)
                    .is_none_or(|original| !selected.contains(&original))
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        if paths
            .iter()
            .any(|path| schist_gallery::variants::original(path).is_some())
        {
            self.status = t("variants.move_original").into();
            cx.notify();
            return;
        }
        if paths.iter().any(|path| {
            self.library
                .edit_backings
                .values()
                .chain(self.library.pending_backing.iter().map(|(_, p)| p))
                .any(|open| schist_gallery::variants::capture(open) == *path)
        }) {
            self.status = t("variants.close").into();
            cx.notify();
            return;
        }
        self.status = schist_i18n::tn!(
            "library.ops.moving",
            paths.len() as u64,
            dest = dest.display()
        )
        .into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut moved = 0usize;
                    let mut relocated = Vec::new();
                    for path in &paths {
                        let variants = schist_gallery::variants::stored(path);
                        match move_photo(path, &dest) {
                            Ok(()) => {
                                moved += 1;
                            }
                            Err(err) => {
                                log::error!("move failed for {}: {err:#}", path.display())
                            }
                        }
                        // Relocate decisions only when the original actually
                        // moved; failed or rolled-back transfers keep them here.
                        if let Some(pair) = relocated_original(path, &dest) {
                            let target_variants = schist_gallery::variants::directory(&pair.1);
                            for variant in variants {
                                if let Some(dir) = &target_variants {
                                    relocated.push((
                                        variant.clone(),
                                        dir.join(variant.file_name().unwrap()),
                                    ));
                                }
                            }
                            relocated.push(pair);
                        }
                    }
                    (moved, paths.len(), dest, relocated)
                })
                .await;
            this.update(cx, |ws, cx| {
                let (moved, asked, dest, relocated) = result;
                for (from, to) in relocated {
                    schist_gallery::culling::moved(&mut ws.library.culling, &from, &to);
                    for bucket in &mut ws.library.buckets {
                        for path in bucket.photos.iter_mut().chain(bucket.matches.iter_mut()) {
                            if *path == from {
                                *path = to.clone();
                            }
                        }
                    }
                }
                ws.library.culling_changed();
                if let Err(error) = ws.library.save_checked() {
                    ws.library.culling_error = Some(tf!("library.ops.save_failed", error = error));
                }
                ws.library.comparison = None;
                ws.status = if moved == asked {
                    schist_i18n::tn!(
                        "library.ops.moved",
                        moved as u64,
                        dest = crate::ui::shown_path(&dest)
                    )
                    .into()
                } else {
                    tf!(
                        "library.ops.moved_partial",
                        n = moved,
                        total = asked,
                        dest = dest.display()
                    )
                    .into()
                };
                // The moved paths are gone; so is their selection.
                ws.library.selected.clear();
                ws.library_rescan(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Pack photos into a ZIP wherever the save prompt says.
    pub(super) fn save_photos_zip(
        &mut self,
        paths: Vec<PathBuf>,
        suggested: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The content filter holds at the door too: with it on, flagged
        // photos never leave in an archive, whoever asked.
        let (paths, held) = self
            .library
            .zip_candidates(paths, self.view.gallery_hide_nsfw);
        if paths.is_empty() {
            if held > 0 {
                self.status = tf!("library.zip.nothing_all_held", n = held).into();
                cx.notify();
            }
            return;
        }
        let dir = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        let rx = self.prompt_for_new_path(&dir, Some(&suggested), cx);
        let codecs = self.registry.shared_codecs();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(out))) = rx.await else { return };
            let total = paths.len();
            // One photo at a time, rendered then written straight into
            // the archive: a camera roll's worth of PNGs would not fit
            // in memory at once, and rendering is slow enough that the
            // tray owes the count.
            let target = out.clone();
            let opened = cx
                .background_executor()
                .spawn(async move { ZipWriter::create(&target) })
                .await;
            let mut writer = match opened {
                Ok(writer) => writer,
                Err(err) => {
                    log::error!("zip failed: {err:#}");
                    this.update(cx, |ws, cx| {
                        ws.status = tf!("library.zip.failed", error = err).into();
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            let mut written = 0usize;
            for (done, path) in paths.into_iter().enumerate() {
                let job_codecs = codecs.clone();
                let job_path = path.clone();
                let (returned, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut writer = writer;
                        let result = zip_entry(&job_codecs, &job_path)
                            .and_then(|(name, bytes)| writer.add(&name, &bytes));
                        (writer, result)
                    })
                    .await;
                writer = returned;
                match result {
                    Ok(()) => written += 1,
                    Err(err) => log::warn!("zip: skipping {}: {err:#}", path.display()),
                }
                let keep = this.update(cx, |ws, cx| {
                    ws.status = tf!("library.zip.progress", n = done + 1, total = total).into();
                    cx.notify();
                });
                if keep.is_err() {
                    return;
                }
            }
            let finished = cx
                .background_executor()
                .spawn(async move { writer.finish() })
                .await;
            this.update(cx, |ws, cx| {
                let held_note = match held {
                    0 => String::new(),
                    n => format!(" {}", tn("library.zip.n_held", n as u64)),
                };
                ws.status = match finished {
                    Ok(()) if written == total => format!(
                        "{}{held_note}",
                        schist_i18n::tn!(
                            "library.zip.done",
                            written as u64,
                            dest = crate::ui::shown_path(&out)
                        )
                    )
                    .into(),
                    Ok(()) => format!(
                        "{}{held_note}",
                        tf!(
                            "library.zip.done_partial",
                            n = written,
                            total = total,
                            dest = out.display()
                        )
                    )
                    .into(),
                    Err(err) => {
                        log::error!("zip failed: {err:#}");
                        tf!("library.zip.failed", error = err).into()
                    }
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Open the Save Image As dialog for one photo. PNG by default (the
    /// one format every build exports), the photo's own pixel size
    /// read up front so the scale slider can speak in pixels.
    pub(super) fn open_save_image_as(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        #[cfg(not(target_arch = "wasm32"))]
        if schist_gallery::is_video(&path) {
            self.open_video(path, cx);
            return;
        }
        let codec = self
            .registry
            .codecs()
            .find(|c| c.can_export() && c.extensions().contains(&"png"))
            .or_else(|| self.registry.codecs().find(|c| c.can_export()))
            .map(|c| c.id());
        let Some(codec) = codec else {
            self.status = t("library.ops.no_export_format").into();
            cx.notify();
            return;
        };
        // The original's size stands in for the edit's: an edit keeps
        // its photo's canvas in all but the rarest cases, and reading
        // a header beats decoding a sidecar just to label a slider.
        let size = image::image_dimensions(&path).ok();
        self.open_modal(
            Modal::SaveImageAs {
                path,
                codec,
                options: schist_plugin_api::ExportOptions::default(),
                scale: 1.0,
                size,
            },
            cx,
        );
    }

    /// Save one photo — its edit when it has one — as a flat image in
    /// the chosen format, shrunk by `scale`.
    pub fn save_photo_as(
        &mut self,
        path: PathBuf,
        codec_id: &'static str,
        options: schist_plugin_api::ExportOptions,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let codecs = self.registry.shared_codecs();
        let Some(codec) = codecs.iter().find(|c| c.id() == codec_id).cloned() else {
            return;
        };
        let ext = codec.extensions().first().copied().unwrap_or("png");
        let stem = schist_gallery::variants::export_stem(&path);
        let suggested = if scale < 0.999 {
            format!("{stem}@{}%.{ext}", (scale * 100.0).round() as u32)
        } else {
            format!("{stem}.{ext}")
        };
        let dir = path
            .parent()
            .map(|p| p.to_path_buf())
            .or_else(|| std::env::var("HOME").ok().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let rx = self.prompt_for_new_path(&dir, Some(&suggested), cx);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(out))) = rx.await else { return };
            let target = out.clone();
            let result =
                cx.background_executor()
                    .spawn(async move {
                        render_photo_as(&codecs, &codec, &path, &options, scale, &target)
                    })
                    .await;
            this.update_in(cx, |ws, _window, cx| {
                ws.status = match result {
                    Ok((w, h)) => tf!(
                        "library.ops.saved_size",
                        name = crate::ui::shown_path(&out),
                        w = w,
                        h = h
                    )
                    .into(),
                    Err(err) => {
                        log::error!("save image as failed: {err:#}");
                        tf!("library.ops.save_failed", error = err).into()
                    }
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Open several photos as editor tabs, each backed by its sidecar
    /// like a double-click would, up to [`DROP_OPEN_CAP`].
    pub(super) fn open_photos_in_tabs(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let total = paths.len();
        let opening = total.min(DROP_OPEN_CAP);
        for path in paths.into_iter().take(DROP_OPEN_CAP) {
            self.open_from_gallery(path, cx);
        }
        if total > opening {
            self.status = tf!("library.ops.opening_first", n = opening, total = total).into();
            cx.notify();
        }
    }

    /// Ask for a folder, then move the photos there — the menu's route
    /// to what dragging onto a folder row does.
    pub(super) fn move_photos_prompt(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let rx = self.prompt_for_paths(
            gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(t("library.ops.move_here").into()),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut dirs))) = rx.await else {
                return;
            };
            let Some(dest) = dirs.pop() else { return };
            this.update_in(cx, |ws, _window, cx| ws.move_photos_to(paths, dest, cx))
                .ok();
        })
        .detach();
    }

    /// Put photos back to their originals: each edit sidecar goes into
    /// `versions/` (nothing is lost — it is one more version) and the
    /// gallery shows the untouched photo again.
    pub(super) fn revert_photos(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut reverted = 0usize;
        let mut preserve_error = None;
        for path in &paths {
            if schist_gallery::variants::original(path).is_some() {
                continue;
            }
            let Some(psd) = backing_psd(path).filter(|p| p.exists()) else {
                continue;
            };
            if let Err(err) = keep_sidecar_version(&psd) {
                log::error!(
                    "could not preserve edit before reverting {}: {err}",
                    psd.display()
                );
                preserve_error = Some(err.to_string());
                continue;
            }
            match std::fs::remove_file(&psd) {
                Ok(()) => {
                    reverted += 1;
                    self.library.thumbs.remove(path);
                }
                Err(err) => log::error!("revert failed for {}: {err:#}", path.display()),
            }
        }
        self.status = match reverted {
            0 => t("library.ops.nothing_to_revert").into(),
            n => tn("library.ops.reverted", n as u64).into(),
        };
        if let Some(error) = preserve_error {
            self.status = tf!("versions.revert_failed", n = reverted, error = error).into();
        }
        self.library_rescan(cx);
        cx.notify();
    }

    /// Right-click ▸ Process…: the batch dialog over these photos.
    pub(super) fn open_batch_process(&mut self, photos: Vec<PathBuf>, cx: &mut Context<Self>) {
        let photos: Vec<_> = photos
            .into_iter()
            .filter(|p| !schist_gallery::is_video(p))
            .collect();
        if photos.is_empty() {
            return;
        }
        let codec = self
            .registry
            .codecs()
            .find(|c| c.can_export() && c.extensions().contains(&"jpg"))
            .or_else(|| {
                self.registry
                    .codecs()
                    .find(|c| c.can_export() && c.extensions().contains(&"png"))
            })
            .or_else(|| self.registry.codecs().find(|c| c.can_export()))
            .map(|c| c.id());
        let Some(codec) = codec else {
            self.status = t("library.ops.no_export_format").into();
            cx.notify();
            return;
        };
        self.open_modal(
            Modal::BatchProcess {
                photos,
                recipe: BatchRecipe::default(),
                target: BatchTarget::Edit,
                codec,
                options: schist_plugin_api::ExportOptions {
                    quality: 92,
                    ..Default::default()
                },
            },
            cx,
        );
    }

    /// The dialog's Run: settle where the results go, then start.
    #[allow(clippy::too_many_arguments)]
    pub fn run_batch(
        &mut self,
        photos: Vec<PathBuf>,
        recipe: BatchRecipe,
        target: BatchTarget,
        codec_id: &'static str,
        options: schist_plugin_api::ExportOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let photos: Vec<_> = photos
            .into_iter()
            .filter(|p| !schist_gallery::is_video(p))
            .collect();
        if photos.is_empty() {
            return;
        }
        if recipe.is_empty() {
            self.status = t("library.batch.nothing_to_do").into();
            cx.notify();
            return;
        }
        let codecs = self.registry.shared_codecs();
        let flat = codecs.iter().find(|c| c.id() == codec_id).cloned();
        match target {
            BatchTarget::Edit => self.batch_photos(photos, recipe, BatchSink::Edit, cx),
            BatchTarget::Beside => {
                let Some(codec) = flat else { return };
                self.batch_photos(
                    photos,
                    recipe,
                    BatchSink::Copies {
                        dir: None,
                        codec,
                        options,
                    },
                    cx,
                )
            }
            BatchTarget::Folder => {
                let Some(codec) = flat else { return };
                let rx = self.prompt_for_paths(
                    gpui::PathPromptOptions {
                        files: false,
                        directories: true,
                        multiple: false,
                        prompt: Some(t("library.batch.save_copies_here").into()),
                    },
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(mut dirs))) = rx.await else {
                        return;
                    };
                    let Some(dir) = dirs.pop() else { return };
                    this.update_in(cx, |ws, _window, cx| {
                        ws.batch_photos(
                            photos,
                            recipe,
                            BatchSink::Copies {
                                dir: Some(dir),
                                codec,
                                options,
                            },
                            cx,
                        )
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Run the recipe over every photo, one at a time on the background
    /// executor — a neural upscale is seconds per megapixel, and a camera
    /// roll's worth of documents would not fit in memory together.
    fn batch_photos(
        &mut self,
        photos: Vec<PathBuf>,
        recipe: BatchRecipe,
        sink: BatchSink,
        cx: &mut Context<Self>,
    ) {
        if photos.is_empty() {
            return;
        }
        let total = photos.len();
        self.status = tn("library.batch.processing", total as u64).into();
        cx.notify();
        let codecs = self.registry.shared_codecs();
        let recipe = Arc::new(recipe);
        let sink = Arc::new(sink);
        cx.spawn(async move |this, cx| {
            let mut failed = 0usize;
            for (done, path) in photos.into_iter().enumerate() {
                let job_codecs = codecs.clone();
                let job_recipe = recipe.clone();
                let job_sink = sink.clone();
                let job_path = path.clone();
                let result =
                    cx.background_executor()
                        .spawn(async move {
                            process_photo(&job_codecs, &job_path, &job_recipe, &job_sink)
                        })
                        .await;
                let keep = this.update(cx, |ws, cx| {
                    match result {
                        Ok(out) => {
                            // The grid renders from the sidecar once it
                            // exists; the cached thumbnail is the old one.
                            ws.library.thumbs.remove(&path);
                            ws.status = tf!(
                                "library.batch.progress",
                                n = done + 1,
                                total = total,
                                name = out.display()
                            )
                            .into();
                        }
                        Err(err) => {
                            failed += 1;
                            log::error!("batch failed for {}: {err:#}", path.display());
                            ws.status = tf!("library.batch.failed", error = err).into();
                        }
                    }
                    cx.notify();
                });
                if keep.is_err() {
                    return;
                }
            }
            this.update(cx, |ws, cx| {
                if failed == 0 {
                    ws.status = tn("library.batch.done", total as u64).into();
                } else {
                    ws.status = tf!(
                        "library.batch.done_partial",
                        n = total - failed,
                        total = total
                    )
                    .into();
                }
                ws.library_rescan(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// Where a batch run writes.
enum BatchSink {
    /// Each photo's sidecar, versioned.
    Edit,
    /// Flat copies: beside the originals when `dir` is None.
    Copies {
        dir: Option<PathBuf>,
        codec: Arc<dyn schist_plugin_api::CodecPlugin>,
        options: schist_plugin_api::ExportOptions,
    },
}

/// Copy a sidecar into its `versions/` directory, stamped, before it
/// is replaced — every save of an edit is a version, automatically.
pub(super) fn keep_sidecar_version(path: &Path) -> std::io::Result<()> {
    schist_gallery::versions::keep(path).map(|_| ())
}

/// A path that nothing occupies yet: `name.ext`, else `name-2.ext`,
/// `name-3.ext`… Batch output never overwrites a file it did not
/// just write.
fn unclaimed(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem}-{n}.{ext}")))
        .find(|p| !p.exists())
        .expect("the counter is unbounded")
}

/// Run the recipe over one photo and write the result where the sink
/// says. Blocking and, with an upscale in the recipe, heavy.
fn process_photo(
    codecs: &[Arc<dyn schist_plugin_api::CodecPlugin>],
    path: &Path,
    recipe: &BatchRecipe,
    sink: &BatchSink,
) -> anyhow::Result<PathBuf> {
    let _variant_lock = schist_gallery::variants::original(path)
        .map(|capture| schist_gallery::xmp::lock_sidecar(&capture))
        .transpose()?;
    if schist_gallery::variants::original(path).is_some() && !schist_gallery::variants::active(path)
    {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
    }
    // The edit is the picture the gallery shows, so a recipe applies on
    // top of it; the original stands in when there is none.
    let sidecar =
        backing_psd(path).ok_or_else(|| anyhow::anyhow!("{}", t("library.ops.no_file_name")))?;
    let source = if sidecar.exists() {
        sidecar.clone()
    } else {
        path.to_path_buf()
    };
    let mut doc = super::decode_file(codecs, &source)?;
    for op in recipe.transforms() {
        super::image_ops::transform_document(&mut doc, op);
    }
    if let Some(id) = recipe.upscale {
        let (w, h) = (doc.width * 2, doc.height * 2);
        match schist_tools_transform::plan_neural(&doc, w, h, id) {
            schist_tools_transform::Plan::NoModel => {
                anyhow::bail!(
                    "{}",
                    tf!(
                        "library.batch.model_would_not_load",
                        name = schist_tools_transform::Resample::Neural(id).display_name()
                    )
                )
            }
            schist_tools_transform::Plan::Classical => {
                schist_tools_transform::resize_image(&mut doc, w, h, schist_core::Filter::Bicubic)
            }
            schist_tools_transform::Plan::Neural(plan) => {
                let up = plan.run();
                schist_tools_transform::apply_upscaled(&mut doc, up);
            }
        }
    }
    for params in &recipe.adjustments {
        let kind = params.kind();
        let mut layer = schist_core::Layer::new_raster(kind.display_name());
        layer.kind = schist_core::LayerKind::Adjustment(schist_core::AdjustmentData {
            kind,
            raw: Vec::new(),
            params_json: serde_json::to_string(params).ok(),
        });
        doc.push_layer(layer);
    }
    let stem = schist_gallery::variants::export_stem(path);
    match sink {
        BatchSink::Edit => {
            let psd = codecs
                .iter()
                .find(|c| c.can_export() && c.extensions().contains(&"psd"))
                .ok_or_else(|| anyhow::anyhow!("{}", t("library.batch.no_psd_writer")))?;
            if let Some(name) = path.file_name() {
                doc.title = name.to_string_lossy().into_owned();
            }
            let bytes = psd.export(&doc)?;
            keep_sidecar_version(&sidecar)?;
            if let Some(dir) = sidecar.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // A sibling temp file and a rename, so an interrupted run
            // cannot leave a truncated edit behind.
            let tmp = sidecar.with_extension("schist-tmp");
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &sidecar)?;
            Ok(sidecar)
        }
        BatchSink::Copies {
            dir,
            codec,
            options,
        } => {
            let img = flatten(&doc)?;
            let (bytes, _, _) = flat_export(img, codec, options, 1.0)?;
            let ext = codec.extensions().first().copied().unwrap_or("png");
            let out = match dir {
                Some(dir) => unclaimed(dir, &stem, ext),
                None => {
                    let capture = schist_gallery::variants::capture(path);
                    let beside = capture.parent().unwrap_or(Path::new("."));
                    unclaimed(beside, &format!("{stem}-edit"), ext)
                }
            };
            std::fs::write(&out, bytes)?;
            Ok(out)
        }
    }
}

/// Show a photo in the platform's file manager.
pub(super) fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(target_os = "windows")]
    let spawned = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let spawned = std::process::Command::new("xdg-open")
        .arg(path.parent().unwrap_or(path))
        .spawn();
    if let Err(err) = spawned {
        log::warn!("could not open the file manager: {err}");
    }
}

fn relocated_original(path: &Path, dest: &Path) -> Option<(PathBuf, PathBuf)> {
    let to = dest.join(path.file_name()?);
    (!path.exists() && to.exists()).then(|| (path.to_path_buf(), to))
}

/// Preflight every destination before moving anything. XMP and its previous
/// packets travel with the original. If a later move fails, roll back the
/// completed transfers, keeping the original at its old path until the end.
fn move_photo(path: &Path, dest: &Path) -> anyhow::Result<()> {
    if schist_gallery::variants::original(path).is_some() {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput).into());
    }
    let name = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("no file name"))?;
    let target = dest.join(name);
    let mut transfers: Vec<(PathBuf, PathBuf)> = Vec::new();
    let source_xmp = schist_gallery::xmp::lock_sidecar(path)?;
    let target_xmp = schist_gallery::xmp::lock_sidecar(&target)?;
    if source_xmp.path().try_exists()? {
        transfers.push((
            source_xmp.path().to_path_buf(),
            target_xmp.path().to_path_buf(),
        ));
    }
    let archive = path.parent().unwrap().join(".schist/metadata").join(name);
    if archive.try_exists()? {
        for item in std::fs::read_dir(archive)? {
            let item = item?;
            anyhow::ensure!(
                item.file_type()?.is_file(),
                "unexpected metadata archive entry"
            );
            transfers.push((
                item.path(),
                dest.join(".schist/metadata")
                    .join(name)
                    .join(item.file_name()),
            ));
        }
    }
    if let (Some(old_psd), Some(new_psd)) = (backing_psd(path), backing_psd(&target)) {
        if old_psd.try_exists()? {
            transfers.push((old_psd, new_psd.clone()));
        }
        for version in schist_gallery::versions::list(path)? {
            if matches!(
                version.kind,
                schist_gallery::versions::VersionKind::Saved { .. }
            ) {
                if let Some(name) = version.path.file_name() {
                    transfers.push((
                        version.path.clone(),
                        new_psd.parent().unwrap().join("versions").join(name),
                    ));
                }
            }
        }
    }
    if let Some(variants) = schist_gallery::variants::directory(path).filter(|p| p.exists()) {
        let target_variants = schist_gallery::variants::directory(&target).unwrap();
        for entry in std::fs::read_dir(&variants)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                transfers.push((entry.path(), target_variants.join(entry.file_name())));
            } else if entry.file_type()?.is_dir() && entry.file_name() == "versions" {
                for version in std::fs::read_dir(entry.path())? {
                    let version = version?;
                    anyhow::ensure!(version.file_type()?.is_file(), "{}", t("common.failed"));
                    transfers.push((
                        version.path(),
                        target_variants.join("versions").join(version.file_name()),
                    ));
                }
            } else {
                anyhow::bail!("{}", t("common.failed"));
            }
        }
    }
    transfers.push((path.to_path_buf(), target));
    for (from, to) in &transfers {
        anyhow::ensure!(!to.try_exists()?, "{} already exists", to.display());
        anyhow::ensure!(from.is_file(), "{} is not a file", from.display());
    }
    for (index, (from, to)) in transfers.iter().enumerate() {
        let result = (|| {
            std::fs::create_dir_all(to.parent().unwrap())?;
            move_file(from, to)
        })();
        if let Err(err) = result {
            for (old, new) in transfers[..index].iter().rev() {
                if let Err(rollback) = move_file(new, old) {
                    log::error!("move rollback failed for {}: {rollback:#}", old.display());
                }
            }
            return Err(err);
        }
    }
    Ok(())
}

/// Publish without replacement, including the race between preflight and
/// commit. A same-filesystem hard link avoids copying large originals; the
/// cross-filesystem fallback publishes a synced temporary file atomically.
fn move_file(from: &Path, to: &Path) -> anyhow::Result<()> {
    if to.try_exists()? {
        anyhow::bail!("{} already exists", to.display());
    }
    if std::fs::hard_link(from, to).is_ok() {
        std::fs::remove_file(from)?;
        return Ok(());
    }
    let parent = to
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no destination directory"))?;
    let mut source = std::fs::File::open(from)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut source, &mut temp)?;
    let metadata = source.metadata()?;
    temp.as_file().set_permissions(metadata.permissions())?;
    if let Ok(modified) = metadata.modified() {
        temp.as_file()
            .set_times(std::fs::FileTimes::new().set_modified(modified))?;
    }
    temp.as_file().sync_all()?;
    temp.persist_noclobber(to)?;
    std::fs::remove_file(from)?;
    Ok(())
}

/// Formats that already threw pixels away. An archive keeps a photo in
/// one of these rather than turning it into a bigger PNG of exactly
/// the same (already lossy) picture; anything else becomes a PNG.
const LOSSY_EXTS: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "heic", "heif", "avif", "webp"];

/// The formats we can *write* back out of that list. An edited HEIC
/// has to land as a PNG: nothing here encodes HEIC.
const LOSSY_WRITABLE: &[&str] = &["jpg", "jpeg", "jpe", "jfif"];

/// A camera raw: the opposite case from lossy. The capture is worth
/// more than any rendering of it and nothing here writes one, so an
/// unedited raw is archived as it is, and only an edit becomes a PNG.
fn is_raw(ext: &str) -> bool {
    use schist_plugin_api::CodecPlugin as _;
    schist_codecs_common::RawCodec.extensions().contains(&ext)
}

/// How a photo goes into an archive: which file it comes from, whether
/// those bytes can go in untouched, and the extension the entry ends
/// up with.
#[derive(Debug, PartialEq)]
struct ZipPlan {
    source: PathBuf,
    verbatim: bool,
    ext: String,
}

/// Work out that plan. An edited photo contributes its edit — the
/// point of the archive is the picture you see in the gallery — and
/// the entry keeps a lossy photo's own format (re-encoded from the
/// edit when there is one, byte-for-byte when there is not), an
/// unedited raw goes in untouched, and everything else becomes a PNG.
fn zip_plan(path: &Path) -> ZipPlan {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let lossy = LOSSY_EXTS.contains(&ext.as_str());
    match backing_psd(path).filter(|psd| psd.exists()) {
        // Edited: the sidecar is the picture. Keep a lossy photo's
        // format when we have an encoder for it, PNG otherwise.
        Some(edit) => {
            let keep = lossy && LOSSY_WRITABLE.contains(&ext.as_str());
            ZipPlan {
                source: edit,
                verbatim: false,
                ext: if keep { ext } else { "png".into() },
            }
        }
        // Unedited: a lossy photo (or a PNG, or a raw) is already
        // exactly what the archive wants, so its bytes go in as they
        // are — re-encoding a JPEG would only lose a second generation,
        // a raw developed to PNG would lose the raw, and an OpenEXR as
        // an 8-bit PNG would lose everything above white.
        None if lossy
            || ext == "png"
            || ext == "exr"
            || is_raw(&ext)
            || schist_gallery::is_video(path) =>
        {
            ZipPlan {
                source: path.to_path_buf(),
                verbatim: true,
                ext,
            }
        }
        None => ZipPlan {
            source: path.to_path_buf(),
            verbatim: false,
            ext: "png".into(),
        },
    }
}

/// The name and bytes a photo contributes to an archive. Blocking:
/// this decodes and re-encodes whole images.
fn zip_entry(
    codecs: &[Arc<dyn schist_plugin_api::CodecPlugin>],
    path: &Path,
) -> anyhow::Result<(String, Vec<u8>)> {
    let plan = zip_plan(path);
    let stem = schist_gallery::variants::export_stem(path);
    // Named for the photo, never for its sidecar: "holiday.jpg", not
    // "holiday.jpg.psd".
    let name = format!("{stem}.{}", plan.ext);
    if plan.verbatim {
        return Ok((name, std::fs::read(&plan.source)?));
    }
    let doc = super::decode_file(codecs, &plan.source)?;
    let rect = doc.canvas_rect();
    let (w, h) = (rect.width() as u32, rect.height() as u32);
    let rgba = schist_compositor::composite_region_rgba8(&doc, rect);
    let mut out = std::io::Cursor::new(Vec::new());
    if LOSSY_WRITABLE.contains(&plan.ext.as_str()) {
        // JPEG has no alpha: lay the picture on white, as every
        // "export as JPEG" does.
        let mut rgb = Vec::with_capacity((w * h) as usize * 3);
        for px in rgba.as_chunks::<4>().0 {
            let a = px[3] as u32;
            for c in &px[..3] {
                rgb.push(((*c as u32 * a + 255 * (255 - a)) / 255) as u8);
            }
        }
        let img: image::RgbImage = image::ImageBuffer::from_raw(w, h, rgb)
            .ok_or_else(|| anyhow::anyhow!("composited buffer had the wrong size"))?;
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, ZIP_JPEG_QUALITY)
            .encode_image(&img)?;
    } else {
        let img: image::RgbaImage = image::ImageBuffer::from_raw(w, h, rgba)
            .ok_or_else(|| anyhow::anyhow!("composited buffer had the wrong size"))?;
        img.write_to(&mut out, image::ImageFormat::Png)?;
    }
    Ok((name, out.into_inner()))
}

/// What an edit re-encoded back to JPEG is saved at: high enough that
/// the second generation is not what anyone notices.
const ZIP_JPEG_QUALITY: u8 = 92;

/// A ZIP written as its entries arrive, each deflated — and stored
/// instead when deflate would not have made it smaller, which is what
/// an already-compressed JPEG or PNG usually comes to. The container
/// is a hundred honest lines by hand; the compression is flate2's.
/// Streaming rather than buffering because a whole gallery's worth of
/// rendered images does not fit in memory.
/// ZIP compression methods.
const ZIP_METHOD_STORE: u16 = 0;
const ZIP_METHOD_DEFLATE: u16 = 8;

/// Raw deflate, as ZIP wants it (no zlib framing), at flate2's default
/// level: a PNG's own filters have done the hard part already, and a
/// slower level buys a few percent on the metadata-heavy cases only.
fn deflate(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    // Writing into a Vec cannot fail; the unwrap_or keeps the type
    // honest about it rather than the caller.
    encoder.write_all(bytes).ok();
    encoder.finish().unwrap_or_default()
}

pub(super) struct ZipWriter {
    file: std::io::BufWriter<std::fs::File>,
    /// Where the archive is being built, and where it lands on
    /// `finish` — a half-written ZIP never takes the real name.
    tmp: PathBuf,
    out: PathBuf,
    offset: u32,
    central: Vec<u8>,
    entries: u16,
    used: std::collections::HashSet<String>,
}

impl ZipWriter {
    pub(super) fn create(out: &Path) -> anyhow::Result<ZipWriter> {
        let tmp = out.with_extension("schist-tmp");
        Ok(ZipWriter {
            file: std::io::BufWriter::new(std::fs::File::create(&tmp)?),
            tmp,
            out: out.to_path_buf(),
            offset: 0,
            central: Vec::new(),
            entries: 0,
            used: std::collections::HashSet::new(),
        })
    }

    pub(super) fn add(&mut self, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
        use std::io::Write as _;
        if bytes.len() as u64 > u32::MAX as u64 {
            anyhow::bail!("{}", t("library.zip.too_large"));
        }
        // Two folders can hold the same file name; a ZIP cannot.
        let mut name = name.to_string();
        while !self.used.insert(name.clone()) {
            name = format!("{}-{name}", self.entries);
        }
        let crc = crc32fast::hash(bytes);
        let offset = self.offset;
        // Deflate, then keep whichever is smaller: a photo that is
        // already compressed does not get bigger for having been tried.
        let deflated = deflate(bytes);
        let (method, payload): (u16, &[u8]) = if deflated.len() < bytes.len() {
            (ZIP_METHOD_DEFLATE, &deflated)
        } else {
            (ZIP_METHOD_STORE, bytes)
        };
        let header = |v: &mut Vec<u8>, central_dir: bool| {
            if central_dir {
                v.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
                v.extend_from_slice(&20u16.to_le_bytes()); // made by
            } else {
                v.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            }
            v.extend_from_slice(&20u16.to_le_bytes()); // version needed
            v.extend_from_slice(&0u16.to_le_bytes()); // flags
            v.extend_from_slice(&method.to_le_bytes());
            v.extend_from_slice(&0u32.to_le_bytes()); // dos time/date
            v.extend_from_slice(&crc.to_le_bytes()); // of the uncompressed bytes
            v.extend_from_slice(&(payload.len() as u32).to_le_bytes()); // compressed
            v.extend_from_slice(&(bytes.len() as u32).to_le_bytes()); // uncompressed
            v.extend_from_slice(&(name.len() as u16).to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes()); // extra len
            if central_dir {
                v.extend_from_slice(&0u16.to_le_bytes()); // comment
                v.extend_from_slice(&0u16.to_le_bytes()); // disk
                v.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
                v.extend_from_slice(&0u32.to_le_bytes()); // external attrs
                v.extend_from_slice(&offset.to_le_bytes());
            }
            v.extend_from_slice(name.as_bytes());
        };
        let mut local = Vec::with_capacity(30 + name.len());
        header(&mut local, false);
        self.file.write_all(&local)?;
        self.file.write_all(payload)?;
        header(&mut self.central, true);
        self.offset += (local.len() + payload.len()) as u32;
        self.entries += 1;
        Ok(())
    }

    pub(super) fn finish(mut self) -> anyhow::Result<()> {
        use std::io::Write as _;
        if self.entries == 0 {
            let _ = std::fs::remove_file(&self.tmp);
            anyhow::bail!("{}", t("library.zip.nothing_readable"));
        }
        let central_offset = self.offset;
        let central_len = self.central.len() as u32;
        self.file.write_all(&self.central)?;
        // End of central directory.
        let mut eocd = Vec::with_capacity(22);
        eocd.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes()); // this disk
        eocd.extend_from_slice(&0u16.to_le_bytes()); // central dir disk
        eocd.extend_from_slice(&self.entries.to_le_bytes());
        eocd.extend_from_slice(&self.entries.to_le_bytes());
        eocd.extend_from_slice(&central_len.to_le_bytes());
        eocd.extend_from_slice(&central_offset.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes()); // comment
        self.file.write_all(&eocd)?;
        self.file.into_inner()?.sync_all()?;
        std::fs::rename(&self.tmp, &self.out)?;
        Ok(())
    }
}

/// Prevent an export from replacing the shared capture or any sibling edit/history.
fn protected_gallery_output(source: &Path, out: &Path) -> bool {
    let capture = schist_gallery::capture_original(source);
    let absolute = |path: &Path| {
        path.canonicalize().unwrap_or_else(|_| {
            let parent = path.parent().unwrap_or(Path::new("."));
            parent
                .canonicalize()
                .unwrap_or_else(|_| parent.to_owned())
                .join(path.file_name().unwrap_or_default())
        })
    };
    let capture_path = absolute(&capture);
    let output = absolute(out);
    let hidden = absolute(&capture.parent().unwrap_or(Path::new(".")).join(".schist"));
    let protected = output == capture_path || output.starts_with(hidden);
    #[cfg(unix)]
    let protected = protected || {
        use std::os::unix::fs::MetadataExt;
        matches!(
            (std::fs::metadata(&capture), std::fs::metadata(out)),
            (Ok(original), Ok(destination))
                if original.dev() == destination.dev() && original.ino() == destination.ino()
        )
    };
    protected
}

/// Decode a photo (its edit when it has one), flatten it, shrink it by
/// `scale`, and write it through `codec`. Returns the written size.
fn render_photo_as(
    codecs: &[Arc<dyn schist_plugin_api::CodecPlugin>],
    codec: &Arc<dyn schist_plugin_api::CodecPlugin>,
    path: &Path,
    options: &schist_plugin_api::ExportOptions,
    scale: f32,
    out: &Path,
) -> anyhow::Result<(u32, u32)> {
    anyhow::ensure!(
        !protected_gallery_output(path, out),
        "{}",
        t("variants.protected_export")
    );
    let source = zip_plan(path).source;
    let doc = super::decode_file(codecs, &source)?;
    let img = flatten(&doc)?;
    let (bytes, w, h) = flat_export(img, codec, options, scale)?;
    std::fs::write(out, bytes)?;
    Ok((w, h))
}

/// Flatten a document to 8-bit RGBA.
fn flatten(doc: &schist_core::Document) -> anyhow::Result<image::RgbaImage> {
    let rect = doc.canvas_rect();
    let (w, h) = (rect.width() as u32, rect.height() as u32);
    let rgba = schist_compositor::composite_region_rgba8(doc, rect);
    image::ImageBuffer::from_raw(w, h, rgba)
        .ok_or_else(|| anyhow::anyhow!("composited buffer had the wrong size"))
}

/// Shrink a flat picture by `scale` and encode it through `codec`.
/// Returns the bytes and the size they hold.
fn flat_export(
    img: image::RgbaImage,
    codec: &Arc<dyn schist_plugin_api::CodecPlugin>,
    options: &schist_plugin_api::ExportOptions,
    scale: f32,
) -> anyhow::Result<(Vec<u8>, u32, u32)> {
    let (w, h) = img.dimensions();
    let (img, w, h) = if scale < 0.999 {
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        (
            image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Lanczos3),
            nw,
            nh,
        )
    } else {
        (img, w, h)
    };
    // Codecs write documents, so the flat picture becomes a one-layer
    // one — the same road the clipboard takes out of the app.
    let mut flat = schist_core::Document::new("save", w, h, schist_color::Depth::Eight);
    let mut layer = schist_core::Layer::new_raster("photo");
    schist_core::blit_rgba8(
        &mut layer.as_raster_mut().unwrap().tiles,
        schist_color::Depth::Eight,
        schist_core::IntRect::from_size(w, h),
        &img.into_raw(),
    );
    flat.push_layer(layer);
    let bytes = codec.export_with(&flat, options)?;
    Ok((bytes, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The archive our writer emits, read back with a bare parser: the
    /// signatures, counts and stored bytes all land where the spec puts
    /// them, which is what any unzip checks first.
    #[test]
    fn virtual_copy_exports_cannot_replace_capture_or_edit_storage() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("capture.jpg");
        std::fs::write(&original, b"capture").unwrap();
        let variant = schist_gallery::variants::create(&original, "Warm", b"layers").unwrap();
        assert!(protected_gallery_output(&variant, &original));
        assert!(protected_gallery_output(&variant, &variant));
        assert!(protected_gallery_output(
            &variant,
            &backing_psd(&original).unwrap()
        ));
        assert!(!protected_gallery_output(
            &variant,
            &dir.path().join("export.png")
        ));
        #[cfg(unix)]
        {
            let alias = dir.path().join("alias.jpg");
            std::os::unix::fs::symlink(&original, &alias).unwrap();
            assert!(protected_gallery_output(&variant, &alias));
            let link = dir.path().join("hardlink.jpg");
            std::fs::hard_link(&original, &link).unwrap();
            assert!(protected_gallery_output(&variant, &link));
        }
    }

    #[test]
    fn virtual_copy_processing_export_and_original_safety() {
        let dir = tempfile::tempdir().unwrap();
        let photo = half_magenta(dir.path(), "capture.psd");
        let original_bytes = std::fs::read(&photo).unwrap();
        let variant = schist_gallery::variants::create(&photo, "Square", &original_bytes).unwrap();
        let sibling = schist_gallery::variants::create(&photo, "Warm", &original_bytes).unwrap();
        let codecs: Vec<Arc<dyn schist_plugin_api::CodecPlugin>> =
            vec![Arc::new(schist_codecs_common::PsdCodec)];
        let recipe = BatchRecipe {
            rotate: Some(CanvasTransform::Cw90),
            ..Default::default()
        };
        assert_eq!(
            process_photo(&codecs, &variant, &recipe, &BatchSink::Edit).unwrap(),
            variant
        );
        assert_ne!(std::fs::read(&variant).unwrap(), original_bytes);
        assert_eq!(std::fs::read(&photo).unwrap(), original_bytes);
        assert_eq!(std::fs::read(&sibling).unwrap(), original_bytes);
        assert!(!backing_psd(&photo).unwrap().exists());
        let versions = schist_gallery::versions::list(&variant).unwrap();
        assert_eq!(versions.len(), 3);
        assert_eq!(std::fs::read(&versions[1].path).unwrap(), original_bytes);
        let (name, png) = zip_entry(&codecs, &variant).unwrap();
        assert_eq!(name, "capture-Square.png");
        let exported = image::load_from_memory(&png).unwrap();
        let original = schist_codec_psd::read_psd(&original_bytes).unwrap();
        assert_eq!(
            (exported.width(), exported.height()),
            (original.height, original.width)
        );
        schist_gallery::variants::delete(&variant).unwrap();
        assert!(process_photo(&codecs, &variant, &recipe, &BatchSink::Edit).is_err());
    }

    #[test]
    fn virtual_copy_move_carries_names_history_and_deleted_copies_without_clobbering() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("from");
        let to = root.path().join("to");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let original = from.join("a.jpg");
        std::fs::write(&original, b"capture").unwrap();
        let variant = schist_gallery::variants::create(&original, "Warm", b"layers").unwrap();
        let deleted = schist_gallery::variants::create(&original, "Old", b"old layers").unwrap();
        schist_gallery::variants::delete(&deleted).unwrap();
        let history = schist_gallery::versions::keep(&variant).unwrap().unwrap();
        assert!(move_photo(&variant, &to).is_err());
        let target = to.join("a.jpg");
        let target_dir = schist_gallery::variants::directory(&target).unwrap();
        std::fs::create_dir_all(&target_dir).unwrap();
        let conflicting = target_dir.join(variant.file_name().unwrap());
        std::fs::write(&conflicting, b"existing").unwrap();
        assert!(move_photo(&original, &to).is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"capture");
        assert_eq!(std::fs::read(&variant).unwrap(), b"layers");
        std::fs::remove_file(&conflicting).unwrap();
        move_photo(&original, &to).unwrap();
        assert!(!original.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"capture");
        let moved = target_dir.join(variant.file_name().unwrap());
        assert_eq!(
            schist_gallery::variants::name(&moved).as_deref(),
            Some("Warm")
        );
        assert_eq!(schist_gallery::variants::list(&target), vec![moved.clone()]);
        assert_eq!(
            std::fs::read(
                target_dir
                    .join("versions")
                    .join(history.file_name().unwrap())
            )
            .unwrap(),
            b"layers"
        );
        assert_eq!(
            std::fs::read(target_dir.join(deleted.file_name().unwrap())).unwrap(),
            b"old layers"
        );
    }

    #[test]
    fn video_archives_preserve_original_bytes_and_ignore_image_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("holiday.MOV");
        let bytes = b"original video bytes";
        std::fs::write(&movie, bytes).unwrap();
        std::fs::create_dir(dir.path().join(".schist")).unwrap();
        std::fs::write(
            dir.path().join(".schist/holiday.MOV.psd"),
            b"not a video edit",
        )
        .unwrap();
        let (name, archived) = zip_entry(&[], &movie).unwrap();
        assert_eq!(name, "holiday.mov");
        assert_eq!(archived, bytes);
        assert_eq!(std::fs::read(movie).unwrap(), bytes);
    }

    #[test]
    fn the_zip_writer_round_trips() {
        let dir = std::env::temp_dir().join(format!("schist-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out.zip");
        let mut zip = ZipWriter::create(&out).unwrap();
        zip.add("a.png", b"first").unwrap();
        zip.add("b.png", b"second!").unwrap();
        // The same name twice must not collide.
        zip.add("a.png", b"third").unwrap();
        zip.finish().unwrap();
        let zip = std::fs::read(&out).unwrap();
        // Local header, then the stored bytes right after the name.
        assert_eq!(&zip[0..4], &0x0403_4b50u32.to_le_bytes());
        let name_len = u16::from_le_bytes([zip[26], zip[27]]) as usize;
        assert_eq!(&zip[30..30 + name_len], b"a.png");
        assert_eq!(&zip[30 + name_len..30 + name_len + 5], b"first");
        // End-of-central-directory says three entries.
        let eocd = zip.len() - 22;
        assert_eq!(&zip[eocd..eocd + 4], &0x0605_4b50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([zip[eocd + 10], zip[eocd + 11]]), 3);
        // CRC of "first" as any table has it.
        assert_eq!(
            u32::from_le_bytes([zip[14], zip[15], zip[16], zip[17]]),
            crc32fast::hash(b"first")
        );
        // The central directory starts where the header says, and its
        // first entry points back at offset zero.
        let central_offset =
            u32::from_le_bytes(zip[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
        assert_eq!(
            &zip[central_offset..central_offset + 4],
            &0x0201_4b50u32.to_le_bytes()
        );
        assert_eq!(
            u32::from_le_bytes(
                zip[central_offset + 42..central_offset + 46]
                    .try_into()
                    .unwrap()
            ),
            0
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Compressible bytes come out deflated — smaller, method 8, and
    /// inflating back to the original — while bytes deflate cannot
    /// shrink are stored as they are.
    #[test]
    fn the_zip_writer_deflates_what_it_can_and_stores_the_rest() {
        use std::io::Read as _;
        let dir = std::env::temp_dir().join(format!("schist-zipdef-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out.zip");
        let text: Vec<u8> = b"the same line over and over\n".repeat(200);
        let mut zip = ZipWriter::create(&out).unwrap();
        zip.add("text.txt", &text).unwrap();
        // Five bytes: deflate can only make them longer.
        zip.add("tiny.bin", b"first").unwrap();
        zip.finish().unwrap();
        let zip = std::fs::read(&out).unwrap();

        // First local header: method 8, compressed well under the
        // original, CRC of the *uncompressed* bytes.
        assert_eq!(u16::from_le_bytes([zip[8], zip[9]]), ZIP_METHOD_DEFLATE);
        let compressed = u32::from_le_bytes(zip[18..22].try_into().unwrap()) as usize;
        let uncompressed = u32::from_le_bytes(zip[22..26].try_into().unwrap()) as usize;
        assert_eq!(uncompressed, text.len());
        assert!(
            compressed < text.len() / 10,
            "{compressed} vs {}",
            text.len()
        );
        assert_eq!(
            u32::from_le_bytes(zip[14..18].try_into().unwrap()),
            crc32fast::hash(&text)
        );
        let name_len = u16::from_le_bytes([zip[26], zip[27]]) as usize;
        let data = &zip[30 + name_len..30 + name_len + compressed];
        let mut back = Vec::new();
        flate2::read::DeflateDecoder::new(data)
            .read_to_end(&mut back)
            .unwrap();
        assert_eq!(back, text);

        // Second local header: stored, five bytes both ways.
        let second = 30 + name_len + compressed;
        assert_eq!(&zip[second..second + 4], &0x0403_4b50u32.to_le_bytes());
        assert_eq!(
            u16::from_le_bytes([zip[second + 8], zip[second + 9]]),
            ZIP_METHOD_STORE
        );
        assert_eq!(
            u32::from_le_bytes(zip[second + 18..second + 22].try_into().unwrap()),
            5
        );
        // For checking the archive with a real unzip by hand:
        // SCHIST_KEEP_ZIP=/some/path.zip cargo test ...
        if let Ok(keep) = std::env::var("SCHIST_KEEP_ZIP") {
            std::fs::copy(&out, keep).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The archive's format rule: a lossy photo stays in its own
    /// format, everything else becomes a PNG, and an edited photo
    /// contributes its edit rather than the untouched original.
    #[test]
    fn archives_keep_lossy_photos_lossy_and_make_everything_else_png() {
        let dir = std::env::temp_dir().join(format!("schist-zipsrc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".schist")).unwrap();
        for name in [
            "plain.jpg",
            "plain.png",
            "plain.tif",
            "shot.HEIC",
            "edited.jpg",
            "capture.NEF",
            "developed.nef",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join(".schist/edited.jpg.psd"), b"edit").unwrap();
        std::fs::write(dir.join(".schist/developed.nef.psd"), b"edit").unwrap();
        let plan = |name: &str| zip_plan(&dir.join(name));

        // Unedited and lossy: its own bytes, its own format. Nothing is
        // gained by re-encoding a JPEG, and a generation is lost.
        assert_eq!(
            plan("plain.jpg"),
            ZipPlan {
                source: dir.join("plain.jpg"),
                verbatim: true,
                ext: "jpg".into()
            }
        );
        // Extensions are matched however they are spelled.
        assert_eq!(
            plan("shot.HEIC"),
            ZipPlan {
                source: dir.join("shot.HEIC"),
                verbatim: true,
                ext: "heic".into()
            }
        );
        // A PNG is already what the archive wants.
        assert_eq!(plan("plain.png").ext, "png");
        assert!(plan("plain.png").verbatim);
        // Lossless but not a PNG: re-encoded as one.
        assert_eq!(
            plan("plain.tif"),
            ZipPlan {
                source: dir.join("plain.tif"),
                verbatim: false,
                ext: "png".into()
            }
        );
        // Edited: the sidecar's pixels, back in the photo's own lossy
        // format — never the sidecar verbatim.
        assert_eq!(
            plan("edited.jpg"),
            ZipPlan {
                source: dir.join(".schist/edited.jpg.psd"),
                verbatim: false,
                ext: "jpg".into()
            }
        );
        // A raw is the capture: untouched, it goes in as it is rather
        // than as a development of itself; edited, the edit is a PNG,
        // since nothing writes a raw.
        assert_eq!(
            plan("capture.NEF"),
            ZipPlan {
                source: dir.join("capture.NEF"),
                verbatim: true,
                ext: "nef".into()
            }
        );
        assert_eq!(
            plan("developed.nef"),
            ZipPlan {
                source: dir.join(".schist/developed.nef.psd"),
                verbatim: false,
                ext: "png".into()
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// End to end on real bytes: an edited photo contributes its
    /// edit's pixels under the photo's own name — as a JPEG when the
    /// photo was one, as a PNG when its format cannot be written.
    #[test]
    fn an_edited_photo_zips_as_its_edit() {
        use schist_color::Depth;
        use schist_core::{Document, IntRect, Layer};
        let dir = std::env::temp_dir().join(format!("schist-zippng-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".schist")).unwrap();
        // The "originals" are never read here, and are not even
        // decodable — proof that the edit is what got picked up.
        std::fs::write(dir.join("photo.jpg"), b"not a jpeg at all").unwrap();
        std::fs::write(dir.join("photo.heic"), b"not a heic at all").unwrap();
        // The edit: 8x4 of solid magenta.
        let (w, h) = (8u32, 4u32);
        let mut doc = Document::new("edit", w, h, Depth::Eight);
        let mut layer = Layer::new_raster("edit");
        let rgba: Vec<u8> = (0..w * h).flat_map(|_| [255u8, 0, 255, 255]).collect();
        schist_core::blit_rgba8(
            &mut layer.as_raster_mut().unwrap().tiles,
            Depth::Eight,
            IntRect::from_size(w, h),
            &rgba,
        );
        doc.push_layer(layer);
        let psd = schist_codec_psd::write_psd(&doc).unwrap();
        std::fs::write(dir.join(".schist/photo.jpg.psd"), &psd).unwrap();
        std::fs::write(dir.join(".schist/photo.heic.psd"), &psd).unwrap();

        let codecs: Vec<Arc<dyn schist_plugin_api::CodecPlugin>> =
            vec![Arc::new(schist_codecs_common::PsdCodec)];

        // The JPEG keeps its extension, and decodes to the edit.
        let (name, bytes) = zip_entry(&codecs, &dir.join("photo.jpg")).unwrap();
        assert_eq!(name, "photo.jpg");
        assert_eq!(&bytes[..3], b"\xff\xd8\xff");
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (w, h));
        // JPEG is lossy, so magenta comes back as nearly magenta.
        assert!(decoded
            .pixels()
            .all(|p| { p.0[0] > 200 && p.0[1] < 60 && p.0[2] > 200 }));

        // The HEIC has no encoder here, so it lands as a PNG — exactly.
        let (name, bytes) = zip_entry(&codecs, &dir.join("photo.heic")).unwrap();
        assert_eq!(name, "photo.png");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (w, h));
        assert!(decoded.pixels().all(|p| p.0 == [255, 0, 255, 255]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A 6x2 document, magenta on the left half and black on the right,
    /// as a PSD: the batch test's "photo" and, once written, its edit.
    fn half_magenta(dir: &std::path::Path, name: &str) -> PathBuf {
        use schist_color::Depth;
        use schist_core::{Document, IntRect, Layer};
        let (w, h) = (6u32, 2u32);
        let mut doc = Document::new("photo", w, h, Depth::Eight);
        let mut layer = Layer::new_raster("photo");
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if i % w < 3 {
                    [255u8, 0, 255, 255]
                } else {
                    [0, 0, 0, 255]
                }
            })
            .collect();
        schist_core::blit_rgba8(
            &mut layer.as_raster_mut().unwrap().tiles,
            Depth::Eight,
            IntRect::from_size(w, h),
            &rgba,
        );
        doc.push_layer(layer);
        let path = dir.join(name);
        std::fs::write(&path, schist_codec_psd::write_psd(&doc).unwrap()).unwrap();
        path
    }

    /// The batch run, end to end: a turn and an adjustment land in the
    /// sidecar as a rotated canvas plus a live adjustment layer, the
    /// original is untouched, a second run versions the first edit, and
    /// the copies target writes a flat file beside the photo without
    /// overwriting anything.
    #[test]
    fn batch_process_writes_versioned_edits_and_flat_copies() {
        let dir = std::env::temp_dir().join(format!("schist-batch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let photo = half_magenta(&dir, "photo.psd");
        let original_bytes = std::fs::read(&photo).unwrap();
        let codecs: Vec<Arc<dyn schist_plugin_api::CodecPlugin>> =
            vec![Arc::new(schist_codecs_common::PsdCodec)];

        let recipe = BatchRecipe {
            rotate: Some(CanvasTransform::Cw90),
            adjustments: vec![schist_adjustments::Params::Invert],
            ..Default::default()
        };
        let out = process_photo(&codecs, &photo, &recipe, &BatchSink::Edit).unwrap();
        assert_eq!(out, dir.join(".schist/photo.psd.psd"));
        assert_eq!(std::fs::read(&photo).unwrap(), original_bytes);
        let edit = schist_codec_psd::read_psd(&std::fs::read(&out).unwrap()).unwrap();
        let rect = edit.canvas_rect();
        // Turned on its side, with the adjustment kept live on top.
        assert_eq!((rect.width(), rect.height()), (2, 6));
        assert!(edit.tree.iter().any(|l| matches!(
            &l.kind,
            schist_core::LayerKind::Adjustment(a) if a.kind == schist_core::AdjustmentKind::Invert
        )));
        // Clockwise, the magenta left half becomes the top half; inverted
        // it is green, and the black bottom half is white.
        let pixels = schist_compositor::composite_region_rgba8(&edit, rect);
        let px = pixels.as_chunks::<4>().0;
        assert!(px[..6].iter().all(|p| p[0] < 16 && p[1] > 240 && p[2] < 16));
        assert!(px[6..]
            .iter()
            .all(|p| p[0] > 240 && p[1] > 240 && p[2] > 240));

        // Running again works on the edit and keeps the first as a version.
        let again = BatchRecipe {
            flip_v: true,
            ..Default::default()
        };
        process_photo(&codecs, &photo, &again, &BatchSink::Edit).unwrap();
        let versions: Vec<_> = std::fs::read_dir(dir.join(".schist/versions"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(versions.len(), 1);
        assert!(versions[0].ends_with("-photo.psd.psd"));
        let edit = schist_codec_psd::read_psd(&std::fs::read(&out).unwrap()).unwrap();
        let rect = edit.canvas_rect();
        assert_eq!((rect.width(), rect.height()), (2, 6));
        let pixels = schist_compositor::composite_region_rgba8(&edit, rect);
        let px = pixels.as_chunks::<4>().0;
        // Flipped: white on top now, green below.
        assert!(px[..6]
            .iter()
            .all(|p| p[0] > 240 && p[1] > 240 && p[2] > 240));
        assert!(px[6..].iter().all(|p| p[0] < 16 && p[1] > 240 && p[2] < 16));

        // Copies go beside the photo, from the edit, and never overwrite.
        let sink = BatchSink::Copies {
            dir: None,
            codec: codecs[0].clone(),
            options: schist_plugin_api::ExportOptions::default(),
        };
        let first = process_photo(&codecs, &photo, &again, &sink).unwrap();
        assert_eq!(first, dir.join("photo-edit.psd"));
        let second = process_photo(&codecs, &photo, &again, &sink).unwrap();
        assert_eq!(second, dir.join("photo-edit-2.psd"));
        let flat = schist_codec_psd::read_psd(&std::fs::read(&first).unwrap()).unwrap();
        assert_eq!(flat.tree.layers.len(), 1);
        let rect = flat.canvas_rect();
        let pixels = schist_compositor::composite_region_rgba8(&flat, rect);
        let px = pixels.as_chunks::<4>().0;
        // The edit was white-over-green; flipped once more it is green
        // on top again.
        assert!(px[..6].iter().all(|p| p[0] < 16 && p[1] > 240 && p[2] < 16));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Save Image As, end to end on real bytes: the edit is what gets
    /// saved, scaled as asked, through whichever codec was chosen.
    #[test]
    fn save_image_as_renders_the_edit_at_the_asked_scale() {
        use schist_color::Depth;
        use schist_core::{Document, IntRect, Layer};
        let dir = std::env::temp_dir().join(format!("schist-saveas-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".schist")).unwrap();
        // An undecodable "original" with a real 8x4 magenta edit beside it.
        std::fs::write(dir.join("photo.jpg"), b"not a jpeg").unwrap();
        let (w, h) = (8u32, 4u32);
        let mut doc = Document::new("edit", w, h, Depth::Eight);
        let mut layer = Layer::new_raster("edit");
        let rgba: Vec<u8> = (0..w * h).flat_map(|_| [255u8, 0, 255, 255]).collect();
        schist_core::blit_rgba8(
            &mut layer.as_raster_mut().unwrap().tiles,
            Depth::Eight,
            IntRect::from_size(w, h),
            &rgba,
        );
        doc.push_layer(layer);
        std::fs::write(
            dir.join(".schist/photo.jpg.psd"),
            schist_codec_psd::write_psd(&doc).unwrap(),
        )
        .unwrap();

        let codecs: Vec<Arc<dyn schist_plugin_api::CodecPlugin>> =
            vec![Arc::new(schist_codecs_common::PsdCodec)];
        let out = dir.join("out.psd");
        let size = render_photo_as(
            &codecs,
            &codecs[0],
            &dir.join("photo.jpg"),
            &schist_plugin_api::ExportOptions::default(),
            0.5,
            &out,
        )
        .unwrap();
        assert_eq!(size, (4, 2));
        // Read it back through the codec: half the size, still magenta.
        let back = schist_codec_psd::read_psd(&std::fs::read(&out).unwrap()).unwrap();
        let rect = back.canvas_rect();
        assert_eq!((rect.width(), rect.height()), (4, 2));
        let pixels = schist_compositor::composite_region_rgba8(&back, rect);
        assert!(pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] > 240 && p[1] < 16 && p[2] > 240));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_process_keeps_current_edit_when_snapshot_storage_fails() {
        let dir = tempfile::tempdir().unwrap();
        let photo = half_magenta(dir.path(), "photo.psd");
        let sidecar = backing_psd(&photo).unwrap();
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::copy(&photo, &sidecar).unwrap();
        let bytes = std::fs::read(&sidecar).unwrap();
        // A file occupying the archive directory deterministically makes
        // snapshot creation fail, including under a privileged test user.
        std::fs::write(sidecar.parent().unwrap().join("versions"), b"blocked").unwrap();
        let codecs: Vec<Arc<dyn schist_plugin_api::CodecPlugin>> =
            vec![Arc::new(schist_codecs_common::PsdCodec)];
        let recipe = BatchRecipe {
            rotate: Some(CanvasTransform::Cw90),
            ..Default::default()
        };
        assert!(process_photo(&codecs, &photo, &recipe, &BatchSink::Edit).is_err());
        assert_eq!(std::fs::read(&sidecar).unwrap(), bytes);
        assert_eq!(std::fs::read(&photo).unwrap(), bytes);
    }

    #[test]
    fn culling_follows_a_successful_move_but_not_failed_transfers_or_collisions() {
        use schist_gallery::culling::{self, CullEdit};
        let temp = tempfile::tempdir().unwrap();
        let from = temp.path().join("from");
        let to = temp.path().join("to");
        std::fs::create_dir_all(from.join(".schist")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let original = from.join("photo.jpg");
        std::fs::write(&original, b"original").unwrap();
        std::fs::write(from.join(".schist/photo.jpg.psd"), b"edited").unwrap();
        std::fs::write(to.join(".schist"), b"blocked").unwrap();
        let mut records = std::collections::BTreeMap::new();
        culling::edit(
            &mut records,
            std::slice::from_ref(&original),
            CullEdit::Rating(4),
        );
        assert!(move_photo(&original, &to).is_err());
        assert!(relocated_original(&original, &to).is_none());
        assert_eq!(records[&original].rating, 4);
        assert_eq!(std::fs::read(&original).unwrap(), b"original");
        std::fs::remove_file(to.join(".schist")).unwrap();
        move_photo(&original, &to).unwrap();
        let (old, new) = relocated_original(&original, &to).unwrap();
        culling::moved(&mut records, &old, &new);
        assert_eq!(records[&new].rating, 4);
        assert!(!records.contains_key(&old));
        assert_eq!(std::fs::read(&new).unwrap(), b"original");
        std::fs::write(&original, b"another").unwrap();
        assert!(move_photo(&original, &to).is_err());
        assert!(relocated_original(&original, &to).is_none());
        assert_eq!(records[&new].rating, 4);
        assert_eq!(std::fs::read(&original).unwrap(), b"another");
    }

    #[test]
    fn moving_a_photo_brings_its_sidecar_and_versions() {
        let dir = std::env::temp_dir().join(format!("schist-move-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(from.join(".schist/versions")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("a.jpg"), b"photo").unwrap();
        std::fs::write(from.join("a.xmp"), b"metadata").unwrap();
        std::fs::create_dir_all(from.join(".schist/metadata/a.jpg")).unwrap();
        std::fs::write(from.join(".schist/metadata/a.jpg/old.xmp"), b"old metadata").unwrap();
        std::fs::write(from.join(".schist/a.jpg.psd"), b"edit").unwrap();
        std::fs::write(from.join(".schist/versions/123-a.jpg.psd"), b"v1").unwrap();
        // A neighbour's version must stay behind.
        std::fs::write(from.join(".schist/versions/123-b.jpg.psd"), b"other").unwrap();
        std::fs::write(
            from.join(".schist/versions/123-other-a.jpg.psd"),
            b"neighbour",
        )
        .unwrap();
        move_photo(&from.join("a.jpg"), &to).unwrap();
        assert!(to.join("a.jpg").exists());
        assert_eq!(std::fs::read(to.join("a.xmp")).unwrap(), b"metadata");
        assert!(to.join(".schist/metadata/a.jpg/old.xmp").exists());
        assert!(!from.join("a.xmp").exists());
        assert!(to.join(".schist/a.jpg.psd").exists());
        assert!(to.join(".schist/versions/123-a.jpg.psd").exists());
        assert!(!from.join("a.jpg").exists());
        assert!(!from.join(".schist/a.jpg.psd").exists());
        assert!(from.join(".schist/versions/123-b.jpg.psd").exists());
        assert!(from.join(".schist/versions/123-other-a.jpg.psd").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn moving_a_photo_rejects_metadata_collision_before_moving_original() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let to = dir.path().join("to");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("a.jpg"), b"original").unwrap();
        std::fs::write(from.join("a.xmp"), b"source metadata").unwrap();
        std::fs::write(to.join("a.xmp"), b"unrelated metadata").unwrap();
        assert!(move_photo(&from.join("a.jpg"), &to).is_err());
        assert_eq!(std::fs::read(from.join("a.jpg")).unwrap(), b"original");
        assert_eq!(
            std::fs::read(from.join("a.xmp")).unwrap(),
            b"source metadata"
        );
        assert_eq!(
            std::fs::read(to.join("a.xmp")).unwrap(),
            b"unrelated metadata"
        );
        assert!(!to.join("a.jpg").exists());
    }
}
