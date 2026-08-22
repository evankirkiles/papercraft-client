use pp_core::{print::PrintLayoutSettings, State};

/// Reads the document's page setup, for storing in the save file.
///
/// Only the user-configurable half of [`pp_core::print::PrintLayout`] is
/// stored. The page *grid* is deliberately left out: [`State::fit_pages_to_pieces`]
/// derives it from where the pieces actually sit, every frame, so persisting
/// the cells would only ever be a stale copy of something recomputed on load.
/// Page labels go with it, since a label belongs to a grid cell.
pub fn save_print_layout(state: &State) -> PrintLayoutSettings {
    state.printing.settings()
}

/// Applies a stored page setup to a freshly loaded document.
///
/// Files written before page setup was saved simply have nothing here, and
/// keep [`pp_core::print::PrintLayout`]'s defaults.
pub fn load_print_layout(state: &mut State, settings: &PrintLayoutSettings) {
    state.printing.apply_settings(settings);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{extra::RootExtras, load::Loadable, save::Saveable, SaveFile};
    use pp_core::{
        id::{FaceId, Id},
        measures::Dimensions,
        print::PageSize,
    };

    fn round_trip(state: &State) -> State {
        let bytes = state.save().expect("save").to_binary().expect("to_binary");
        let file = SaveFile::from_reader(std::io::Cursor::new(bytes)).expect("reopen");
        State::load(file).expect("load")
    }

    /// The case this exists for: a page size that came from a PDO has to still
    /// be there after the document is saved and reopened.
    #[test]
    fn a_page_size_and_margins_survive_a_round_trip() {
        let mut state = State::with_cube();
        state.printing.apply_settings(&pp_core::print::PrintLayoutSettings {
            page_size: PageSize::Letter,
            margin_x: 1.0,
            margin_y: 1.0,
        });

        let loaded = round_trip(&state);
        let settings = loaded.printing.settings();
        assert_eq!(settings.page_size, PageSize::Letter);
        assert_eq!(settings.margin_x, 1.0);
        assert_eq!(settings.margin_y, 1.0);
    }

    /// A custom size has to keep its actual dimensions, not collapse onto the
    /// nearest preset.
    #[test]
    fn a_custom_page_size_keeps_its_dimensions() {
        let mut state = State::with_cube();
        let dims = Dimensions { width: 12.5, height: 33.25 };
        state.printing.apply_settings(&pp_core::print::PrintLayoutSettings {
            page_size: PageSize::Custom(dims),
            margin_x: 0.25,
            margin_y: 3.5,
        });

        let loaded = round_trip(&state);
        assert_eq!(loaded.printing.settings().page_size, PageSize::Custom(dims));
        assert_eq!(loaded.printing.settings().margin_y, 3.5);
    }

    /// A preset must come back as that preset. Storing bare dimensions would
    /// reopen an A4 document as a custom size, and the settings panel would
    /// show "Custom" instead of "A4".
    #[test]
    fn a_preset_does_not_degrade_into_a_custom_size() {
        let state = State::with_cube();
        assert_eq!(state.printing.settings().page_size, PageSize::A4);
        assert_eq!(round_trip(&state).printing.settings().page_size, PageSize::A4);
    }

    /// The grid is derived, not stored, so it has to be rebuilt from where the
    /// pieces actually sit rather than arriving as a stale 1x1.
    #[test]
    fn the_page_grid_is_rebuilt_from_the_pieces_on_load() {
        let mut state = State::default();
        let m_id = state.meshes.insert(pp_core::mesh::Mesh::new_tri());
        let f_id = FaceId::from_usize(0);
        state.meshes[m_id].expand_piece(f_id).unwrap();

        // Push the piece onto the second sheet across and down
        let Dimensions { width, height } = state.printing.page_size.dimensions();
        state.meshes[m_id].transform_piece(
            &f_id,
            cgmath::Matrix4::from_translation(cgmath::Vector3::new(
                width * 1.5,
                -height * 1.5,
                0.0,
            )),
        );
        state.fit_pages_to_pieces();
        assert_eq!((state.printing.cols, state.printing.rows), (2, 2), "test premise");

        let loaded = round_trip(&state);
        assert_eq!((loaded.printing.cols, loaded.printing.rows), (2, 2));
    }

    /// Save files written before page setup was stored have no root extras at
    /// all, and must keep the defaults rather than failing to load.
    #[test]
    fn a_file_without_page_extras_falls_back_to_the_defaults() {
        let empty: RootExtras = serde_json::from_str("{}").expect("bare object");
        assert!(empty.papercraft.is_none());

        let no_print: RootExtras =
            serde_json::from_str(r#"{"papercraft":{}}"#).expect("no print key");
        assert!(no_print.papercraft.expect("papercraft").print.is_none());

        // ...which leaves a freshly loaded document on PrintLayout's defaults
        let defaults = pp_core::print::PrintLayout::default().settings();
        assert_eq!(defaults.page_size, PageSize::A4);
    }
}
