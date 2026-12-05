//! Invalidate the knowledge read models at the SQLite commit boundary. Collection is
//! independent of who changed a row (command, background job, or cascading deletion).
//!
//! SQLite reports row writes to the update hook, except rows removed by a `DELETE`
//! without a `WHERE` on a table no foreign key or trigger involves (the truncate
//! optimization). A write that may take that path, or that replaces the database
//! itself (starting over, #153), says what it changed with
//! [`Library::knowledge_changed`].

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;
use rusqlite::hooks::{Action, Wal};
use serde::Serialize;

use super::{Library, Result};

type Changed = dyn FnMut(u64, Vec<KnowledgeKind>) + Send;

/// The observer of a library, kept across the connections it opens (starting over
/// replaces the database, #153).
#[derive(Clone)]
pub(super) struct KnowledgeTracking {
    pending: Arc<AtomicU16>,
    suppress: Arc<AtomicBool>,
    revision: Arc<AtomicU64>,
    changed: Arc<Mutex<Box<Changed>>>,
}

impl KnowledgeTracking {
    pub(super) fn snapshot(&self) -> u16 {
        self.pending.load(Ordering::Relaxed)
    }

    /// Prevents a rollback's WAL callback from publishing rolled-back writes. Restore
    /// only the pending writes that predated the savepoint being rolled back.
    pub(super) fn rollback(&self, snapshot: u16, rollback: impl FnOnce()) {
        let suppressed = self.suppress.swap(true, Ordering::Relaxed);
        rollback();
        self.pending.store(snapshot, Ordering::Relaxed);
        self.suppress.store(suppressed, Ordering::Relaxed);
    }

    /// Publishes what is pending, if anything, as the next revision.
    fn publish(&self) {
        let bits = if self.suppress.load(Ordering::Relaxed) {
            0
        } else {
            self.pending.swap(0, Ordering::Relaxed)
        };
        if bits == 0 {
            return;
        }
        let kinds = KnowledgeKind::ALL
            .into_iter()
            .filter(|kind| bits & kind.bit() != 0)
            .collect();
        // Under the lock, so that revisions reach the callback in order.
        let mut changed = self.changed.lock().unwrap_or_else(PoisonError::into_inner);
        let revision = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
        changed(revision, kinds);
    }

    /// Watches the writes of `conn`, a connection of the library just opened.
    fn install(&self, conn: &mut Connection) -> Result<()> {
        self.pending.store(0, Ordering::Relaxed);
        let writes = Arc::clone(&self.pending);
        conn.update_hook(Some(move |_: Action, db: &str, table: &str, _: i64| {
            if db == "main" {
                writes.fetch_or(affected(table), Ordering::Relaxed);
            }
        }))?;
        let rollback = Arc::clone(&self.pending);
        conn.rollback_hook(Some(move || {
            rollback.store(0, Ordering::Relaxed);
        }))?;
        // Registering a WAL hook replaces SQLite's auto-checkpoint hook. Preserve its
        // configured interval and PASSIVE behavior. Checkpoint errors never undo a commit.
        let threshold: i32 = conn.pragma_query_value(None, "wal_autocheckpoint", |r| r.get(0))?;
        let tracking = self.clone();
        conn.wal_hook(Some(move |wal: &mut Wal, pages: i32| {
            tracking.publish();
            if threshold > 0 && pages >= threshold {
                let _ = wal.checkpoint();
            }
            Ok(())
        }))?;
        Ok(())
    }
}

/// A read model of the knowledge that a write can change, as the `knowledge` event of the
/// desktop shell names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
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
    /// Every kind, for a change that may touch any of them.
    pub const ALL: [Self; 7] = [
        Self::Sources,
        Self::Items,
        Self::People,
        Self::Projects,
        Self::Pages,
        Self::Doubts,
        Self::Trash,
    ];

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

fn affected(table: &str) -> u16 {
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
    /// Reports conservative invalidations after successful WAL commits.
    ///
    /// The callback runs inside the commit, on the thread that writes, with the library
    /// locked: it must never block nor lock anything (the library above all). Queue what
    /// it receives and act on it elsewhere, as the desktop shell does.
    ///
    /// A rolled-back [`Library::transaction`] reports nothing, and a nested one drops
    /// only its own writes. Other failed writes (a rusqlite savepoint rolled back as the
    /// outermost transaction) may send an extra report, or add their kinds to the next
    /// one, with nothing changed in them: an extra read, never stale data.
    ///
    /// The observer stays when starting over opens the database again (#153).
    pub fn observe_knowledge(
        &mut self,
        changed: impl FnMut(u64, Vec<KnowledgeKind>) + Send + 'static,
    ) -> Result<()> {
        let tracking = KnowledgeTracking {
            pending: Arc::new(AtomicU16::new(0)),
            suppress: Arc::new(AtomicBool::new(false)),
            revision: Arc::new(AtomicU64::new(0)),
            changed: Arc::new(Mutex::new(Box::new(changed))),
        };
        tracking.install(&mut self.conn)?;
        self.knowledge_tracking = Some(tracking);
        Ok(())
    }

    /// Watches the connection that took the place of the previous one (starting over,
    /// #153), with the same observer and the same revisions.
    pub(super) fn observe_new_connection(&mut self) {
        if let Some(tracking) = &self.knowledge_tracking
            && let Err(err) = tracking.install(&mut self.conn)
        {
            crate::diagnostic!(
                "ERROR",
                "cannot watch the library for knowledge changes: {}",
                err.code()
            );
        }
    }

    /// Says that `kinds` changed in a way the update hook may not see (see the module
    /// documentation). Inside a [`Library::transaction`] it is published with the commit,
    /// or dropped with a rollback; outside one, now.
    pub fn knowledge_changed(&self, kinds: &[KnowledgeKind]) {
        let Some(tracking) = &self.knowledge_tracking else {
            return;
        };
        let bits = kinds.iter().fold(0, |bits, kind| bits | kind.bit());
        tracking.pending.fetch_or(bits, Ordering::Relaxed);
        if self.conn.is_autocommit() {
            tracking.publish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Seen = Arc<Mutex<Vec<(u64, Vec<KnowledgeKind>)>>>;

    fn observed(library: &mut Library) -> Seen {
        let events: Seen = Arc::default();
        let sink = Arc::clone(&events);
        library
            .observe_knowledge(move |revision, kinds| sink.lock().unwrap().push((revision, kinds)))
            .unwrap();
        events
    }

    #[test]
    fn one_notification_for_a_commit_and_none_for_an_aborted_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let events = observed(&mut library);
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

    #[test]
    fn a_declared_change_goes_with_the_commit_or_with_the_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let events = observed(&mut library);

        let failed: Result<()> = library.transaction(|library| {
            library.knowledge_changed(&KnowledgeKind::ALL);
            library.create_note("discarded", "discarded")?;
            Err(super::super::StorageError::Invalid("abort"))
        });
        assert!(failed.is_err());
        assert!(events.lock().unwrap().is_empty());

        library
            .transaction(|library| {
                library.knowledge_changed(&[KnowledgeKind::Doubts]);
                library.create_note("kept", "kept").map(drop)
            })
            .unwrap();
        library.knowledge_changed(&[KnowledgeKind::Pages]);
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(events[0].1.contains(&KnowledgeKind::Doubts));
        assert!(events[0].1.contains(&KnowledgeKind::Sources));
        assert_eq!(events[1], (2, vec![KnowledgeKind::Pages]));
    }
}
