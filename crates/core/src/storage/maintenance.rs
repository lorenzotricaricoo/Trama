//! What the curator's maintenance pass reads and remembers (the `maintain` job, issue
//! #88): profiles of people and projects to compare, the merges the user undid, and the
//! candidates the model already checked.
//! The pass itself lives in `crate::curator::maintain`.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

use super::knowledge::{Doubt, Project, TargetKind};
use super::knowledge::{DoubtKind, Evidence, ItemFilter, ItemKind, Person};
use super::{Id, Library, MAX_MERGE_DEPTH, Result, Timestamp, id_column};

/// A person as the maintenance pass compares them.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonProfile {
    pub person: Person,
    /// Sources not in the trash that quote them or the actions they own, sorted.
    pub sources: Vec<Id>,
    /// The projects of those sources and of the actions they own (merges followed),
    /// sorted.
    pub projects: Vec<Id>,
    /// Their quotes shown, oldest first.
    pub quotes: Vec<Evidence>,
}

/// A project as the maintenance pass compares it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectProfile {
    pub project: Project,
    /// Its sources not in the trash (and those of the projects merged into it), newest
    /// first.
    pub sources: Vec<Id>,
    /// People quoted in those sources (merges followed), sorted.
    pub people: Vec<Id>,
}

impl Library {
    /// Whether the app is busy: a job due or running (on a source not in the trash, or
    /// with no source), or a meeting being recorded. The maintenance pass waits for an
    /// idle moment.
    pub fn is_busy(&self) -> Result<bool> {
        let now = self.now();
        let jobs: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM job LEFT JOIN source s ON s.id = job.target_id
             WHERE (job.state = 'running' OR (job.state = 'queued' AND job.run_after <= ?1))
               AND s.deleted_at IS NULL",
            [now],
            |row| row.get(0),
        )?;
        if jobs > 0 {
            return Ok(true);
        }
        let recording: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM meeting WHERE status = 'recording' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(recording.is_some())
    }

    /// Runs of the curator that finished well after `since` (all of them for `None`).
    pub fn curations_done_since(&self, since: Option<Timestamp>) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM curation WHERE state = 'done' AND finished_at > ?1",
            [since.unwrap_or(i64::MIN)],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// The project a project was merged into, following the chain; itself when it was not
    /// merged.
    pub fn project_root(&self, mut id: Id) -> Result<Id> {
        for _ in 0..MAX_MERGE_DEPTH {
            match self.project(id)?.merged_into_id {
                Some(into) => id = into,
                None => break,
            }
        }
        Ok(id)
    }

    /// The person a person was merged into, following the chain; themselves when they
    /// were not merged.
    pub fn person_root(&self, mut id: Id) -> Result<Id> {
        for _ in 0..MAX_MERGE_DEPTH {
            match self.person(id)?.merged_into_id {
                Some(into) => id = into,
                None => break,
            }
        }
        Ok(id)
    }

    /// Every person who is neither removed nor merged, with their sources, projects and
    /// quotes.
    pub fn person_profiles(&self) -> Result<Vec<PersonProfile>> {
        let mut roots: HashMap<Id, Id> = HashMap::new();
        let mut profiles = Vec::new();
        for person in self.people()? {
            let (sources, projects) = self.person_reach(person.id, &mut roots)?;
            let quotes = self.person_evidence(person.id)?;
            profiles.push(PersonProfile {
                person,
                sources,
                projects,
                quotes,
            });
        }
        Ok(profiles)
    }

    /// The projects of a person, as [`PersonProfile::projects`] has them: those of the
    /// sources that quote them or the actions they own, and of those actions.
    pub fn person_projects(&self, id: Id) -> Result<Vec<Id>> {
        Ok(self.person_reach(id, &mut HashMap::new())?.1)
    }

    /// The sources and projects of a person ([`PersonProfile`]), sorted; `roots` keeps the
    /// projects merged into others already followed.
    fn person_reach(&self, id: Id, roots: &mut HashMap<Id, Id>) -> Result<(Vec<Id>, Vec<Id>)> {
        let mut sources: Vec<Id> = {
            let mut stmt = self.conn.prepare_cached(&format!(
                "{} SELECT DISTINCT v.source_id FROM evidence e
                 JOIN source_version v ON v.id = e.version_id
                 JOIN source s ON s.id = v.source_id
                 LEFT JOIN change c ON c.id = e.change_id
                 LEFT JOIN item i ON i.id = e.item_id
                 WHERE (e.person_id IN (SELECT id FROM family)
                        OR (i.owner_id IN (SELECT id FROM family)
                            AND i.removed_at IS NULL AND i.merged_into_id IS NULL))
                   AND (e.change_id IS NULL OR c.state = 'applied')
                   AND s.deleted_at IS NULL",
                super::knowledge::merged_family("person")
            ))?;
            stmt.query_map([id.to_string()], |row| id_column(row, 0))?
                .collect::<rusqlite::Result<_>>()?
        };
        sources.sort_unstable();
        let mut projects: Vec<Id> = Vec::new();
        for &source in &sources {
            for assignment in self.assignments(source)? {
                projects.push(assignment.project_id);
            }
        }
        let owned = ItemFilter {
            owner_id: Some(id),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        };
        projects.extend(
            self.items(&owned)?
                .into_iter()
                .filter_map(|i| i.item.project_id),
        );
        let mut resolved = Vec::new();
        for project in projects {
            let root = match roots.get(&project) {
                Some(root) => *root,
                None => {
                    let root = self.project_root(project)?;
                    roots.insert(project, root);
                    root
                }
            };
            resolved.push(root);
        }
        resolved.sort_unstable();
        resolved.dedup();
        Ok((sources, resolved))
    }

    /// Every project that is neither removed, merged nor archived, with its sources and
    /// the people they quote.
    pub fn project_profiles(&self) -> Result<Vec<ProjectProfile>> {
        let mut roots: HashMap<Id, Id> = HashMap::new();
        let mut profiles = Vec::new();
        for project in self.projects()? {
            if project.archived_at.is_some() {
                continue;
            }
            let sources = self.project_sources(project.id)?;
            let mut people = Vec::new();
            for &source in &sources {
                for person in self.source_people(source)? {
                    let root = match roots.get(&person) {
                        Some(root) => *root,
                        None => {
                            let root = self.person_root(person)?;
                            roots.insert(person, root);
                            root
                        }
                    };
                    people.push(root);
                }
            }
            people.sort_unstable();
            people.dedup();
            profiles.push(ProjectProfile {
                project,
                sources,
                people,
            });
        }
        Ok(profiles)
    }

    /// Every doubt of a kind, in any state, oldest first.
    pub fn doubts_of_kind(&self, kind: DoubtKind) -> Result<Vec<Doubt>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {} FROM doubt WHERE kind = ?1 ORDER BY created_at, id",
            super::knowledge::DOUBT_COLUMNS
        ))?;
        let rows = stmt.query_map([kind.as_str()], super::knowledge::doubt_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Merges of people or projects that the user undid, as (merged, into) pairs: the
    /// curator never proposes them again, in either direction.
    pub fn merges_undone_by_user(&self, kind: TargetKind) -> Result<Vec<(Id, Id)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT c.target_id, json_extract(c.after, '$.merged_into_id') FROM change c
             WHERE c.operation = 'merge' AND c.target_kind = ?1 AND c.undoes_id IS NULL
               AND EXISTS (SELECT 1 FROM change u WHERE u.undoes_id = c.id AND u.actor = 'user')",
        )?;
        let rows = stmt.query_map([kind.as_str()], |row| {
            Ok((id_column(row, 0)?, id_column(row, 1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The candidates the model checked and found nothing to ask about: the basis of each
    /// check, by subject.
    pub fn maintenance_checks(&self) -> Result<HashMap<String, String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT subject, basis FROM maintenance_check")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Remembers that the model checked a candidate and found nothing to ask about.
    pub fn record_maintenance_check(
        &mut self,
        subject: &str,
        basis: &str,
        model: &str,
        confidence: f64,
    ) -> Result<()> {
        let now = self.now();
        self.conn.execute(
            "INSERT INTO maintenance_check (subject, basis, model, confidence, checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (subject) DO UPDATE SET basis = excluded.basis, model = excluded.model,
                 confidence = excluded.confidence, checked_at = excluded.checked_at",
            params![subject, basis, model, confidence.clamp(0.0, 1.0), now],
        )?;
        Ok(())
    }
}
