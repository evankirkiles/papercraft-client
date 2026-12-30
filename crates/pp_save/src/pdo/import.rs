//! Turns a parsed Pepakura document into editor state.
//!
//! Building [`pp_core::State`] directly, rather than going through glTF, keeps
//! the PDO's own vertex and face numbering intact all the way through, so cuts
//! and pieces can be attached by index without a lookup table.

use cgmath::{EuclideanSpace, Matrix4, Point3, Transform};
use pp_core::{
    id::FaceId,
    material::{image::Format, texture::Texture, Image, Material, Sampler},
    measures::Dimensions,
    mesh::{cut::CutUpdate, face::FaceDescriptor, Mesh},
    print::{ImageBox, PageSize, TextBox, TextStyle},
    ImageAssetId, ImageBoxId, MaterialId, State, TextBoxId,
};
use std::collections::BTreeMap;

use super::{format::Document, ImportOptions, PdoError, UpAxis};

/// Millimetres per world unit. pp_core measures the document in centimetres.
const MM_PER_UNIT: f64 = 10.0;

/// Anything the importer noticed that the caller may want to surface.
#[derive(Debug, Default, Clone)]
pub struct ImportReport {
    pub pieces_placed: usize,
    pub pieces_total: usize,
    /// Largest disagreement, in millimetres, between where Pepakura printed a
    /// piece's root face and where the reconstructed transform puts it. A tiny
    /// number here means the placement reproduces the original layout.
    pub worst_placement_error_mm: f32,
    /// Parts that hang outside the printable area of their sheet.
    pub overhanging_parts: Vec<String>,
    /// Images Pepakura had pinned to the pages, brought across as layout
    /// images. `under` counts the ones the file draws *beneath* the parts,
    /// which this editor has no layer for and so draws over them.
    pub images_placed: usize,
    pub images_under: usize,
    /// Captions Pepakura had pinned to the pages, brought across as text boxes.
    pub texts_placed: usize,
    /// Families the file asked for that this app has no face for, each named
    /// once. Their boxes are drawn in the default family instead, which is a
    /// visible change to the sheet and so worth telling the caller about.
    pub substituted_fonts: Vec<String>,
}

pub fn import(doc: &Document, opts: &ImportOptions) -> Result<(State, ImportReport), PdoError> {
    let mut state = State::default();
    let mut report = ImportReport::default();

    // A PDO's 3D units become millimetres once multiplied by the unfold scale,
    // which is what lets the model come in at the size it was meant to print.
    let unfold_scale = doc.unfold.as_ref().map(|u| u.scale).unwrap_or(MM_PER_UNIT);
    let mesh_scale = (unfold_scale / MM_PER_UNIT) as f32 * opts.scale;

    let material_ids = load_materials(doc, &mut state);
    let page = opts.page.or(doc.page);

    for (obj_index, object) in doc.objects.iter().enumerate() {
        let mut mesh = Mesh::new(if object.name.is_empty() {
            format!("obj{obj_index}")
        } else {
            object.name.clone()
        });
        mesh.scale = mesh_scale;

        let vert_ids: Vec<_> = object
            .vertices
            .iter()
            .map(|p| {
                let p = opts.up_axis.to_core(*p);
                mesh.add_vertex([p[0] as f32, p[1] as f32, p[2] as f32])
            })
            .collect();

        // Faces can be n-gons; pp_core is triangles-only, so fan-triangulate.
        // The fan's diagonals are interior to the face and never cut, so this
        // does not disturb the unfold.
        let mut root_tris: Vec<Option<FaceId>> = vec![None; object.faces.len()];
        for (face_index, face) in object.faces.iter().enumerate() {
            if face.corners.len() < 3 {
                continue;
            }
            let material = face.material.and_then(|i| material_ids.get(&i).copied());
            let corner_vert = |c: &super::format::Corner| -> Option<_> {
                vert_ids.get(c.vertex as usize).copied()
            };
            for k in 1..face.corners.len() - 1 {
                let trio = [&face.corners[0], &face.corners[k], &face.corners[k + 1]];
                let (Some(a), Some(b), Some(c)) =
                    (corner_vert(trio[0]), corner_vert(trio[1]), corner_vert(trio[2]))
                else {
                    return Err(PdoError::Malformed("face references a missing vertex"));
                };
                let uvs = [uv_of(trio[0]), uv_of(trio[1]), uv_of(trio[2])];
                // A PDO carries no vertex normals, and papercraft faces are
                // flat by construction, so shade every corner off the face.
                let no = face_normal(mesh[a].po, mesh[b].po, mesh[c].po);
                let nos = [no; 3];
                let f_id = mesh.add_face(
                    &[a, b, c],
                    &FaceDescriptor { m: material, uvs: Some(&uvs), nos: Some(&nos) },
                );
                // Remember the last triangle of the fan, which is the one whose
                // first corner is the face's own first corner - the same face
                // the unfold walker will root the piece on.
                root_tris[face_index] = Some(f_id);
            }
        }

        // Every corner above was shaded off its own triangle, which is the
        // absence of smoothing rather than a decision to shade flat - a PDO has
        // no normals to carry. Derive real ones so the 3D preview shows the
        // animal the papercraft stands for and not its facets.
        mesh.recalculate_loop_normals();

        // Cut edges: a PDO edge that joins two faces but does not keep them
        // connected in the unfold is exactly a cut.
        for edge in &object.edges {
            if edge.faces[1] < 0 || edge.connects_faces {
                continue;
            }
            let (Some(&v0), Some(&v1)) =
                (vert_ids.get(edge.verts[0] as usize), vert_ids.get(edge.verts[1] as usize))
            else {
                continue;
            };
            if let Some(e_id) = mesh.query_edge(v0, v1) {
                mesh.make_cut(e_id, CutUpdate::Nothing);
            }
        }

        // One piece per unfolded part, rooted at the part's first face.
        let mut roots: BTreeMap<usize, (FaceId, usize)> = BTreeMap::new();
        for (face_index, face) in object.faces.iter().enumerate() {
            if let Some(f_id) = root_tris[face_index] {
                roots.entry(face.part).or_insert((f_id, face_index));
            }
        }
        for (f_id, _) in roots.values() {
            // A piece whose faces form a loop cannot be unfolded; skip it
            // rather than failing the whole import.
            let _ = mesh.expand_piece(*f_id);
        }

        if let (Some(unfold), Some(page)) = (doc.unfold.as_ref(), page) {
            place_pieces(&mut mesh, object, unfold, obj_index, page, &roots, &mut report);
        }

        state.meshes.insert(mesh);
    }

    if let Some(page) = page {
        apply_page(&mut state, page);
        if let Some(unfold) = doc.unfold.as_ref() {
            place_images(&mut state, &unfold.images, page, &mut report);
            place_texts(&mut state, &unfold.texts, page, &mut report);
        }
    }
    state.fit_pages_to_pieces();

    Ok((state, report))
}

/// The unit normal of a triangle, matching how pp_core derives a face's own.
fn face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    use cgmath::{InnerSpace, Vector3};
    let (a, b, c) = (Vector3::from(a), Vector3::from(b), Vector3::from(c));
    let n = (b - a).cross(c - a);
    if n.magnitude2() > 0.0 {
        n.normalize().into()
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn uv_of(c: &super::format::Corner) -> [f32; 2] {
    // Pepakura stores V in the OBJ convention, with the origin at the bottom.
    // pp_core's is the glTF one, with the origin at the top. The two differ by
    // a whole period, which the repeating sampler absorbs, so V passes through.
    [c.uv[0] as f32, c.uv[1] as f32]
}

fn load_materials(doc: &Document, state: &mut State) -> BTreeMap<usize, MaterialId> {
    let mut ids = BTreeMap::new();
    for (i, material) in doc.materials.iter().enumerate() {
        let label =
            if material.name.is_empty() { format!("Material{i}") } else { material.name.clone() };

        let texture = match &material.texture {
            Some(tex) => {
                let image = state.images.insert(decode_texture(tex, label.clone()));
                let sampler = state.samplers.insert(Sampler::default());
                state.textures.insert(Texture { label: label.clone(), image, sampler })
            }
            None => state.defaults.texture,
        };

        let base_color_factor =
            if material.texture.is_some() { [1.0; 4] } else { material.diffuse };
        ids.insert(
            i,
            state.materials.insert(Material {
                label,
                base_color_texture: texture,
                base_color_factor,
                is_dirty: true,
            }),
        );
    }
    ids
}

/// Widens a PDO texture into the RGBA8 the renderer wants.
///
/// Pepakura stores pixels as opaque RGB, so the alpha channel is invented here
/// rather than read.
fn decode_texture(tex: &super::format::Texture, label: String) -> Image {
    let mut pixels = Vec::with_capacity(tex.rgb.len() / 3 * 4);
    for px in tex.rgb.chunks_exact(3) {
        pixels.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    Image { label, pixels, width: tex.width, height: tex.height, format: Format::R8G8B8A8 }
}

/// Brings Pepakura's page decorations across as layout images.
///
/// Their boxes are on the same page plane the parts are laid out on, so they go
/// through [`place_on_page`] exactly as a piece's corners do - which is what
/// keeps a caption sitting on the piece it labels once the layout is re-tiled
/// onto pp_core's whole-sheet grid.
///
/// Both of the file's lists are imported. The editor draws every layout image
/// over the parts, so one Pepakura had *underneath* them comes across on top;
/// [`ImportReport::images_under`] counts those, since it changes how the sheet
/// looks.
fn place_images(
    state: &mut State,
    images: &[super::format::PlacedImage],
    page: super::format::PageSetup,
    report: &mut ImportReport,
) {
    let (clipped_w, clipped_h) = page.clipped();
    if clipped_w <= 0.0 || clipped_h <= 0.0 {
        return;
    }
    for (i, placed) in images.iter().enumerate() {
        let [left, top, width, height] = placed.bbox;
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        // Identity from the pixels themselves, so re-importing the same file
        // lands on the same ids and a picture used twice is stored once.
        let asset = ImageAssetId::of(&placed.texture.rgb)
            .chain(&placed.texture.width.to_le_bytes())
            .chain(&placed.texture.height.to_le_bytes());
        let label = format!("Placed image {i}");
        state.insert_image_asset(asset, || decode_texture(&placed.texture, label));

        // Which sheet it belongs to, resolved from its top-left corner the same
        // way a part's is.
        let corner = place_on_page(left, top, cell_of(left, top, page), page);
        let size = Dimensions {
            width: (width / MM_PER_UNIT) as f32,
            height: (height / MM_PER_UNIT) as f32,
        };
        // World Y runs negative downward, so the center sits below the top edge.
        let center = [corner[0] + size.width / 2.0, corner[1] - size.height / 2.0];

        // Derived from the picture and its slot rather than drawn at random, so
        // an import is reproducible. Never zero: the select buffer reads a zero
        // id as "nothing was drawn here".
        let id = ImageBoxId(asset.chain(&(i as u64).to_le_bytes()).0 | 1);
        state.image_boxes.insert(id, ImageBox::new(asset, size, center));

        report.images_placed += 1;
        report.images_under += usize::from(!placed.over);
    }
}

/// Brings Pepakura's page captions across as text boxes.
///
/// Placement is [`place_images`]'s, since the two records carry the same box on
/// the same page plane; what differs is that a text box is anchored at its
/// top-left corner rather than centred, which is also the corner the `.pdo`
/// records - so the box goes straight through [`place_on_page`] with no
/// half-size to reconcile.
///
/// The lines are stored already broken, so they come across as typed newlines
/// in an auto-sized box: reproducing the layout the file shows, without asking
/// our shaper to re-wrap Pepakura's paragraph to a width our metrics would
/// break differently. `bounds` is seeded from the recorded box so a consumer
/// with no [`pp_text::TextSystem`] - this importer, the `.glb` writer, the
/// server - has a footprint to fit pages against; the first layout on a client
/// replaces it with the measured one.
fn place_texts(
    state: &mut State,
    texts: &[super::format::PlacedText],
    page: super::format::PageSetup,
    report: &mut ImportReport,
) {
    let (clipped_w, clipped_h) = page.clipped();
    if clipped_w <= 0.0 || clipped_h <= 0.0 {
        return;
    }
    for (i, placed) in texts.iter().enumerate() {
        let content = placed.lines.join("\n");
        // A box with nothing in it has nothing to draw and cannot be clicked to
        // find out why, so it is dropped rather than imported as a blank.
        if content.trim().is_empty() {
            continue;
        }
        let [left, top, width, height] = placed.bbox;

        let family = pp_core::print::resolve_font_family(&placed.font);
        if !placed.font.is_empty()
            && !placed.font.eq_ignore_ascii_case(family)
            && !report.substituted_fonts.iter().any(|f| f == &placed.font)
        {
            report.substituted_fonts.push(placed.font.clone());
        }

        let style = TextStyle {
            font_family: family.to_string(),
            // A file written with a nonsense size would otherwise import as an
            // invisible box; fall back to the size a new box is drawn at.
            size_pt: if placed.size_pt > 0 {
                placed.size_pt as f32
            } else {
                pp_core::print::DEFAULT_SIZE_PT
            },
            color: placed.color.map(|c| c as f32 / 255.0),
            line_spacing_cm: (placed.line_spacing_mm / MM_PER_UNIT) as f32,
            ..TextStyle::default()
        };

        let mut text_box =
            TextBox::styled(place_on_page(left, top, cell_of(left, top, page), page), style);
        text_box.content = content;
        text_box.bounds = pp_core::print::anchored(Dimensions {
            width: (width / MM_PER_UNIT) as f32,
            height: (height / MM_PER_UNIT) as f32,
        });

        // Derived from the text and its slot rather than drawn at random, so an
        // import is reproducible, and never zero so the select buffer can still
        // read a zero id as "nothing was drawn here" - both exactly as an image
        // box's id is. `ImageAssetId` only supplies the stable hash here; the
        // text has no asset of its own.
        let id = TextBoxId(
            ImageAssetId::of(text_box.content.as_bytes()).chain(&(i as u64).to_le_bytes()).0 | 1,
        );
        state.text_boxes.insert(id, text_box);
        report.texts_placed += 1;
    }
}

/// Which sheet of Pepakura's page plane a box's top-left corner falls on.
fn cell_of(left: f64, top: f64, page: super::format::PageSetup) -> (f64, f64) {
    let (clipped_w, clipped_h) = page.clipped();
    ((left / clipped_w).floor(), (top / clipped_h).floor())
}

fn apply_page(state: &mut State, page: super::format::PageSetup) {
    let cm = |mm: f64| (mm / MM_PER_UNIT) as f32;
    let dims = Dimensions { width: cm(page.width), height: cm(page.height) };
    state.printing.page_size = match (page.width, page.height) {
        (210.0, 297.0) => PageSize::A4,
        (215.9, 279.4) => PageSize::Letter,
        _ => PageSize::Custom(dims),
    };
    let margin = cgmath::Point2::new(cm(page.margin_side), cm(page.margin_top));
    state.printing.page_margin_start = margin;
    state.printing.page_margin_end = margin;
    state.printing.is_dirty = true;
}

/// Moves each piece to the spot on the page grid Pepakura printed it on.
///
/// pp_core lays a piece out itself: [`Mesh::iter_piece_faces_unfolded`] flattens
/// the piece around its root face, and the piece's transform then slides that
/// result into place. So the transform we want is whatever isometry carries
/// pp_core's flattened root face onto Pepakura's printed one - which is what
/// this measures, using pp_core's own unfold rather than a reimplementation of
/// it, so the two cannot drift apart.
fn place_pieces(
    mesh: &mut Mesh,
    object: &super::format::Object,
    unfold: &super::format::Unfold,
    obj_index: usize,
    page: super::format::PageSetup,
    roots: &BTreeMap<usize, (FaceId, usize)>,
    report: &mut ImportReport,
) {
    let (clipped_w, clipped_h) = page.clipped();
    if clipped_w <= 0.0 || clipped_h <= 0.0 {
        return;
    }
    report.pieces_total += roots.len();

    for (&part_index, &(root, face_index)) in roots {
        let Some(part) = unfold.parts.get(part_index).filter(|p| p.object == obj_index) else {
            continue;
        };
        if !mesh.pieces.contains_key(&root) {
            continue;
        }
        let face = &object.faces[face_index];

        // Pepakura assigns a part to the sheet its own top-left corner lands
        // on, flaps included, so resolve that from the whole part at once.
        let (mut min_x, mut min_y) = (f64::MAX, f64::MAX);
        let (mut max_x, mut max_y) = (f64::MIN, f64::MIN);
        for f in object.faces.iter().filter(|f| f.part == part_index) {
            for c in &f.corners {
                min_x = min_x.min(c.xy[0]);
                min_y = min_y.min(c.xy[1]);
                max_x = max_x.max(c.xy[0]);
                max_y = max_y.max(c.xy[1]);
            }
        }
        let col = ((part.bbox[0] + min_x) / clipped_w).floor();
        let row = ((part.bbox[1] + min_y) / clipped_h).floor();

        if (part.bbox[0] + max_x) - col * clipped_w > clipped_w
            || (part.bbox[1] + max_y) - row * clipped_h > clipped_h
        {
            report.overhanging_parts.push(if part.name.is_empty() {
                part_index.to_string()
            } else {
                part.name.clone()
            });
        }

        // Where pp_core's own unfold drops the root face, before placement.
        let Some(flat) = mesh.iter_piece_faces_unfolded(root).next() else { continue };
        let src: Vec<[f32; 2]> = mesh
            .iter_face_loops(flat.f)
            .map(|l| {
                let p = flat.affine.transform_point(Point3::from_vec(mesh.vert_pos(mesh[l].v)));
                [p.x, p.y]
            })
            .collect();

        // Where Pepakura printed those same three corners.
        let n = face.corners.len();
        let dst: Vec<[f32; 2]> = [0, n - 2, n - 1]
            .iter()
            .map(|&i| {
                let c = face.corners[i];
                place_on_page(part.bbox[0] + c.xy[0], part.bbox[1] + c.xy[1], (col, row), page)
            })
            .collect();

        if src.len() < 3 || dst.len() < 3 {
            continue;
        }
        let Some((linear, translation, err)) = fit_isometry_2d(&src, &dst) else { continue };
        report.pieces_placed += 1;
        report.worst_placement_error_mm =
            report.worst_placement_error_mm.max(err * MM_PER_UNIT as f32);

        if let Some(piece) = mesh.pieces.get_mut(&root) {
            piece.transform = Matrix4::new(
                linear[0][0],
                linear[1][0],
                0.0,
                0.0,
                linear[0][1],
                linear[1][1],
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                translation[0],
                translation[1],
                0.0,
                1.0,
            );
            piece.elem_dirty = true;
        }
    }
}

/// Maps a point on Pepakura's page plane (millimetres) into world space.
///
/// The two tile differently. Pepakura's plane is a grid of printable areas with
/// the margins squeezed out; pp_core's is a grid of whole sheets with margins
/// drawn inside them. So the point is re-seated within its own sheet rather
/// than merely scaled. World Y runs negative, since the printable quadrant
/// extends right and *down* from the origin.
fn place_on_page(
    x: f64,
    y: f64,
    (col, row): (f64, f64),
    page: super::format::PageSetup,
) -> [f32; 2] {
    let (clipped_w, clipped_h) = page.clipped();
    let wx = col * page.width + page.margin_side + (x - col * clipped_w);
    let wy = row * page.height + page.margin_top + (y - row * clipped_h);
    [(wx / MM_PER_UNIT) as f32, -(wy / MM_PER_UNIT) as f32]
}

/// The 2D isometry carrying triangle `src` onto `dst`, plus its worst residual.
///
/// pp_core's unfold and Pepakura's need not agree on handedness, so a plain
/// rotation is not always enough; when the triangles wind opposite ways the fit
/// includes a reflection. Returns the linear part row-major, the translation,
/// and the largest per-corner error, which the caller can check to confirm the
/// two layouts really are congruent.
fn fit_isometry_2d(src: &[[f32; 2]], dst: &[[f32; 2]]) -> Option<([[f32; 2]; 2], [f32; 2], f32)> {
    let sub = |a: [f32; 2], b: [f32; 2]| [a[0] - b[0], a[1] - b[1]];
    let cross = |a: [f32; 2], b: [f32; 2]| a[0] * b[1] - a[1] * b[0];

    let (a, b) = (sub(src[1], src[0]), sub(src[2], src[0]));
    let (p, q) = (sub(dst[1], dst[0]), sub(dst[2], dst[0]));
    let mirror = if cross(a, b) * cross(p, q) < 0.0 { -1.0f32 } else { 1.0 };

    let am = [a[0], mirror * a[1]];
    if am[0].hypot(am[1]) < 1e-9 || p[0].hypot(p[1]) < 1e-9 {
        return None;
    }
    let theta = p[1].atan2(p[0]) - am[1].atan2(am[0]);
    let (sin, cos) = theta.sin_cos();
    // R(theta) * diag(1, mirror)
    let linear = [[cos, -sin * mirror], [sin, cos * mirror]];
    let apply = |m: [[f32; 2]; 2], t: [f32; 2], v: [f32; 2]| {
        [m[0][0] * v[0] + m[0][1] * v[1] + t[0], m[1][0] * v[0] + m[1][1] * v[1] + t[1]]
    };
    let translation = sub(dst[0], apply(linear, [0.0, 0.0], src[0]));

    let mut worst = 0.0f32;
    for (s, d) in src.iter().zip(dst) {
        let got = apply(linear, translation, *s);
        worst = worst.max((got[0] - d[0]).hypot(got[1] - d[1]));
    }
    Some((linear, translation, worst))
}

impl UpAxis {
    /// Re-orders a PDO coordinate into pp_core's Z-up space.
    fn to_core(self, p: [f64; 3]) -> [f64; 3] {
        match self {
            // Pepakura's usual convention, matching what glTF expects.
            UpAxis::Y => [p[0], -p[2], p[1]],
            UpAxis::Z => p,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Aliased: `Texture` is already the pp_core one in this module's scope.
    use crate::pdo::format::{PageSetup, PlacedImage, PlacedText, Texture as PdoTexture};

    fn page() -> PageSetup {
        PageSetup { width: 210.0, height: 297.0, margin_side: 10.0, margin_top: 10.0 }
    }

    fn placed(bbox: [f64; 4], over: bool) -> PlacedImage {
        PlacedImage { bbox, over, texture: PdoTexture { width: 1, height: 1, rgb: vec![7, 8, 9] } }
    }

    /// An image on the first sheet has to land where Pepakura printed it, in
    /// centimetres, with the page margin accounted for.
    #[test]
    fn a_placed_image_lands_on_its_sheet() {
        let mut state = State::default();
        let mut report = ImportReport::default();
        // 30 x 40 mm, its top-left 20mm right and 30mm down the printable area
        place_images(&mut state, &[placed([20.0, 30.0, 30.0, 40.0], true)], page(), &mut report);

        assert_eq!(report.images_placed, 1);
        assert_eq!(report.images_under, 0);
        let image_box = state.image_boxes.values().next().expect("a box was placed");
        // 3 x 4 cm...
        assert!((image_box.bounds.width - 3.0).abs() < 1e-5);
        assert!((image_box.bounds.height - 4.0).abs() < 1e-5);
        // ...centred a margin's width in from where the page plane puts it
        let center = image_box.center();
        assert!((center.x - (1.0 + 2.0 + 1.5)).abs() < 1e-5, "got {center:?}");
        assert!((center.y + (1.0 + 3.0 + 2.0)).abs() < 1e-5, "got {center:?}");
        // ...and the pixels came with it
        let image = state.image_for_asset(image_box.image).expect("the pixels are in the document");
        assert_eq!(image.pixels, vec![7, 8, 9, 255], "RGB widened to RGBA");
    }

    /// The same picture used twice is one image in the document, and the
    /// under-the-parts list is counted so the caller can warn about it.
    #[test]
    fn repeated_images_share_one_asset() {
        let mut state = State::default();
        let images_before = state.images.len();
        let mut report = ImportReport::default();
        place_images(
            &mut state,
            &[placed([0.0, 0.0, 10.0, 10.0], true), placed([50.0, 50.0, 10.0, 10.0], false)],
            page(),
            &mut report,
        );

        assert_eq!(state.image_boxes.len(), 2, "two placements");
        assert_eq!(state.images.len(), images_before + 1, "sharing one picture");
        assert_eq!(report.images_under, 1);
    }

    /// A degenerate box would import as an invisible, unclickable box.
    #[test]
    fn a_zero_sized_image_is_skipped() {
        let mut state = State::default();
        let mut report = ImportReport::default();
        place_images(&mut state, &[placed([0.0, 0.0, 0.0, 20.0], true)], page(), &mut report);
        assert!(state.image_boxes.is_empty());
        assert_eq!(report.images_placed, 0);
    }

    fn caption(font: &str, lines: &[&str]) -> PlacedText {
        PlacedText {
            // 50 x 20 mm, its top-left 20mm right and 30mm down the printable area
            bbox: [20.0, 30.0, 50.0, 20.0],
            line_spacing_mm: 2.5,
            color: [255, 128, 0],
            size_pt: 18,
            font: font.to_string(),
            lines: lines.iter().map(|l| l.to_string()).collect(),
        }
    }

    fn placed_text(text: PlacedText) -> (State, ImportReport) {
        let mut state = State::default();
        let mut report = ImportReport::default();
        place_texts(&mut state, &[text], page(), &mut report);
        (state, report)
    }

    /// A caption has to land where Pepakura printed it, in the style it was
    /// printed in - and its lines have to stay the lines the author typed.
    #[test]
    fn a_placed_text_lands_on_its_sheet() {
        let (state, report) = placed_text(caption("Lora", &["Fold along", "the dotted line"]));

        assert_eq!(report.texts_placed, 1);
        assert!(report.substituted_fonts.is_empty(), "we ship Lora");
        let text_box = state.text_boxes.values().next().expect("a box was placed");
        assert_eq!(text_box.content, "Fold along\nthe dotted line");
        assert_eq!(text_box.style.font_family, "Lora");
        assert_eq!(text_box.style.size_pt, 18.0);
        assert_eq!(text_box.style.color, [1.0, 128.0 / 255.0, 0.0]);
        assert!((text_box.style.line_spacing_cm - 0.25).abs() < 1e-6, "2.5mm of leading");
        // Stored lines, so nothing is re-wrapped to a width our metrics would
        // break somewhere else.
        assert_eq!(text_box.style.wrap_width_cm, None);

        // The transform names the box's top-left corner: a margin in from where
        // the page plane puts it, with world Y running negative downward.
        let corner = text_box.transform.transform_point(Point3::new(0.0, 0.0, 0.0));
        assert!((corner.x - 3.0).abs() < 1e-5, "got {corner:?}");
        assert!((corner.y + 4.0).abs() < 1e-5, "got {corner:?}");
        // ...and the recorded box seeds the footprint, so a consumer with no
        // shaper still has something to fit pages against.
        assert!((text_box.bounds.width - 5.0).abs() < 1e-5);
        assert!((text_box.bounds.height - 2.0).abs() < 1e-5);
        assert_eq!(text_box.bounds.x, 0.0, "anchored at its top-left");
        assert!(text_box.needs_layout, "the client measures it for itself");
    }

    /// A `.pdo` names whatever font its author had installed. We cannot fetch a
    /// Windows face, so the box is stored in the family it will actually be
    /// drawn in, and the substitution is reported.
    #[test]
    fn an_unavailable_font_falls_back_to_the_default() {
        let (state, report) = placed_text(caption("Berlin Sans FB", &["Tab A"]));

        let text_box = state.text_boxes.values().next().expect("a box was placed");
        assert_eq!(text_box.style.font_family, pp_core::print::DEFAULT_FONT_FAMILY);
        assert_eq!(report.substituted_fonts, ["Berlin Sans FB"]);
    }

    /// An empty caption would import as a box with nothing to draw and nothing
    /// to click, which is worse than not importing it at all.
    #[test]
    fn a_text_with_no_words_is_skipped() {
        let (state, report) = placed_text(caption("Inter", &["", "   "]));
        assert!(state.text_boxes.is_empty());
        assert_eq!(report.texts_placed, 0);
    }

    const LETTER: super::super::format::PageSetup = super::super::format::PageSetup {
        width: 215.9,
        height: 279.4,
        margin_side: 10.0,
        margin_top: 10.0,
    };

    fn apply(m: [[f32; 2]; 2], t: [f32; 2], v: [f32; 2]) -> [f32; 2] {
        [m[0][0] * v[0] + m[0][1] * v[1] + t[0], m[1][0] * v[0] + m[1][1] * v[1] + t[1]]
    }

    /// The common case: pp_core's unfold and Pepakura's agree on handedness,
    /// so the piece just needs rotating and sliding into place.
    #[test]
    fn a_rotated_triangle_is_matched_exactly() {
        let src = [[0.0, 0.0], [2.0, 0.0], [0.0, 1.0]];
        // Rotated a quarter turn, then moved
        let dst = [[5.0, 5.0], [5.0, 7.0], [4.0, 5.0]];
        let (linear, t, err) = fit_isometry_2d(&src, &dst).unwrap();
        assert!(err < 1e-5, "residual {err}");
        for (s, d) in src.iter().zip(&dst) {
            let got = apply(linear, t, *s);
            assert!((got[0] - d[0]).abs() < 1e-5 && (got[1] - d[1]).abs() < 1e-5);
        }
    }

    /// When the two unfolders wind a face opposite ways, a rotation alone can
    /// never line them up - the fit has to reflect as well.
    #[test]
    fn an_opposite_winding_is_matched_by_reflecting() {
        let src = [[0.0, 0.0], [2.0, 0.0], [0.0, 1.0]];
        let dst = [[0.0, 0.0], [2.0, 0.0], [0.0, -1.0]];
        let (linear, t, err) = fit_isometry_2d(&src, &dst).unwrap();
        assert!(err < 1e-5, "residual {err}");
        // A reflection, so the linear part flips orientation
        let det = linear[0][0] * linear[1][1] - linear[0][1] * linear[1][0];
        assert!(det < 0.0, "expected a reflection, got det {det}");
        assert!((apply(linear, t, src[2])[1] - dst[2][1]).abs() < 1e-5);
    }

    #[test]
    fn a_degenerate_triangle_has_no_placement() {
        let src = [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
        let dst = [[1.0, 1.0], [2.0, 2.0], [3.0, 3.0]];
        assert!(fit_isometry_2d(&src, &dst).is_none());
    }

    /// On the first sheet the mapping is just the margin offset, in cm, with Y
    /// flipped into the printable quadrant.
    #[test]
    fn the_first_sheet_is_offset_by_its_margin() {
        let p = place_on_page(0.0, 0.0, (0.0, 0.0), LETTER);
        assert!((p[0] - 1.0).abs() < 1e-5, "{p:?}");
        assert!((p[1] + 1.0).abs() < 1e-5, "{p:?}");
    }

    /// The important one: Pepakura's plane packs printable areas edge to edge,
    /// while pp_core's packs whole sheets, so later sheets are *not* a simple
    /// scaling of the original coordinates - each gains a margin's worth of gap.
    #[test]
    fn later_sheets_gain_the_margins_pepakura_squeezed_out() {
        let (cw, ch) = LETTER.clipped();
        // The first point of the second column / second row.
        let p = place_on_page(cw, ch, (1.0, 1.0), LETTER);
        let expect_x = ((LETTER.width + LETTER.margin_side) / 10.0) as f32;
        let expect_y = (-(LETTER.height + LETTER.margin_top) / 10.0) as f32;
        assert!((p[0] - expect_x).abs() < 1e-4, "{p:?} vs {expect_x}");
        assert!((p[1] - expect_y).abs() < 1e-4, "{p:?} vs {expect_y}");

        // ...and it lands inside the second sheet, not on the seam.
        assert!(p[0] > (LETTER.width / 10.0) as f32);
    }

    /// Every point of a sheet stays within that sheet's printable area.
    #[test]
    fn a_full_sheet_stays_inside_its_margins() {
        let (cw, ch) = LETTER.clipped();
        for (col, row) in [(0.0, 0.0), (2.0, 1.0)] {
            for (fx, fy) in [(0.0, 0.0), (1.0, 1.0), (0.5, 0.5)] {
                let p = place_on_page(col * cw + fx * cw, row * ch + fy * ch, (col, row), LETTER);
                let (x, y) = (p[0] as f64 * 10.0, -p[1] as f64 * 10.0);
                let lx = x - col * LETTER.width;
                let ly = y - row * LETTER.height;
                assert!(lx >= LETTER.margin_side - 1e-2, "{lx}");
                assert!(lx <= LETTER.width - LETTER.margin_side + 1e-2, "{lx}");
                assert!(ly >= LETTER.margin_top - 1e-2, "{ly}");
                assert!(ly <= LETTER.height - LETTER.margin_top + 1e-2, "{ly}");
            }
        }
    }

    #[test]
    fn the_up_axis_moves_pepakuras_y_up_into_pp_cores_z_up() {
        assert_eq!(UpAxis::Y.to_core([1.0, 2.0, 3.0]), [1.0, -3.0, 2.0]);
        assert_eq!(UpAxis::Z.to_core([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
    }
}
