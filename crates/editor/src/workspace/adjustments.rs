//! Filter parameter dialogs and adjustment layers.

use super::*;
use schist_i18n::tf;

// Curves and Color Lookup have dedicated editors instead of sliders.
fn has_controls(params: &schist_adjustments::Params) -> bool {
    use schist_adjustments::Params;
    matches!(params, Params::Curves(_) | Params::ColorLookup(_)) || !params.param_specs().is_empty()
}

impl Workspace {
    /// Open a filter's parameter dialog, pre-filled with its defaults.
    pub fn open_filter_dialog(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.commit_recording_transform(cx);
        if id == "filter.lens_correction" {
            self.refresh_exif();
        }
        let Some(filter) = self.registry.filters().find(|f| f.id() == id) else {
            return;
        };
        let mut values = schist_plugin_api::FilterValues::defaults(&filter.params());
        self.seed_raw_filter_values(id, &mut values);
        if id == "filter.lens_correction" {
            self.seed_lens_profile(&mut values);
        }
        // Filters with no parameters just run.
        if values.0.is_empty() {
            self.apply_filter(id, &values, cx);
            return;
        }
        let raw = self.is_raw_redevelopment(id);
        let begun = if raw {
            self.begin_raw_filter_preview()
        } else {
            self.begin_filter_preview()
        };
        if !begun {
            cx.notify();
            return;
        }
        if raw {
            self.begin_raw_mask_editing();
        } else {
            self.end_raw_mask_editing();
        }
        self.preview_filter(id, Some(&values), cx);
        self.open_modal(
            Modal::Filter {
                id,
                values,
                preview: true,
                map: None,
            },
            cx,
        );
    }

    /// Insert an adjustment layer above the active layer.
    pub fn add_adjustment(&mut self, kind: schist_core::AdjustmentKind, cx: &mut Context<Self>) {
        self.commit_recording_transform(cx);
        let params = schist_adjustments::Params::default_for(kind);
        let Some(doc) = self.doc.as_mut() else { return };
        let mut layer = Layer::new_raster(crate::ui::adjustment_name(kind));
        layer.kind = schist_core::LayerKind::Adjustment(schist_core::AdjustmentData {
            kind,
            raw: Vec::new(),
            params_json: serde_json::to_string(&params).ok(),
        });
        let id = layer.id;
        let path = match doc.active_layer.and_then(|a| doc.tree.path_of(a)) {
            Some(mut p) => {
                *p.0.last_mut().unwrap() += 1;
                p
            }
            None => schist_core::LayerPath(vec![doc.tree.layers.len()]),
        };
        let mut edit = doc.begin_edit(tf!(
            "workspace.adjustment.new_layer",
            name = crate::ui::adjustment_name(kind)
        ));
        edit.insert_layer(path, layer);
        edit.commit();
        doc.active_layer = Some(id);
        self.record_added_adjustment(id, &params);
        self.status = tf!(
            "workspace.adjustment.added",
            name = crate::ui::adjustment_name(kind)
        )
        .into();
        self.after_change(cx);
        if has_controls(&params) {
            let original = (serde_json::to_string(&params).ok(), Vec::new());
            self.open_modal(
                Modal::Adjustment {
                    layer: id,
                    params,
                    original,
                },
                cx,
            );
        }
    }

    /// Write edited parameters back onto an adjustment layer (live, without
    /// a history entry per slider tick).
    pub fn preview_adjustment(
        &mut self,
        layer: schist_core::LayerId,
        params: &schist_adjustments::Params,
    ) {
        let Some(doc) = self.doc.as_mut() else { return };
        if let Some(schist_core::LayerKind::Adjustment(data)) =
            doc.tree.find_mut(layer).map(|l| &mut l.kind)
        {
            data.params_json = serde_json::to_string(params).ok();
        }
        doc.damage_all();
    }

    /// Commit edited adjustment parameters as one history entry.
    pub fn commit_adjustment(
        &mut self,
        layer: schist_core::LayerId,
        params: &schist_adjustments::Params,
        original: (Option<String>, Vec<u8>),
        cx: &mut Context<Self>,
    ) {
        let after = (serde_json::to_string(params).ok(), Vec::new());
        let mut changed = false;
        if let Some(doc) = self.doc.as_mut() {
            // Put the pre-dialog state back first so the recorded edit has
            // the right "before"; the live preview already moved the layer.
            if let Some(schist_core::LayerKind::Adjustment(data)) =
                doc.tree.find_mut(layer).map(|l| &mut l.kind)
            {
                data.params_json = original.0.clone();
                data.raw = original.1.clone();
            }
            let mut edit = doc.begin_edit(tf!(
                "workspace.adjustment.settings",
                name = crate::ui::adjustment_name(params.kind())
            ));
            // Editing parameters supersedes the preserved PSD payload, so
            // the writer emits our values rather than stale bytes.
            edit.record_adjustment_params(layer, original, after);
            changed = edit.commit();
        }
        self.status = tf!(
            "workspace.adjustment.updated",
            name = crate::ui::adjustment_name(params.kind())
        )
        .into();
        if changed {
            self.record_adjustment_settings(layer, params);
        }
        self.after_change(cx);
    }

    /// Discard a live adjustment preview (dialog cancelled).
    pub fn revert_adjustment(
        &mut self,
        layer: schist_core::LayerId,
        original: (Option<String>, Vec<u8>),
        cx: &mut Context<Self>,
    ) {
        if let Some(doc) = self.doc.as_mut() {
            if let Some(schist_core::LayerKind::Adjustment(data)) =
                doc.tree.find_mut(layer).map(|l| &mut l.kind)
            {
                data.params_json = original.0;
                data.raw = original.1;
            }
            doc.damage_all();
        }
        self.after_change(cx);
    }

    /// Open the parameter dialog for an existing adjustment layer.
    pub fn edit_adjustment(&mut self, layer: schist_core::LayerId, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_ref() else { return };
        let Some(schist_core::LayerKind::Adjustment(data)) = doc.tree.find(layer).map(|l| &l.kind)
        else {
            return;
        };
        let params = data
            .params_json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_else(|| schist_adjustments::parse_psd(data.kind, &data.raw));
        if !has_controls(&params) {
            self.status = tf!(
                "workspace.adjustment.no_settings",
                name = crate::ui::adjustment_name(params.kind())
            )
            .into();
            return;
        }
        let original = (data.params_json.clone(), data.raw.clone());
        self.open_modal(
            Modal::Adjustment {
                layer,
                params,
                original,
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn curves_open_their_editor_even_without_parameter_sliders() {
        use schist_adjustments::Params;
        use schist_core::AdjustmentKind;
        for kind in [
            AdjustmentKind::Curves,
            AdjustmentKind::ColorLookup,
            AdjustmentKind::Light,
        ] {
            assert!(super::has_controls(&Params::default_for(kind)));
        }
        assert!(!super::has_controls(&Params::Invert));
    }
}
