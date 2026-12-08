//! Versioned schema migrations (principle A3).
//!
//! Each migration is a SQL script embedded at build time. They are applied in order,
//! each in its own transaction, and `PRAGMA user_version` records how many have run.
//! Migrations are append-only: once released, a script is never edited.

use rusqlite::Connection;

use super::error::{Result, StorageError};

/// The schema migrations, in order. Migration `n` (1-based) brings the schema to version `n`.
pub(crate) const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_initial.sql"),
    include_str!("migrations/0002_jobs.sql"),
    include_str!("migrations/0003_providers.sql"),
    include_str!("migrations/0004_model_usage.sql"),
    include_str!("migrations/0005_audio_retention.sql"),
    include_str!("migrations/0006_knowledge.sql"),
    include_str!("migrations/0007_knowledge_search.sql"),
    include_str!("migrations/0008_change_source.sql"),
    include_str!("migrations/0009_maintenance.sql"),
    include_str!("migrations/0010_page_sections.sql"),
    include_str!("migrations/0011_curation_replies.sql"),
    include_str!("migrations/0012_retired_doubts.sql"),
    include_str!("migrations/0013_change_model.sql"),
    include_str!("migrations/0014_summary_search.sql"),
    include_str!("migrations/0015_portable_paths.sql"),
    include_str!("migrations/0016_model_reasoning.sql"),
    include_str!("migrations/0017_documents.sql"),
    include_str!("migrations/0018_conversations.sql"),
    include_str!("migrations/0019_vectors.sql"),
];

/// Schema version written by this build.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// Current schema version of the database.
pub(crate) fn schema_version(conn: &Connection) -> Result<u32> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Brings the database up to date with `migrations`. Refuses a database written by a
/// newer schema, and fails without changes if a migration leaves broken foreign keys.
///
/// Foreign keys are off while the scripts run, whatever the connection had, and checked
/// after each one: a migration that rebuilds a table drops the old one, and with them on
/// that drop would run every ON DELETE CASCADE of the tables pointing to it (0017 rebuilds
/// `source`, which nearly every table points to). The connection gets its setting back.
pub(crate) fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    let enforced: bool = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    conn.pragma_update(None, "foreign_keys", false)?;
    let migrated = migrate_unchecked(conn, migrations);
    conn.pragma_update(None, "foreign_keys", enforced)?;
    migrated
}

fn migrate_unchecked(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    let supported = migrations.len() as u32;
    let found = schema_version(conn)?;
    if found > supported {
        return Err(StorageError::NewerSchema { found, supported });
    }
    for (index, script) in migrations.iter().enumerate().skip(found as usize) {
        let version = index as u32 + 1;
        let tx = conn.transaction()?;
        tx.execute_batch(script)?;
        let broken: Option<String> = tx
            .query_row(
                "SELECT \"table\" FROM pragma_foreign_key_check LIMIT 1",
                [],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|err| match err {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                err => Err(err),
            })?;
        if let Some(table) = broken {
            return Err(StorageError::Corrupt(format!(
                "migration {version} leaves broken foreign keys in {table}"
            )));
        }
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
