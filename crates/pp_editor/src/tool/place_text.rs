/// Drawing out the box a new run of text will go in.
///
/// The gesture Figma's text tool uses, and it says two things at once: a drag
/// gives the text a *width*, while a click - a drag that never went anywhere -
/// asks for a box that sizes itself to whatever gets typed in. Which of the two
/// happened is decided on release, against the same travel threshold a box
/// select uses to tell a click from a drag.
///
/// Nothing is added to the document until then. There is no box yet while the
/// rectangle is still being dragged, so there is nothing to undo, to select, or
/// to send to a peer.
#[derive(Debug, Clone)]
pub struct PlaceTextTool {
    /// Where the drag started, in physical pixels. Kept alongside the world
    /// position below because the rubber band is drawn in screen space.
    pub start_pos: cgmath::Point2<f32>,
    /// Where the cursor is now, in physical pixels.
    pub end_pos: cgmath::Point2<f32>,
    /// Where the drag started on the page, in centimeters.
    pub start_world: cgmath::Point2<f32>,
    /// Centimeters of page per physical pixel, on each axis. Negative in `y`,
    /// since the page's `y` runs up and the screen's runs down.
    ///
    /// Captured when the tool is created, the way the translate tool captures
    /// its own pixel-to-world scale: the release handler is dispatched before
    /// any viewport and has no camera to ask, and a box should anyway come out
    /// the size it was drawn even if the view moves mid-gesture.
    pub cm_per_px: cgmath::Vector2<f32>,
    /// Indicates the tool's state has changed
    pub is_dirty: bool,
}

impl PlaceTextTool {
    pub fn update(&mut self, pos: cgmath::Point2<f32>) {
        self.end_pos = pos;
        self.is_dirty = true;
    }

    /// The rectangle drawn so far, in page centimeters, as its top-left corner
    /// and its width.
    ///
    /// The height is not among them on purpose: a text box always grows to fit
    /// its own lines, so the only thing a drag can usefully fix is how wide the
    /// text gets before it wraps.
    pub fn drawn(&self) -> (cgmath::Point2<f32>, f32) {
        let delta = self.end_pos - self.start_pos;
        let end_world = self.start_world
            + cgmath::Vector2::new(delta.x * self.cm_per_px.x, delta.y * self.cm_per_px.y);
        let top_left = cgmath::Point2::new(
            self.start_world.x.min(end_world.x),
            self.start_world.y.max(end_world.y),
        );
        (top_left, (end_world.x - self.start_world.x).abs())
    }
}
