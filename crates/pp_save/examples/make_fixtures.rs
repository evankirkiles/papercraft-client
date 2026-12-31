//! Regenerates the small documents the tests open:
//!
//! ```sh
//! cargo run --target host-tuple -p pp_save --example make_fixtures
//! ```

use std::path::Path;

use pp_core::{make_cuts::MakeCutsCommand, select::SelectionActionType, State};
use pp_save::save::Saveable;

fn main() -> anyhow::Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");

    let mut state = State::with_cube();
    write(&dir.join("cube.glb"), &state)?;

    // Every edge cut, so each face is a piece of its own
    let edges: Vec<_> = state
        .meshes
        .iter()
        .flat_map(|(m_id, mesh)| {
            // Not the diagonals inside each side, which have no fold to them
            mesh.edges
                .indices()
                .map(pp_core::id::Id::from_usize)
                .filter(|e_id| mesh.edge_fold_angle(*e_id).is_some_and(|a| a.abs() > 0.1))
                .map(move |e_id| (m_id, e_id))
                .collect::<Vec<_>>()
        })
        .collect();
    edges.iter().for_each(|id| state.select_edge(id, SelectionActionType::Select, false, false));
    // Cutting skips edges whose faces are all selected, as they'd be interior
    state.selection.faces.clear();
    MakeCutsCommand::from_select(&mut state);
    state.select_all(SelectionActionType::Deselect);
    write(&dir.join("cube-cut.glb"), &state)
}

fn write(path: &Path, state: &State) -> anyhow::Result<()> {
    let bytes = state.save()?.to_binary()?;
    println!("{} ({} bytes)", path.display(), bytes.len());
    Ok(std::fs::write(path, bytes)?)
}
