//! Draw and pick unidentified faces using the same document-space geometry.
//! These are canvas extras, never layers or pixels in an exported photo.
use super::*;

#[derive(Clone, Copy)]
enum Target {
    Cloud(usize),
    #[cfg(not(target_arch = "wasm32"))]
    Local(schist_gallery::FaceRect),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BoxEdges {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl BoxEdges {
    fn from_photo([x, y, w, h]: [f32; 4], (width, height): (f32, f32)) -> Option<Self> {
        if ![x, y, w, h].iter().all(|v| v.is_finite()) {
            return None;
        }
        let edges = Self {
            left: x.max(0.) * width,
            top: y.max(0.) * height,
            right: (x + w).min(1.) * width,
            bottom: (y + h).min(1.) * height,
        };
        (edges.left < edges.right && edges.top < edges.bottom).then_some(edges)
    }

    fn area(self) -> f32 {
        (self.right - self.left) * (self.bottom - self.top)
    }

    fn hit(self, (x, y): (f32, f32), zoom: f32, inside: bool) -> bool {
        let distance = (x - self.left)
            .min(self.right - x)
            .min(y - self.top)
            .min(self.bottom - y)
            * zoom;
        // The hand can pick the whole face. Leave the interior free for
        // retouching with other tools, with a constant-size edge target.
        distance >= -4. && (inside || distance <= 4.)
    }
}

impl Workspace {
    fn editor_faces(&self, include_named: bool) -> Vec<(BoxEdges, Target)> {
        let mut boxes = Vec::new();
        if !self.view.extras || self.design_mode() {
            return boxes;
        }
        let Some(doc) = &self.doc else {
            return boxes;
        };
        let size = (doc.width as f32, doc.height as f32);
        if let Some(remote) = self.cloud.docs.get(&doc.id) {
            if !remote.detached {
                for (i, face) in remote.asset.faces.iter().enumerate() {
                    let r = &face.rect;
                    if include_named || face.person_id.is_none() {
                        if let Some(edges) = BoxEdges::from_photo([r.x, r.y, r.w, r.h], size) {
                            boxes.push((edges, Target::Cloud(i)));
                        }
                    }
                }
            }
            return boxes;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = self.library.edit_backings.get(&doc.id) {
            for face in self.library.detected_faces(path).unwrap_or_default() {
                let r = face.rect;
                if self.library.is_ignored(path, &r)
                    || (!include_named && self.library.person_of(path, &r).is_some())
                {
                    continue;
                }
                if let Some(edges) = BoxEdges::from_photo([r.x, r.y, r.w, r.h], size) {
                    boxes.push((edges, Target::Local(r)));
                }
            }
        }
        boxes
    }

    pub(super) fn editor_face_overlays(&self, overlays: &mut Vec<Overlay>) {
        for (b, _) in self.editor_faces(false) {
            let (l, t, r, b) = (b.left, b.top, b.right, b.bottom);
            for (x1, y1, x2, y2) in [(l, t, r, t), (r, t, r, b), (r, b, l, b), (l, b, l, t)] {
                overlays.push(Overlay::GuideLine { x1, y1, x2, y2 });
            }
        }
    }

    pub(super) fn pick_editor_face(
        &mut self,
        pos: (f32, f32),
        context: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let hit = self
            .editor_faces(context)
            .into_iter()
            .filter(|(b, _)| b.hit(pos, self.zoom, context || self.panning_tool()))
            .min_by(|(a, _), (b, _)| a.area().total_cmp(&b.area()));
        let (Some(doc), Some((_, target))) = (&self.doc, hit) else {
            return false;
        };
        match target {
            Target::Cloud(i) => {
                let asset = self.cloud.docs[&doc.id].asset.clone();
                self.cloud_face_name(&asset, Some(&asset.faces[i]), None, cx);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Target::Local(rect) => {
                let path = self.library.edit_backings[&doc.id].clone();
                let name = self
                    .library
                    .person_of(&path, &rect)
                    .map(|i| self.library.people[i].name.clone())
                    .unwrap_or_default();
                self.open_modal(
                    Modal::PersonName {
                        target: PersonNameTarget::Face { path, rect },
                        name: name.clone(),
                    },
                    cx,
                );
                self.focus_field("person-name", name);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::BoxEdges;

    #[test]
    fn face_targets_use_photo_dimensions_and_screen_scale() {
        let rect = BoxEdges::from_photo([0.25, 0.125, 0.5, 0.25], (800., 400.)).unwrap();
        assert_eq!(rect.area(), 40000.);
        assert!(rect.hit((400., 100.), 2., true));
        assert!(!rect.hit((400., 100.), 2., false));
        assert!(rect.hit((198., 100.), 2., false));
        assert!(!rect.hit((198., 100.), 3., true));
        assert!(rect.hit((400., 151.), 0.5, false));
        assert!(!rect.hit((100., 100.), 1., true));
    }

    #[test]
    fn clips_partial_faces_and_skips_invalid_boxes() {
        let size = (100., 200.);
        assert_eq!(
            BoxEdges::from_photo([-0.25, 0.75, 0.5, 0.5], size)
                .unwrap()
                .area(),
            1250.
        );
        for bad in [
            [0., 0., 0., 1.],
            [1.2, 0., 0.2, 0.2],
            [0., f32::NAN, 0.2, 0.2],
        ] {
            assert!(BoxEdges::from_photo(bad, size).is_none());
        }
    }
}
