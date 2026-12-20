//! Non-destructive controls for the photo inspector.
//!
//! A drag is a paint-only preview. It neither dirties the document nor
//! changes what another client, an autosave or an export can see. On
//! release, use the same layer and parameter edits as the main editor.
use super::*;
use schist_adjustments::{ParamSpec, Params};
use schist_core::{
    AdjustmentData, AdjustmentKind, DocumentId, LayerId, LayerKind, LayerPath, RawBlock,
};
use schist_i18n::tf;

// Only kinds with a PSD encoder and decoder belong here. The preserved
// block lets a reopened sidecar recognise its own controls, regardless
// of layer names or language. Never overwrite an imported adjustment.
pub(crate) const GROUPS: [AdjustmentKind; 3] = [
    AdjustmentKind::Light,
    AdjustmentKind::HueSaturation,
    AdjustmentKind::Levels,
];
const MARKER: [u8; 4] = *b"ScPd";
const VERSION: &[u8] = b"Schist Photo Development 1";

pub(crate) fn group_id(kind: AdjustmentKind) -> &'static str {
    match kind {
        AdjustmentKind::Light => "develop-light",
        AdjustmentKind::HueSaturation => "develop-color",
        AdjustmentKind::Levels => "develop-levels",
        _ => unreachable!("inspector group"),
    }
}

pub(crate) fn value_text(spec: &ParamSpec) -> String {
    if spec.max - spec.min <= 10. {
        format!("{:.2}", spec.value)
    } else {
        format!("{:.0}", spec.value)
    }
}

pub(crate) fn field_id(key: &str) -> &'static str {
    match key {
        "exposure" => "photo-exposure",
        "contrast" => "photo-contrast",
        "highlights" => "photo-highlights",
        "shadows" => "photo-shadows",
        "whites" => "photo-whites",
        "blacks" => "photo-blacks",
        "hue" => "photo-hue",
        "saturation" => "photo-saturation",
        "lightness" => "photo-lightness",
        "in_black" => "photo-in_black",
        "gamma" => "photo-gamma",
        "in_white" => "photo-in_white",
        "out_black" => "photo-out_black",
        "out_white" => "photo-out_white",
        _ => unreachable!("inspector parameter"),
    }
}

fn target(doc: &Document, kind: AdjustmentKind) -> Option<(&Layer, &AdjustmentData)> {
    doc.tree.layers.iter().rev().find_map(|layer| {
        let LayerKind::Adjustment(data) = &layer.kind else {
            return None;
        };
        (data.kind == kind
            && layer.visible
            && !layer.locked
            && !layer.clipping
            && layer.mask.is_none()
            && layer
                .extras
                .iter()
                .any(|b| b.key == MARKER && b.data == VERSION))
        .then_some((layer, data))
    })
}

fn settings(doc: &Document, kind: AdjustmentKind) -> Params {
    target(doc, kind)
        .map(|(_, data)| schist_adjustments::resolve(data))
        .filter(|p| p.kind() == kind)
        .unwrap_or_else(|| Params::default_for(kind))
}

fn with_value(mut params: Params, spec: ParamSpec, value: f32) -> Params {
    if value.is_finite() {
        let precision = if spec.max - spec.min <= 10.0 {
            100.
        } else {
            1.
        };
        let value = (value.clamp(spec.min, spec.max) * precision).round() / precision;
        params.set_param(spec.key, value);
    }
    params
}

fn layer_data(params: &Params) -> AdjustmentData {
    AdjustmentData {
        kind: params.kind(),
        raw: Vec::new(),
        params_json: serde_json::to_string(params).ok(),
    }
}

fn adjustment(params: &Params) -> Layer {
    let mut layer = Layer::new_raster(crate::ui::adjustment_name(params.kind()));
    layer.kind = LayerKind::Adjustment(layer_data(params));
    layer.extras.push(RawBlock {
        key: MARKER,
        data: VERSION.to_vec(),
    });
    layer
}

#[derive(Debug, PartialEq)]
enum Change {
    Added(LayerId),
    Updated(LayerId),
}

fn apply(doc: &mut Document, params: &Params) -> Option<Change> {
    let kind = params.kind();
    if !GROUPS.contains(&kind) || &settings(doc, kind) == params {
        return None;
    }
    let name = crate::ui::adjustment_name(kind);
    if let Some((layer, data)) = target(doc, kind) {
        let id = layer.id;
        let before = (data.params_json.clone(), data.raw.clone());
        let after = layer_data(params);
        let mut edit = doc.begin_edit(tf!("workspace.adjustment.settings", name = name));
        edit.record_adjustment_params(id, before, (after.params_json, after.raw));
        edit.commit().then_some(Change::Updated(id))
    } else {
        let path = LayerPath(vec![doc.tree.layers.len()]);
        let mut edit = doc.begin_edit(tf!("workspace.adjustment.new_layer", name = name));
        let id = edit.insert_layer(path, adjustment(params));
        edit.commit().then_some(Change::Added(id))
    }
}

pub(super) struct Draft {
    doc: DocumentId,
    params: Params,
}

/// Temporarily replace just the adjustment's data. The rest of a layer
/// (profile, blend, effects, position) must preview exactly as it commits.
pub(super) enum Restore {
    Replace(usize, AdjustmentData),
    Pop,
}

impl Restore {
    pub(super) fn finish(self, doc: &mut Document) {
        match self {
            Self::Replace(index, data) => doc.tree.layers[index].kind = LayerKind::Adjustment(data),
            Self::Pop => {
                doc.tree.layers.pop();
            }
        }
    }
}

impl Draft {
    pub(super) fn install(&self, doc: &mut Document) -> Option<Restore> {
        if doc.id != self.doc {
            return None;
        }
        if let Some((layer, _)) = target(doc, self.params.kind()) {
            let index = doc.tree.layers.iter().position(|l| l.id == layer.id)?;
            let LayerKind::Adjustment(data) = &mut doc.tree.layers[index].kind else {
                return None;
            };
            Some(Restore::Replace(
                index,
                std::mem::replace(data, layer_data(&self.params)),
            ))
        } else {
            doc.tree.layers.push(adjustment(&self.params));
            Some(Restore::Pop)
        }
    }
}

impl Workspace {
    pub(crate) fn photo_params(&self, kind: AdjustmentKind) -> Params {
        let Some(doc) = &self.doc else {
            return Params::default_for(kind);
        };
        self.photo_view
            .draft
            .as_ref()
            .filter(|d| d.doc == doc.id && d.params.kind() == kind)
            .map(|d| d.params.clone())
            .unwrap_or_else(|| settings(doc, kind))
    }

    fn invalidate_photo_preview(&mut self) {
        if let Some(doc) = &mut self.doc {
            // A new revision also fences off stale asynchronous GPU frames.
            doc.damage_all();
            self.invalidate_damage();
        }
    }

    pub(crate) fn preview_photo_value(
        &mut self,
        kind: AdjustmentKind,
        spec: ParamSpec,
        value: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = &self.doc else { return };
        let params = with_value(settings(doc, kind), spec, value);
        if self
            .photo_view
            .draft
            .as_ref()
            .is_some_and(|d| d.doc == doc.id && d.params == params)
        {
            return;
        }
        self.photo_view.draft = Some(Draft {
            doc: doc.id,
            params,
        });
        self.invalidate_photo_preview();
        cx.notify();
    }

    pub(super) fn cancel_photo_preview(&mut self) -> bool {
        if self.photo_view.draft.take().is_some() {
            self.invalidate_photo_preview();
            return true;
        }
        false
    }

    pub(crate) fn finish_photo_value(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.photo_view.draft.take() else {
            return;
        };
        if self.doc.as_ref().is_some_and(|doc| doc.id == draft.doc)
            && !self.apply_photo_params(draft.params)
        {
            self.invalidate_photo_preview();
        }
        cx.notify();
    }

    fn apply_photo_params(&mut self, params: Params) -> bool {
        let Some(change) = self.doc.as_mut().and_then(|doc| apply(doc, &params)) else {
            return false;
        };
        match change {
            Change::Added(id) => self.record_added_adjustment(id, &params),
            Change::Updated(id) => self.record_adjustment_settings(id, &params),
        }
        self.status = tf!(
            "workspace.adjustment.updated",
            name = crate::ui::adjustment_name(params.kind())
        )
        .into();
        self.refresh_after_change();
        true
    }

    pub(crate) fn reset_photo_group(&mut self, kind: AdjustmentKind, cx: &mut Context<Self>) {
        self.cancel_photo_preview();
        self.apply_photo_params(Params::default_for(kind));
        cx.notify();
    }

    pub(crate) fn photo_group_expanded(&self, kind: AdjustmentKind) -> bool {
        (kind != AdjustmentKind::Levels) ^ self.photo_view.sections.contains(group_id(kind))
    }

    pub(super) fn tab_photo_number(&mut self, current: &str, backwards: bool) -> bool {
        if !current.starts_with("photo-") {
            return false;
        }
        self.commit_focused_field();
        let fields: Vec<_> = GROUPS
            .into_iter()
            .filter(|kind| self.photo_group_expanded(*kind))
            .flat_map(|kind| self.photo_params(kind).param_specs())
            .collect();
        if let Some(index) = fields.iter().position(|s| field_id(s.key) == current) {
            let next = (index + if backwards { fields.len() - 1 } else { 1 }) % fields.len();
            let spec = &fields[next];
            self.focus_field(field_id(spec.key), value_text(spec));
            self.field_anchor = 0;
        }
        true
    }

    pub(super) fn commit_photo_number(&mut self, id: &str) {
        let Some(key) = id.strip_prefix("photo-") else {
            return;
        };
        let Ok(value) = self.field_buffer.parse::<f32>() else {
            return;
        };
        for kind in GROUPS {
            let params = self.photo_params(kind);
            if let Some(spec) = params.param_specs().into_iter().find(|s| s.key == key) {
                self.apply_photo_params(with_value(params, spec, value));
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Document {
        let mut doc = Document::new("test", 4, 4, Depth::Eight);
        doc.push_layer(Layer::new_raster("photo"));
        doc.mark_saved();
        doc
    }

    fn change(doc: &Document, kind: AdjustmentKind, key: &str, value: f32) -> Params {
        let params = settings(doc, kind);
        let spec = params
            .param_specs()
            .into_iter()
            .find(|s| s.key == key)
            .unwrap();
        with_value(params, spec, value)
    }

    #[test]
    fn previews_do_not_enter_history_or_leave_a_layer_behind() {
        let mut doc = document();
        let kind = AdjustmentKind::Light;
        let original = settings(&doc, kind);
        assert_eq!(apply(&mut doc, &original), None);
        let draft = Draft {
            doc: doc.id,
            params: change(&doc, kind, "exposure", 1.5),
        };
        let restore = draft.install(&mut doc).unwrap();
        assert_eq!(settings(&doc, kind), draft.params);
        restore.finish(&mut doc);
        assert_eq!(doc.tree.layers.len(), 1);
        assert!(!doc.dirty && !doc.history.can_undo());
        assert!(matches!(
            apply(&mut doc, &draft.params),
            Some(Change::Added(_))
        ));
        let next = Draft {
            doc: doc.id,
            params: change(&doc, kind, "contrast", 40.),
        };
        let restore = next.install(&mut doc).unwrap();
        assert_eq!(settings(&doc, kind), next.params);
        restore.finish(&mut doc);
        assert_eq!(settings(&doc, kind), draft.params);
        assert!(matches!(
            apply(&mut doc, &next.params),
            Some(Change::Updated(_))
        ));
        assert_eq!(doc.tree.layers.len(), 2);
        doc.undo().unwrap();
        assert_eq!(settings(&doc, kind), draft.params);
        doc.undo().unwrap();
        assert!(!doc.dirty);
        assert_eq!(doc.tree.layers.len(), 1);
        doc.redo().unwrap();
        doc.redo().unwrap();
        assert_eq!(settings(&doc, kind), next.params);
    }

    #[test]
    fn open_and_save_keep_the_controls_separate_from_imported_adjustments() {
        let mut doc = document();
        let mut imported = adjustment(&change(&doc, AdjustmentKind::Light, "exposure", -1.25));
        imported.extras.clear();
        doc.push_layer(imported);
        for (kind, key, value) in [
            (AdjustmentKind::Light, "exposure", 0.75),
            (AdjustmentKind::HueSaturation, "hue", -42.),
            (AdjustmentKind::Levels, "gamma", 1.25),
        ] {
            let params = change(&doc, kind, key, value);
            assert!(matches!(apply(&mut doc, &params), Some(Change::Added(_))));
            for spec in params.param_specs() {
                assert_eq!(field_id(spec.key).strip_prefix("photo-"), Some(spec.key));
            }
        }
        let bytes = schist_codec_psd::write_psd(&doc).unwrap();
        let mut reopened = schist_codec_psd::read_psd(&bytes).unwrap();
        assert_eq!(reopened.tree.layers.len(), 5);
        for kind in GROUPS {
            assert_eq!(
                settings(&reopened, kind).param_specs(),
                settings(&doc, kind).param_specs()
            );
            let reset = Params::default_for(kind);
            assert!(matches!(
                apply(&mut reopened, &reset),
                Some(Change::Updated(_))
            ));
            assert_eq!(settings(&reopened, kind), reset);
        }
        assert_eq!(reopened.tree.layers.len(), 5);
        let LayerKind::Adjustment(data) = &reopened.tree.layers[1].kind else {
            panic!()
        };
        assert_eq!(
            schist_adjustments::resolve(data).param_specs()[0].value,
            -1.25
        );
    }
}
