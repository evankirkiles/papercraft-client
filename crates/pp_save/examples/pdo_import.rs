//! Converts a Pepakura `.pdo` into a papercraft `.glb`.
//!
//!     cargo run --example pdo_import -p pp_save -- model.pdo [-o out.glb]
//!
//! `--verify` re-reads the result and checks every unfolded vertex against the
//! page position Pepakura recorded for it.

use cgmath::{EuclideanSpace, Point3, Transform};
use pp_save::{
    pdo::{self, ImportOptions, PageSetup},
    save::Saveable,
};
use std::{fs, path::PathBuf};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut input = None;
    let mut output = None;
    let mut page: Option<PageSetup> = None;
    let mut verify = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-o" | "--output" => output = args.next().map(PathBuf::from),
            "--verify" => verify = true,
            "--page-size" => {
                let spec = args.next().unwrap_or_default();
                let (width, height) = match spec.as_str() {
                    "a4" => (210.0, 297.0),
                    "letter" => (215.9, 279.4),
                    "legal" => (215.9, 355.6),
                    other => {
                        let (w, h) = other.split_once('x').unwrap_or(("210", "297"));
                        (w.parse()?, h.parse()?)
                    }
                };
                page = Some(PageSetup { width, height, margin_side: 10.0, margin_top: 10.0 });
            }
            "--margin" => {
                let mm: f64 = args.next().unwrap_or_default().parse()?;
                let base = page.unwrap_or(PageSetup {
                    width: 210.0,
                    height: 297.0,
                    margin_side: mm,
                    margin_top: mm,
                });
                page = Some(PageSetup { margin_side: mm, margin_top: mm, ..base });
            }
            _ => input = Some(PathBuf::from(arg)),
        }
    }

    let input = input.expect("usage: pdo_import <model.pdo> [-o out.glb] [--verify]");
    let bytes = fs::read(&input)?;
    let doc = pdo::Document::parse(&bytes)?;

    println!("PDO sub-version {} ({})", doc.sub_version, doc.vendor);
    for object in &doc.objects {
        println!(
            "  object {:?}: {} verts, {} faces, {} edges",
            object.name,
            object.vertices.len(),
            object.faces.len(),
            object.edges.len()
        );
    }
    if let Some(p) = page.or(doc.page) {
        println!(
            "  page {:.1} x {:.1} mm, margins {:.1} / {:.1} mm",
            p.width, p.height, p.margin_side, p.margin_top
        );
    }

    let opts = ImportOptions { page, ..Default::default() };
    let (state, report) = pdo::import_with(&bytes, &opts)?;
    println!(
        "  placed {}/{} pieces (worst error {:.4} mm)",
        report.pieces_placed, report.pieces_total, report.worst_placement_error_mm
    );
    if report.images_placed > 0 {
        println!("  placed {} image(s) on the pages", report.images_placed);
        if report.images_under > 0 {
            println!(
                "  note: {} of them sat *under* the parts in Pepakura; \
                 this editor draws every layout image over them",
                report.images_under
            );
        }
    }
    if report.texts_placed > 0 {
        println!("  placed {} text box(es) on the pages", report.texts_placed);
    }
    if !report.substituted_fonts.is_empty() {
        println!(
            "  note: no face for {}; drawn in {} instead",
            report.substituted_fonts.join(", "),
            pp_core::print::DEFAULT_FONT_FAMILY
        );
    }
    if !report.overhanging_parts.is_empty() {
        println!(
            "  warning: {} part(s) overhang the printable area: {}",
            report.overhanging_parts.len(),
            report.overhanging_parts.join(", ")
        );
    }
    for (_, mesh) in state.meshes.iter() {
        println!(
            "  mesh {:?}: {} verts, {} edges, {} faces, {} cuts, {} pieces, scale {}",
            mesh.label,
            mesh.verts.num_elements(),
            mesh.edges.num_elements(),
            mesh.faces.num_elements(),
            mesh.cuts.len(),
            mesh.pieces.len(),
            mesh.scale
        );
    }
    println!("  pages: {} x {}", state.printing.cols, state.printing.rows);

    if verify {
        verify_against_pdo(&state, &doc, page)?;
    }

    let out = output.unwrap_or_else(|| input.with_extension("glb"));
    let glb = state.save()?.to_binary()?;
    fs::write(&out, &glb)?;
    println!("wrote {} ({:.2} MB)", out.display(), glb.len() as f64 / 1e6);
    Ok(())
}

/// Checks every unfolded vertex against the page position the PDO recorded.
fn verify_against_pdo(
    state: &pp_core::State,
    doc: &pdo::Document,
    page: Option<PageSetup>,
) -> anyhow::Result<()> {
    let Some(page) = page.or(doc.page) else { return Ok(()) };
    let Some(unfold) = doc.unfold.as_ref() else { return Ok(()) };
    let (cw, ch) = page.clipped();

    // Every page position the PDO asks for, bucketed so we can look them up.
    let mut expected: Vec<[f64; 2]> = Vec::new();
    for object in &doc.objects {
        for face in &object.faces {
            let Some(part) = unfold.parts.get(face.part) else { continue };
            let (mut min_x, mut min_y) = (f64::MAX, f64::MAX);
            for f in object.faces.iter().filter(|f| f.part == face.part) {
                for c in &f.corners {
                    min_x = min_x.min(c.xy[0]);
                    min_y = min_y.min(c.xy[1]);
                }
            }
            let col = ((part.bbox[0] + min_x) / cw).floor();
            let row = ((part.bbox[1] + min_y) / ch).floor();
            for c in &face.corners {
                let x = part.bbox[0] + c.xy[0];
                let y = part.bbox[1] + c.xy[1];
                expected.push([
                    (col * page.width + page.margin_side + (x - col * cw)) / 10.0,
                    -(row * page.height + page.margin_top + (y - row * ch)) / 10.0,
                ]);
            }
        }
    }

    let mut got: Vec<[f64; 2]> = Vec::new();
    for (_, mesh) in state.meshes.iter() {
        for root in mesh.iter_pieces() {
            let placement = mesh.pieces.get(root).unwrap().transform;
            for item in mesh.iter_piece_faces_unfolded(*root) {
                for l in mesh.iter_face_loops(item.f) {
                    let p = (placement * item.affine)
                        .transform_point(Point3::from_vec(mesh.vert_pos(mesh[l].v)));
                    got.push([p.x as f64, p.y as f64]);
                }
            }
        }
    }

    let mut worst = 0.0f64;
    for e in &expected {
        let best = got
            .iter()
            .map(|g| ((g[0] - e[0]).powi(2) + (g[1] - e[1]).powi(2)).sqrt())
            .fold(f64::MAX, f64::min);
        worst = worst.max(best);
    }
    println!(
        "  verify: {} unfolded vertices ({} expected), worst error {:.5} mm",
        got.len(),
        expected.len(),
        worst * 10.0
    );
    anyhow::ensure!(worst * 10.0 < 0.01, "page placement does not match the PDO");
    Ok(())
}
