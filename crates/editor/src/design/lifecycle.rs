//! Layout save state is independent of raster tabs. Dirty detection compares
//! content, so undoing back to the saved document becomes clean again.
use schist_layout::LayoutDocument;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub enum Transition {
    New(schist_layout::Page),
    Close,
    Open {
        // Cloud documents have no local destination until Save As.
        path: Option<PathBuf>,
        document: Box<LayoutDocument>,
        skipped: Vec<String>,
    },
    Quit,
}
pub struct Lifecycle {
    saved: LayoutDocument,
    pub pending: Option<Transition>,
    pub waiting_save: bool,
    pub load: Arc<()>,
}
impl Lifecycle {
    pub fn new(document: &LayoutDocument) -> Self {
        Self {
            saved: document.clone(),
            pending: None,
            waiting_save: false,
            load: Arc::new(()),
        }
    }
    pub fn dirty(&self, document: &LayoutDocument) -> bool {
        self.saved != *document
    }
    /// File-name and date variables should see the proposed destination
    /// during export. Keep it on the new snapshot until the write succeeds.
    pub fn save<T>(
        &mut self,
        document: &mut LayoutDocument,
        path: &Path,
        write: impl FnOnce(&LayoutDocument) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut snapshot = document.clone();
        let now = super::now();
        snapshot.dates.created.get_or_insert(now);
        snapshot.dates.modified = Some(now);
        snapshot.file_path = Some(path.to_string_lossy().into_owned());
        if let Some(name) = path.file_name() {
            snapshot.name = name.to_string_lossy().into_owned();
        }
        let result = write(&snapshot)?;
        document.name.clone_from(&snapshot.name);
        document.file_path.clone_from(&snapshot.file_path);
        document.dates.clone_from(&snapshot.dates);
        self.saved = snapshot;
        Ok(result)
    }
    pub fn cancel(&mut self) {
        self.pending = None;
        self.waiting_save = false;
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_save_as_keeps_the_old_path_dates_and_dirty_state() {
        let mut doc = schist_layout::blank_a4();
        doc.name = "original.idml".into();
        doc.file_path = Some("source/original.idml".into());
        let mut life = Lifecycle::new(&doc);
        let original = doc.clone();
        for edited in [false, true] {
            if edited {
                doc.name = "edited".into();
            }
            let before = doc.clone();
            let result = life.save(&mut doc, Path::new("out/new.idml"), |candidate| {
                assert_eq!(candidate.name, "new.idml");
                assert_eq!(candidate.file_path.as_deref(), Some("out/new.idml"));
                assert!(candidate.dates.modified.is_some());
                Err::<(), _>(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into())
            });
            assert!(result.is_err());
            assert_eq!(doc, before);
            assert_eq!(life.dirty(&doc), edited);
            assert!(!life.dirty(&original));
        }
    }

    #[test]
    fn save_as_records_the_same_document_the_writer_saw() {
        let mut doc = schist_layout::blank_a4();
        let mut life = Lifecycle::new(&doc);
        let exported = life
            .save(&mut doc, Path::new("out/book.idml"), |candidate| {
                Ok(candidate.clone())
            })
            .unwrap();
        assert_eq!(doc, exported);
        assert_eq!(doc.name, "book.idml");
        assert_eq!(doc.file_path.as_deref(), Some("out/book.idml"));
        assert!(doc.dates.created.is_some());
        assert!(!life.dirty(&doc));
    }

    #[test]
    fn saved_content_not_undo_depth_defines_dirty_state_across_branches() {
        let mut doc = schist_layout::blank_a4();
        let mut history = schist_layout::History::default();
        let mut life = Lifecycle::new(&doc);
        for count in 1..6 {
            let saved = doc.clone();
            for n in 0..count {
                schist_layout::authoring::rectangle(
                    &mut doc,
                    &mut history,
                    0,
                    schist_layout::Rect::new(n as f32, 0.0, 20.0, 20.0),
                    schist_layout::authoring::Paint::none(),
                )
                .unwrap();
            }
            assert!(life.dirty(&doc));
            for _ in 0..count {
                history.undo(&mut doc);
            }
            assert_eq!(doc, saved);
            assert!(!life.dirty(&doc));
            schist_layout::authoring::rectangle(
                &mut doc,
                &mut history,
                0,
                schist_layout::Rect::new(40.0, 20.0, 30.0, 20.0),
                schist_layout::authoring::Paint::none(),
            )
            .unwrap();
            life.save(&mut doc, Path::new("book.idml"), |_| Ok(()))
                .unwrap();
            assert!(!life.dirty(&doc));
        }
    }
}
