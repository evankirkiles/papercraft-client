//! The shaping and layout engine, and the font database behind it.

use std::collections::{BTreeMap, BTreeSet};

use cosmic_text::{Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap};
use pp_core::{measures::Rect, print::TextAlign, TextBoxId};

use crate::units::{cm_to_px, pt_to_px, px_to_cm};

/// The line height a face is laid out at, as a multiple of its em size, before
/// the style's own leading is added.
///
/// cosmic-text wants a line height up front, at `Metrics` construction, which
/// is before there is a shaped line to ask the face about - so this is a
/// constant rather than the face's real `ascent + descent`. 1.2 em is the
/// long-standing typographic default and is what the editing overlay already
/// used, so single-spaced text keeps the leading it has today.
const LINE_HEIGHT_FACTOR: f32 = 1.2;

/// The words an empty box is laid out from, so that a box which has been placed
/// but not yet typed into is something the user can see and click.
///
/// Shaped in the box's own face, size and alignment, so the placeholder is also
/// a preview of what typing into it will look like, and so the footprint it
/// measures to is the one the first line of real text will have. The renderer
/// greys it and frames it - and leaves it off the printed page entirely; see
/// [`pp_core::print::TextBox::is_placeholder`].
pub const PLACEHOLDER: &str = "Text";

/// Everything needed to turn a [`pp_core::print::TextBox`] into positioned
/// glyphs: the faces, the shaper's caches, and one shaped buffer per box.
pub struct TextSystem {
    font_system: FontSystem,
    swash_cache: SwashCache,
    /// One shaped buffer per box. Rebuilt when the box's content or style
    /// changes, and kept between frames so panning and zooming - which change
    /// nothing about the layout - cost nothing.
    buffers: BTreeMap<TextBoxId, Buffer>,
    /// Families a document asked for that the database has no face for.
    ///
    /// Recorded rather than reported as an error: the client fetches fonts
    /// lazily, so a family being absent usually means "not yet" rather than
    /// "never". The text renders in fontdb's fallback until it arrives.
    pending_families: BTreeSet<String>,
}

impl std::fmt::Debug for TextSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextSystem")
            .field("buffers", &self.buffers.len())
            .field("pending_families", &self.pending_families)
            .finish_non_exhaustive()
    }
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    /// A system with only the bundled faces loaded.
    ///
    /// Built from an empty database rather than [`FontSystem::new`], which
    /// scans the host's installed fonts: a document names its font by family,
    /// so a page has to look the same wherever it is opened, and that only
    /// holds for faces that travel with the app. It also means nothing here
    /// depends on there being a filesystem to scan.
    pub fn new() -> Self {
        let mut db = cosmic_text::fontdb::Database::new();
        for (name, data) in crate::fonts::BUNDLED {
            db.load_font_data(data.to_vec());
            log::debug!("loaded bundled face {name}");
        }
        db.set_sans_serif_family(crate::fonts::FALLBACK_FAMILY);
        Self {
            font_system: FontSystem::new_with_locale_and_db("en-US".to_string(), db),
            swash_cache: SwashCache::new(),
            buffers: BTreeMap::new(),
            pending_families: BTreeSet::new(),
        }
    }

    /// Adds a face from font file bytes, returning the families it provided.
    ///
    /// This is how every face other than the bundled default arrives: the
    /// client fetches the file and hands the bytes over. Returns the family
    /// names so the caller can tell whether it got the font it asked for.
    ///
    /// The [`FontSystem`] is rebuilt around its own database rather than being
    /// mutated in place. `db_mut` clears the font *matching* cache but not the
    /// shaped-run cache, which is keyed by text and attributes and knows
    /// nothing about the database moving under it - so text already shaped in a
    /// fallback would go on being served from that cache, and a font arriving
    /// late would never appear on the page. Rebuilding drops every cache at
    /// once, and keeps the same `Database`, so the face ids the glyph atlas is
    /// keyed by stay valid.
    pub fn register_font(&mut self, data: Vec<u8>) -> Vec<String> {
        let placeholder =
            FontSystem::new_with_locale_and_db(String::new(), cosmic_text::fontdb::Database::new());
        let (locale, mut db) =
            std::mem::replace(&mut self.font_system, placeholder).into_locale_and_db();

        let before: BTreeSet<_> = db.faces().map(|face| face.id).collect();
        db.load_font_data(data);
        let families: Vec<String> = db
            .faces()
            .filter(|face| !before.contains(&face.id))
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect();

        self.font_system = FontSystem::new_with_locale_and_db(locale, db);
        // Every buffer was shaped against the old database, and any of them
        // could have been falling back to a face this file just replaced.
        // Dropping them all makes the next `layout` reshape everything.
        self.buffers.clear();
        for family in &families {
            self.pending_families.remove(family);
        }
        families
    }

    /// Whether the database has a face for `family`.
    pub fn has_family(&self, family: &str) -> bool {
        self.font_system
            .db()
            .faces()
            .any(|face| face.families.iter().any(|(name, _)| name == family))
    }

    /// The families some box asked for that aren't loaded, for the client to go
    /// and fetch.
    pub fn missing_families(&self) -> Vec<String> {
        self.pending_families.iter().cloned().collect()
    }

    /// The shaped buffer for a box, if it has been laid out.
    pub fn buffer(&self, id: TextBoxId) -> Option<&Buffer> {
        self.buffers.get(&id)
    }

    /// The shaper and the glyph cache, for the renderer to rasterize with.
    pub fn rasterizer(&mut self) -> (&mut FontSystem, &mut SwashCache) {
        (&mut self.font_system, &mut self.swash_cache)
    }

    /// The shaped buffers alongside the shaper and glyph cache.
    ///
    /// Handed over together because the renderer needs to read a buffer's
    /// glyphs *while* rasterizing them into its atlas, and taking those as two
    /// separate borrows of `self` would conflict. Returning disjoint fields
    /// from one `&mut self` is the borrow checker's own way of saying they
    /// don't alias.
    pub fn parts(&mut self) -> (&BTreeMap<TextBoxId, Buffer>, &mut FontSystem, &mut SwashCache) {
        (&self.buffers, &mut self.font_system, &mut self.swash_cache)
    }

    /// Reshapes every box whose content or style changed, and writes the
    /// measured footprint back into the document.
    ///
    /// The write-back is the whole point of this crate's position in the
    /// dependency graph: `bounds` drives the page grid and the select quad, and
    /// nothing in `pp_core` can compute how wide a string of a given font is.
    pub fn layout(&mut self, state: &mut pp_core::State) {
        // Drop buffers for boxes that were deleted or undone away.
        self.buffers.retain(|id, _| state.text_boxes.contains_key(id));

        for (id, text_box) in state.text_boxes.iter_mut() {
            if !text_box.needs_layout && self.buffers.contains_key(id) {
                continue;
            }
            if !self.has_family(&text_box.style.font_family) {
                self.pending_families.insert(text_box.style.font_family.clone());
            }

            let font_size = pt_to_px(text_box.style.size_pt);
            let line_height =
                font_size * LINE_HEIGHT_FACTOR + cm_to_px(text_box.style.line_spacing_cm);
            let mut buffer =
                Buffer::new(&mut self.font_system, Metrics::new(font_size, line_height));
            let attrs = Attrs::new().family(Family::Name(&text_box.style.font_family));
            let align = align_of(text_box.style.align);
            // A box with nothing in it is laid out from placeholder words
            // instead, which is what gives it a footprint to be seen, clicked
            // and dragged by while it waits to be typed into. The renderer
            // knows to grey those and to keep them off the printed page; see
            // `pp_core::print::TextBox::is_placeholder`.
            let content =
                if text_box.is_placeholder() { PLACEHOLDER } else { text_box.content.as_str() };
            // A width of zero would wrap every glyph onto its own line, so a box
            // drawn as a bare click - and any width that has been dragged or
            // typed down to nothing - is treated as auto-sized instead.
            let wrap_px = text_box
                .style
                .wrap_width_cm
                .map(cm_to_px)
                .filter(|width| width.is_finite() && *width > 0.0);

            let width_px = {
                let mut buffer = buffer.borrow_with(&mut self.font_system);
                match wrap_px {
                    // A fixed-width box wraps between words, and is that wide
                    // whatever is typed into it. `WordOrGlyph` rather than
                    // `Word` so a single word longer than the box breaks instead
                    // of running out past its own edge.
                    Some(width_px) => {
                        buffer.set_wrap(Wrap::WordOrGlyph);
                        buffer.set_size(Some(width_px), None);
                        buffer.set_text(content, &attrs, Shaping::Advanced, align);
                        buffer.shape_until_scroll(false);
                        width_px
                    }
                    // An auto-sized box breaks only where a newline was typed,
                    // and is as wide as that makes it - which is not known until
                    // it has been shaped once.
                    None => {
                        buffer.set_wrap(Wrap::None);
                        buffer.set_size(None, None);
                        buffer.set_text(content, &attrs, Shaping::Advanced, None);
                        buffer.shape_until_scroll(false);
                        let width_px = measure_px(&buffer).0;

                        // Aligning needs a width to align *within*. Given none,
                        // cosmic-text falls back to each line's own width, which
                        // makes every alignment correction zero - so a two-line
                        // box would center each line on itself and look exactly
                        // like a left-aligned one. Shaping again against the
                        // measured width is what actually flushes the short
                        // lines. Left needs no correction, and is the common
                        // case, so it skips the second pass.
                        if align.is_some_and(|align| align != Align::Left) && width_px > 0.0 {
                            buffer.set_size(Some(width_px), None);
                            buffer.set_text(content, &attrs, Shaping::Advanced, align);
                            buffer.shape_until_scroll(false);
                        }
                        width_px
                    }
                }
            };

            text_box.bounds = measure(&buffer, width_px, text_box.style.align);
            text_box.needs_layout = false;
            text_box.is_dirty = true;
            self.buffers.insert(*id, buffer);
        }
    }
}

/// The alignment to shape with, as cosmic-text names it.
fn align_of(align: TextAlign) -> Option<Align> {
    Some(match align {
        TextAlign::Left => Align::Left,
        TextAlign::Center => Align::Center,
        TextAlign::Right => Align::Right,
    })
}

/// A shaped buffer's own extent in layout pixels: its longest line, and the
/// bottom of its last one.
fn measure_px(buffer: &Buffer) -> (f32, f32) {
    let mut width_px: f32 = 0.0;
    let mut height_px: f32 = 0.0;
    for run in buffer.layout_runs() {
        width_px = width_px.max(run.line_w);
        height_px = height_px.max(run.line_top + run.line_height);
    }
    (width_px, height_px)
}

/// A shaped buffer's footprint in centimeters, anchored the way `align` implies.
///
/// `width_px` is the width the buffer was *laid out at*, which for a fixed-width
/// box is wider than its longest line whenever the last word left a ragged edge.
/// Measuring the lines instead would shrink the box back to its content, moving
/// the very edge a centered or right-aligned line is flushed to, and undoing the
/// wrap on the next pass.
///
/// Anchored rather than centered so that the point the box was drawn at stays
/// put as it reflows, instead of the text creeping outward in every direction as
/// it is typed. *Which* point that is follows the alignment - the left edge, the
/// center, or the right edge - so typing into a centered box grows it equally
/// both ways and a right-flushed one grows leftward. See
/// [`pp_core::print::anchored_for`].
fn measure(buffer: &Buffer, width_px: f32, align: pp_core::print::TextAlign) -> Rect<f32> {
    let height_px = measure_px(buffer).1;
    pp_core::print::anchored_for(
        pp_core::measures::Dimensions { width: px_to_cm(width_px), height: px_to_cm(height_px) },
        align,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pp_core::print::{TextAlign, TextBox, TextStyle};

    /// A state holding one box with `content`, laid out.
    fn laid_out(content: &str, style: TextStyle) -> (TextSystem, pp_core::State) {
        let mut state = pp_core::State::default();
        let id = TextBoxId(1);
        let mut text_box = TextBox::new([0.0, 0.0]);
        text_box.content = content.to_string();
        text_box.style = style;
        state.text_boxes.insert(id, text_box);
        let mut system = TextSystem::new();
        system.layout(&mut state);
        (system, state)
    }

    fn bounds(content: &str, style: TextStyle) -> pp_core::measures::Rect<f32> {
        laid_out(content, style).1.text_boxes[&TextBoxId(1)].bounds
    }

    #[test]
    fn the_bundled_default_face_is_loaded() {
        let system = TextSystem::new();
        assert!(system.has_family(crate::fonts::FALLBACK_FAMILY));
        assert!(system.missing_families().is_empty());
    }

    #[test]
    fn laying_out_measures_a_footprint_and_clears_the_flag() {
        let (_, state) = laid_out("Hello", TextStyle::default());
        let text_box = &state.text_boxes[&TextBoxId(1)];
        assert!(!text_box.needs_layout, "layout should clear its own flag");
        assert!(text_box.bounds.width > 0.0, "measured no width");
        assert!(text_box.bounds.height > 0.0, "measured no height");
        // Anchored at its top-left, so the corner the box was placed at stays
        // put and the text grows down and to the right of it.
        assert_eq!(text_box.bounds.x, 0.0);
        assert!((text_box.bounds.y + text_box.bounds.height).abs() < 1e-6);
    }

    /// 12 pt single-spaced text is a shade over 0.42 cm per line. This is the
    /// test that would catch the unit chain being wrong by a factor of DPI.
    #[test]
    fn a_line_is_about_the_physical_height_its_point_size_implies() {
        let height = bounds("Hello", TextStyle::default()).height;
        let em_cm = crate::units::px_to_cm(crate::units::pt_to_px(12.0));
        assert!(
            (height - em_cm * LINE_HEIGHT_FACTOR).abs() < 0.02,
            "a 12pt line measured {height} cm, expected about {}",
            em_cm * LINE_HEIGHT_FACTOR
        );
    }

    #[test]
    fn more_lines_are_taller_and_leading_makes_them_taller_still() {
        let one = bounds("Hello", TextStyle::default());
        let two = bounds("Hello\nWorld", TextStyle::default());
        assert!(two.height > one.height * 1.9, "{} vs {}", two.height, one.height);

        let leaded =
            bounds("Hello\nWorld", TextStyle { line_spacing_cm: 0.5, ..TextStyle::default() });
        // One gap of extra leading between two lines - the leading applies to
        // each line's height, so two lines carry it twice.
        assert!(leaded.height > two.height + 0.9, "{} vs {}", leaded.height, two.height);
    }

    #[test]
    fn longer_text_is_wider_and_bigger_text_is_bigger() {
        assert!(
            bounds("HelloHello", TextStyle::default()).width
                > bounds("Hello", TextStyle::default()).width
        );
        let big = TextStyle { size_pt: 24.0, ..TextStyle::default() };
        let small = bounds("Hello", TextStyle::default());
        let large = bounds("Hello", big);
        assert!((large.width / small.width - 2.0).abs() < 0.1, "24pt should be twice 12pt");
    }

    /// No soft wrapping: a long line stays one line, however wide it gets.
    #[test]
    fn text_never_wraps_on_its_own() {
        let long = "the quick brown fox jumps over the lazy dog and keeps on going";
        let one_line = bounds(long, TextStyle::default());
        let short = bounds("x", TextStyle::default());
        assert!((one_line.height - short.height).abs() < 1e-3, "it wrapped");
    }

    /// The whole point of a drawn box: the words break between themselves to
    /// fit the width, rather than running off the end of it or being chopped
    /// mid-word.
    #[test]
    fn a_fixed_width_box_wraps_between_words() {
        let long = "the quick brown fox jumps over the lazy dog";
        let auto = bounds(long, TextStyle::default());
        let style = TextStyle { wrap_width_cm: Some(auto.width / 3.0), ..TextStyle::default() };
        let (system, state) = laid_out(long, style);

        let wrapped = state.text_boxes[&TextBoxId(1)].bounds;
        assert!(wrapped.height > auto.height * 2.0, "it did not wrap: {wrapped:?}");

        // Every visual line is a run of whole words. Reading them back out of
        // the shaped buffer is what proves the break *points*, rather than
        // merely that some break happened. `run.text` is the whole logical
        // line, so each visual line is sliced out by its own glyphs' byte range.
        let buffer = system.buffer(TextBoxId(1)).expect("shaped");
        let lines: Vec<&str> = buffer
            .layout_runs()
            .filter_map(|run| {
                let start = run.glyphs.first()?.start;
                let end = run.glyphs.last()?.end;
                Some(run.text[start..end].trim())
            })
            .collect();
        assert!(lines.len() >= 3, "expected several lines, got {lines:?}");
        assert_eq!(lines.join(" "), long, "a word was broken: {lines:?}");
    }

    /// A fixed-width box is the width it was drawn at, not the width of its
    /// longest line. If it shrank to its content, the edge that a centered or
    /// right-aligned line is flushed to would move every time a word was typed.
    #[test]
    fn a_fixed_width_box_measures_the_width_it_was_given() {
        let style = TextStyle { wrap_width_cm: Some(6.0), ..TextStyle::default() };
        let measured = bounds("hi", style);
        assert!((measured.width - 6.0).abs() < 1e-3, "measured {}", measured.width);
        assert!(measured.height > 0.0);
    }

    /// A width of zero would put every glyph on its own line, so it is treated
    /// as no width at all.
    #[test]
    fn a_zero_width_box_is_auto_sized() {
        let style = TextStyle { wrap_width_cm: Some(0.0), ..TextStyle::default() };
        assert_eq!(bounds("hello", style).width, bounds("hello", TextStyle::default()).width);
    }

    /// A box nobody has typed into yet is laid out from the placeholder, so it
    /// has a footprint to be seen, clicked and dragged by - and the footprint
    /// is the placeholder's own, in the box's face and size.
    #[test]
    fn an_empty_box_is_measured_from_its_placeholder() {
        let empty = bounds("", TextStyle::default());
        let placeholder = bounds(PLACEHOLDER, TextStyle::default());
        assert_eq!(empty.width, placeholder.width);
        assert_eq!(empty.height, placeholder.height);
        assert!(empty.width > 0.0, "an empty box still has somewhere to click");

        // ...and it follows the style, so the stand-in previews what typing
        // into the box will actually look like.
        let big = TextStyle { size_pt: 48.0, ..TextStyle::default() };
        assert!(bounds("", big).width > empty.width * 2.0);
    }

    /// Whitespace is not words: a box holding only a newline is still empty,
    /// and would otherwise measure as a tall sliver with nothing in it.
    #[test]
    fn a_box_of_whitespace_is_measured_from_its_placeholder_too() {
        assert_eq!(
            bounds("   \n ", TextStyle::default()).width,
            bounds("", TextStyle::default()).width
        );
    }

    /// Where the box sits relative to its anchor is what the alignment decides:
    /// the anchor is the left edge, the center, or the right edge, so that
    /// typing grows the box the way its alignment implies. See
    /// `pp_core::print::anchored_for`.
    #[test]
    fn the_measured_box_hangs_off_the_edge_its_alignment_flushes_to() {
        let at = |align| {
            let measured = bounds("Bulbasaur", TextStyle { align, ..TextStyle::default() });
            (measured.x, measured.width)
        };
        let (left_x, width) = at(TextAlign::Left);
        assert_eq!(left_x, 0.0);
        assert!((at(TextAlign::Center).0 + width / 2.0).abs() < 1e-5);
        assert!((at(TextAlign::Right).0 + width).abs() < 1e-5);
    }

    /// The regression guard for the second shaping pass. cosmic-text aligns
    /// within the buffer's width, and given none it falls back to each line's
    /// own width - which makes every correction zero, so an auto-sized box
    /// would center each line on itself and look exactly left-aligned.
    #[test]
    fn centering_an_auto_sized_box_moves_its_shorter_line() {
        let text = "an extremely long first line\nshort";
        let left = TextStyle { align: TextAlign::Left, ..TextStyle::default() };
        let centered = TextStyle { align: TextAlign::Center, ..TextStyle::default() };

        // The box is the same size either way - alignment moves glyphs inside
        // it, it does not resize it.
        assert!((bounds(text, centered.clone()).width - bounds(text, left.clone()).width) < 1e-3);

        let short_line_x = |style: TextStyle| {
            let (system, _) = laid_out(text, style);
            let buffer = system.buffer(TextBoxId(1)).expect("shaped");
            let run = buffer
                .layout_runs()
                .find(|run| run.text.trim() == "short")
                .expect("the short line");
            run.glyphs.first().expect("a glyph").x
        };
        assert!(short_line_x(centered) > short_line_x(left) + 1.0, "the short line did not move");
    }

    #[test]
    fn right_aligning_flushes_the_short_line_further_than_centering() {
        let text = "an extremely long first line\nshort";
        let x = |align| {
            let (system, _) = laid_out(text, TextStyle { align, ..TextStyle::default() });
            let buffer = system.buffer(TextBoxId(1)).expect("shaped");
            buffer
                .layout_runs()
                .find(|run| run.text.trim() == "short")
                .expect("the short line")
                .glyphs
                .first()
                .expect("a glyph")
                .x
        };
        assert!(x(TextAlign::Right) > x(TextAlign::Center));
        assert!(x(TextAlign::Center) > x(TextAlign::Left));
    }

    /// Alignment applies inside a drawn box too, where the width is the one the
    /// user drew rather than one measured from the text.
    #[test]
    fn a_fixed_width_box_aligns_within_the_drawn_width() {
        let styled = |align| TextStyle { align, wrap_width_cm: Some(8.0), ..TextStyle::default() };
        let x = |align| {
            let (system, _) = laid_out("hi", styled(align));
            let buffer = system.buffer(TextBoxId(1)).expect("shaped");
            buffer.layout_runs().next().expect("a line").glyphs.first().expect("a glyph").x
        };
        assert!(x(TextAlign::Right) > x(TextAlign::Left) + 1.0);
    }

    /// A family with no face still lays out - in the fallback - and is reported
    /// so the client knows to go and fetch it.
    #[test]
    fn a_missing_family_is_recorded_rather_than_failing() {
        let style = TextStyle { font_family: "Berlin Sans FB".into(), ..TextStyle::default() };
        let (system, state) = laid_out("Hello", style);
        assert_eq!(system.missing_families(), vec!["Berlin Sans FB".to_string()]);
        assert!(state.text_boxes[&TextBoxId(1)].bounds.width > 0.0, "fallback drew nothing");
    }

    /// The app's actual sequence: a box is laid out in a face that exists, then
    /// restyled to one that doesn't. The second layout has a *cached buffer*
    /// and only `needs_layout` to go on, which is the path the first-layout
    /// test above never exercises.
    #[test]
    fn a_family_that_goes_missing_on_a_restyle_is_recorded_too() {
        let (mut system, mut state) = laid_out("Hello", TextStyle::default());
        assert!(system.missing_families().is_empty());

        let text_box = state.text_boxes.get_mut(&TextBoxId(1)).unwrap();
        text_box.style.font_family = "Totally Fake Face".into();
        text_box.needs_layout = true;
        system.layout(&mut state);

        assert_eq!(system.missing_families(), vec!["Totally Fake Face".to_string()]);
    }

    /// A face arriving after the fact has to actually change what is drawn.
    /// cosmic-text caches shaped runs, and that cache does not know the font
    /// database moved under it.
    #[test]
    fn a_face_registered_later_is_picked_up_on_the_next_layout() {
        let style = TextStyle { font_family: "Bebas Neue".into(), ..TextStyle::default() };
        let (mut system, mut state) = laid_out("Handgloves", style);
        let fallback_width = state.text_boxes[&TextBoxId(1)].bounds.width;

        let bytes = std::fs::read("../../packages/editor/public/fonts/BebasNeue-Regular.ttf")
            .expect("the fetched faces live in the editor package's public dir");
        assert_eq!(system.register_font(bytes), vec!["Bebas Neue".to_string()]);

        state.text_boxes.get_mut(&TextBoxId(1)).unwrap().needs_layout = true;
        system.layout(&mut state);

        // Bebas Neue is a condensed display face; the same string in it is
        // markedly narrower than in the sans-serif fallback. If the shaped runs
        // came out of a stale cache, this width does not move at all.
        let real_width = state.text_boxes[&TextBoxId(1)].bounds.width;
        assert!(
            real_width < fallback_width * 0.95,
            "still drawing the fallback: {real_width} vs {fallback_width}"
        );
    }

    #[test]
    fn registering_a_face_reports_the_families_it_brought() {
        let mut system = TextSystem::new();
        assert!(!system.has_family("Bebas Neue"));
        let bytes = std::fs::read("../../packages/editor/public/fonts/BebasNeue-Regular.ttf")
            .expect("the fetched faces live in the editor package's public dir");
        let families = system.register_font(bytes);
        assert!(families.iter().any(|f| f == "Bebas Neue"), "got {families:?}");
        assert!(system.has_family("Bebas Neue"));
    }
}

#[cfg(test)]
mod report {
    use super::*;
    use pp_core::print::{TextBox, TextStyle};

    /// Not an assertion - prints the measured footprints so they can be eyeballed
    /// against what the browser rasterizer produced for the same strings.
    #[test]
    fn print_measurements() {
        let mut state = pp_core::State::default();
        let samples = [
            ("Hello", 12.0),
            ("Hello, world!", 12.0),
            ("Hello", 24.0),
            ("Fold here\nCut along the line", 12.0),
        ];
        for (i, (content, size_pt)) in samples.iter().enumerate() {
            let mut b = TextBox::new([0.0, 0.0]);
            b.content = content.to_string();
            b.style = TextStyle { size_pt: *size_pt, ..TextStyle::default() };
            state.text_boxes.insert(TextBoxId(i as u64 + 1), b);
        }
        let mut system = TextSystem::new();
        system.layout(&mut state);
        for (i, (content, size_pt)) in samples.iter().enumerate() {
            let r = state.text_boxes[&TextBoxId(i as u64 + 1)].bounds;
            println!("{size_pt:>4}pt {:>32?} -> {:.4} x {:.4} cm", content, r.width, r.height);
        }
    }
}
