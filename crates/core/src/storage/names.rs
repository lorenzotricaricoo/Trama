//! The one order of names (#230): projects, people and their other names are sorted the
//! same way in the database and in Rust, so a list reads the same wherever it is built.
//!
//! Names compare by their Unicode lowercase, so `Émile` and `émile` sort together, which
//! SQLite's `NOCASE` (ASCII only) did not do. Equal names are left to the caller's next
//! key, usually the id.

use std::cmp::Ordering;

use rusqlite::Connection;

/// The name of the collation in SQL: `ORDER BY name COLLATE trama_name`.
pub(super) const COLLATION: &str = "trama_name";

/// How two names compare: by their Unicode lowercase.
pub fn compare_names(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        // The common case, without allocating.
        return a
            .bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.bytes().map(|c| c.to_ascii_lowercase()));
    }
    a.to_lowercase().cmp(&b.to_lowercase())
}

/// Makes [`COLLATION`] known to a connection.
pub(super) fn register(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_collation(COLLATION, compare_names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_compare_by_their_lowercase_also_beyond_ascii() {
        assert_eq!(compare_names("atlas", "Atlas"), Ordering::Equal);
        assert_eq!(compare_names("Atlas", "beta"), Ordering::Less);
        // NOCASE put `Émile` before `élodie`: É and é differ in their bytes.
        assert_eq!(compare_names("élodie", "Émile"), Ordering::Less);
        assert_eq!(compare_names("Émile", "émile"), Ordering::Equal);
    }

    #[test]
    fn the_database_sorts_names_the_same_way() {
        let conn = Connection::open_in_memory().unwrap();
        register(&conn).unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT name FROM (SELECT 'Émile' AS name UNION ALL SELECT 'élodie'
                 UNION ALL SELECT 'beta' UNION ALL SELECT 'Atlas')
                 ORDER BY name COLLATE trama_name",
            )
            .unwrap();
        let names: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(names, ["Atlas", "beta", "élodie", "Émile"]);
    }

    #[test]
    fn projects_and_people_are_listed_in_that_order() {
        use crate::storage::{Actor, Library, NewChange, TargetKind};
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        for (kind, name) in [
            (TargetKind::Project, "Émile"),
            (TargetKind::Project, "élodie"),
            (TargetKind::Project, "Zeta"),
            (TargetKind::Person, "Örn"),
            (TargetKind::Person, "öberg"),
        ] {
            let mut fields = crate::storage::Fields::new();
            fields.insert("name".into(), name.into());
            library
                .apply_change(NewChange::create(Actor::User, kind, fields))
                .unwrap();
        }
        let projects: Vec<String> = library
            .projects()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(projects, ["Zeta", "élodie", "Émile"]);
        let people: Vec<String> = library
            .people()
            .unwrap()
            .into_iter()
            .filter(|p| !p.is_me)
            .map(|p| p.name)
            .collect();
        assert_eq!(people, ["öberg", "Örn"]);
    }
}
