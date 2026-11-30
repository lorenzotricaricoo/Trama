//! Invalidate the knowledge read models at the SQLite commit boundary. Collection is
//! independent of who changed a row (command, background job, or cascading deletion).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use rusqlite::hooks::{Action, Wal};
use serde::Serialize;

use super::{Library, Result};

#[derive(Clone)]
pub(super) struct KnowledgeTracking {
    pending: Arc<AtomicU8>,
    suppress: Arc<AtomicBool>,
}

impl KnowledgeTracking {
    pub(super) fn snapshot(&self) -> u8 {
        self.pending.load(Ordering::Relaxed)
    }

    /// Prevents a rollback's WAL callback from publishing rolled-back writes. Restore
    /// only the pending writes that predated the savepoint being rolled back.
    pub(super) fn rollback(&self, snapshot: u8, rollback: impl FnOnce()) {
        let suppressed = self.suppress.swap(true, Ordering::Relaxed);
        rollback();
        self.pending.store(snapshot, Ordering::Relaxed);
        self.suppress.store(suppressed, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum KnowledgeKind {
    Sources,
    Items,
    People,
    Projects,
    Pages,
    Doubts,
    Trash,
}

impl KnowledgeKind {
    const ALL: [Self; 7] = [
        Self::Sources,
        Self::Items,
        Self::People,
        Self::Projects,
        Self::Pages,
        Self::Doubts,
        Self::Trash,
    ];

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

fn affected(table: &str) -> u8 {
    use KnowledgeKind::*;
    match table {
        // The same source row holds its title and trash state.
        "source" => Sources.bit() | Trash.bit(),
        "source_version" | "summary" | "meeting" | "track" | "transcript_segment"
        | "recording_note" => Sources.bit(),
        "item" | "evidence" => Items.bit(),
        "project" | "project_alias" => Projects.bit(),
        "person" | "person_alias" => People.bit(),
        "assignment" => Projects.bit() | Sources.bit(),
        "page" | "page_version" | "page_citation" | "task_model" => Pages.bit(),
        "doubt" => Doubts.bit(),
        "curation" => Sources.bit() | Items.bit(),
        "curator_note" | "change" => Projects.bit() | People.bit() | Items.bit(),
        _ => 0,
    }
}

impl Library {
    /// Reports conservative invalidations after successful WAL commits. The callback must
    /// not acquire the library lock. Savepoint rollbacks may over-invalidate on the next
    /// commit, but readers only see committed data. A full rollback discards the batch.
    pub fn observe_knowledge(
        &mut self,
        mut changed: impl FnMut(u64, Vec<KnowledgeKind>) + Send + 'static,
    ) -> Result<()> {
        let pending = Arc::new(AtomicU8::new(0));
        let suppress = Arc::new(AtomicBool::new(false));
        self.knowledge_tracking = Some(KnowledgeTracking {
            pending: pending.clone(),
            suppress: suppress.clone(),
        });
        let writes = pending.clone();
        self.conn
            .update_hook(Some(move |_: Action, db: &str, table: &str, _: i64| {
                if db == "main" {
                    writes.fetch_or(affected(table), Ordering::Relaxed);
                }
            }))?;
        let rollback = pending.clone();
        self.conn.rollback_hook(Some(move || {
            rollback.store(0, Ordering::Relaxed);
        }))?;
        // Registering a WAL hook replaces SQLite's auto-checkpoint hook. Preserve its
        // configured interval and PASSIVE behavior. Checkpoint errors never undo a commit.
        let threshold: i32 = self
            .conn
            .pragma_query_value(None, "wal_autocheckpoint", |r| r.get(0))?;
        let mut revision = 0;
        self.conn.wal_hook(Some(move |wal: &mut Wal, pages: i32| {
            let bits = if suppress.load(Ordering::Relaxed) {
                0
            } else {
                pending.swap(0, Ordering::Relaxed)
            };
            if bits != 0 {
                revision += 1;
                changed(
                    revision,
                    KnowledgeKind::ALL
                        .into_iter()
                        .filter(|k| bits & k.bit() != 0)
                        .collect(),
                );
            }
            if threshold > 0 && pages >= threshold {
                let _ = wal.checkpoint();
            }
            Ok(())
        }))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn one_notification_for_a_commit_and_none_for_an_aborted_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        library
            .observe_knowledge(move |revision, kinds| sink.lock().unwrap().push((revision, kinds)))
            .unwrap();
        let failed: Result<()> = library.transaction(|library| {
            library.create_note("discarded", "discarded")?;
            Err(super::super::StorageError::Invalid("abort"))
        });
        assert!(failed.is_err());
        assert!(events.lock().unwrap().is_empty());
        let note = library.create_note("kept", "kept").unwrap();
        library.trash(note.id).unwrap();
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].0, 1);
        assert_eq!(events[1].0, 2);
        assert!(events[0].1.contains(&KnowledgeKind::Sources));
        assert!(events[1].1.contains(&KnowledgeKind::Trash));
    }
}
