//! Spike (#247): the TypeScript bindings of the knowledge commands.

use specta_typescript::Typescript;
use tauri_specta::{Builder, collect_commands};

use crate::knowledge;

#[test]
fn spike_knowledge_bindings() {
    let builder = Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            knowledge::list_projects,
            knowledge::get_project_page,
            knowledge::update_project_details,
            knowledge::merge_projects,
            knowledge::undo_change,
            knowledge::list_people,
            knowledge::get_person_page,
            knowledge::update_person_details,
            knowledge::add_person_name,
            knowledge::merge_people,
        ])
        .dangerously_cast_bigints_to_number()
        .disable_serde_phases();
    let out = std::env::var("TRAMA_SPIKE_OUT").unwrap_or_else(|_| "/tmp/spike.ts".into());
    builder.export(Typescript::default(), out).unwrap();
}
