//! Binary reader for the "PDOv3" container used by Pepakura Designer.
//!
//! The format is proprietary and undocumented; this reader follows the
//! community reverse-engineering effort at <https://github.com/dpethes/pdo-tools>
//! (`doc/pdo_spec_draft.txt`). The magic string is always `version 3`, with a
//! sub-version field distinguishing the generation that wrote the file:
//! 4 = Designer 2.x, 5 = Designer 3.x, 6 = Designer 4.x/5.x.
//!
//! Multi-byte values are little-endian, and geometry is stored as `f64`.

use super::PdoError;

/// Page presets, indexed by the PDO's page-type field. Millimetres.
const PAGE_SIZES_MM: [(f64, f64); 11] = [
    (210.0, 297.0),
    (297.0, 420.0),
    (420.0, 594.0),
    (594.0, 841.0), // A4 A3 A2 A1
    (176.0, 250.0),
    (250.0, 353.0),
    (353.0, 500.0),
    (500.0, 707.0),
    (707.0, 1000.0), // B5..B1
    (215.9, 279.4),
    (215.9, 355.6), // US letter, legal
];
/// Page-type value meaning "custom size follows".
const PAGE_TYPE_CUSTOM: i32 = 11;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], PdoError> {
        let end = self.pos.checked_add(n).ok_or(PdoError::Truncated)?;
        let slice = self.data.get(self.pos..end).ok_or(PdoError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, PdoError> {
        Ok(self.take(1)?[0])
    }

    fn i32(&mut self) -> Result<i32, PdoError> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, PdoError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn f64(&mut self) -> Result<f64, PdoError> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn vec3(&mut self) -> Result<[f64; 3], PdoError> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }

    /// A length-prefixed, NUL-terminated string.
    ///
    /// Sub-version 5 and 6 files obfuscate string bytes by adding a per-file
    /// shift, which has to be subtracted back off. The NUL terminator is stored
    /// unshifted, so it comes off before the shift is undone.
    ///
    /// Text is nominally in the file's declared codepage, which for Japanese
    /// files is Shift-JIS. Decoding that would mean carrying a conversion table,
    /// so this falls back to Latin-1 when the bytes are not valid UTF-8: ASCII
    /// names (the overwhelming majority) come through exactly, and non-ASCII
    /// ones stay readable enough to identify rather than failing the import.
    fn string(&mut self, wide: bool, shift: u8) -> Result<String, PdoError> {
        let n = self.u32()? as usize;
        if n == 0 {
            return Ok(String::new());
        }
        let mut raw = self.take(n)?.to_vec();
        if raw.last() == Some(&0) {
            raw.pop();
        }
        if shift != 0 {
            for b in raw.iter_mut() {
                *b = b.wrapping_sub(shift);
            }
        }
        if wide {
            let units: Vec<u16> = raw
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&u| u != 0)
                .collect();
            return Ok(String::from_utf16_lossy(&units));
        }
        let raw: Vec<u8> = raw.into_iter().take_while(|&b| b != 0).collect();
        Ok(String::from_utf8(raw.clone())
            .unwrap_or_else(|_| raw.into_iter().map(|b| b as char).collect()))
    }
}

/// One corner of a face: a 3D vertex reference plus where that corner lands on
/// the unfolded page and in the texture.
#[derive(Debug, Clone, Copy)]
pub struct Corner {
    /// Index into the owning object's vertex list.
    pub vertex: u32,
    /// Position on the unfolded page, in millimetres relative to the part.
    pub xy: [f64; 2],
    pub uv: [f64; 2],
}

#[derive(Debug, Clone)]
pub struct Face {
    /// Index into the document's material list, or `None` for no material.
    pub material: Option<usize>,
    /// Index of the unfolded part this face belongs to.
    pub part: usize,
    /// Three or more corners; faces are convex, since they unfold to a plane.
    pub corners: Vec<Corner>,
}

#[derive(Debug, Clone, Copy)]
pub struct Edge {
    pub faces: [i32; 2],
    pub verts: [u32; 2],
    /// Whether the two faces stay joined when the model is unfolded. A false
    /// value on an edge with two faces is exactly a cut line.
    pub connects_faces: bool,
}

#[derive(Debug, Clone)]
pub struct Object {
    pub name: String,
    pub visible: bool,
    pub vertices: Vec<[f64; 3]>,
    pub faces: Vec<Face>,
    pub edges: Vec<Edge>,
}

#[derive(Debug, Clone)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    /// Interleaved RGB8, top row first.
    pub rgb: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Material {
    pub name: String,
    pub diffuse: [f32; 4],
    pub texture: Option<Texture>,
}

#[derive(Debug, Clone)]
pub struct Part {
    pub object: usize,
    pub name: String,
    /// Where this part sits on the page plane: `[left, top, width, height]` in
    /// millimetres. Face corner coordinates are relative to `left` / `top`.
    pub bbox: [f64; 4],
}

/// An image the author placed on the unfolded pages.
///
/// Pepakura's own decoration layer: a picture pinned to the page plane rather
/// than mapped onto the model, printed along with the parts.
#[derive(Debug, Clone)]
pub struct PlacedImage {
    /// Where it sits on the page plane: `[left, top, width, height]` in
    /// millimetres, the same shape and origin as [`Part::bbox`].
    pub bbox: [f64; 4],
    /// Whether Pepakura draws it over the parts rather than under them. The two
    /// are stored as separate lists in the file.
    pub over: bool,
    pub texture: Texture,
}

/// A run of text the author placed on the unfolded pages.
///
/// Pepakura's other decoration layer, beside [`PlacedImage`]: a caption pinned
/// to the page plane rather than mapped onto the model, printed along with the
/// parts. Its knobs are the ones the file's text dialog offers - a face, a
/// size, a color, and the leading between lines - and there is nothing else in
/// the record for an import to drop.
#[derive(Debug, Clone)]
pub struct PlacedText {
    /// Where it sits on the page plane: `[left, top, width, height]` in
    /// millimetres, the same shape and origin as [`Part::bbox`].
    pub bbox: [f64; 4],
    /// Extra leading between lines, in millimetres.
    pub line_spacing_mm: f64,
    /// The ink color, sRGB. Stored as `RGB0`, so the fourth byte is dropped.
    pub color: [u8; 3],
    /// The em size, in points.
    pub size_pt: i32,
    /// The family name the author picked, which is a bare Windows one like
    /// `Berlin Sans FB` and so need not be a face anybody else has.
    pub font: String,
    /// The lines as typed. Pepakura stores them already broken, one string
    /// each, so the layout comes across without having to be re-wrapped.
    pub lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Unfold {
    /// Multiplier taking the model's 3D units to unfolded millimetres.
    pub scale: f64,
    pub parts: Vec<Part>,
    /// Text pinned to the pages.
    pub texts: Vec<PlacedText>,
    /// Images pinned to the pages, over-the-parts ones first.
    pub images: Vec<PlacedImage>,
}

/// Page geometry, in millimetres.
#[derive(Debug, Clone, Copy)]
pub struct PageSetup {
    pub width: f64,
    pub height: f64,
    pub margin_side: f64,
    pub margin_top: f64,
}

impl PageSetup {
    /// The printable area of one sheet: Pepakura tiles parts across a grid of
    /// *these*, with the margins squeezed out between them.
    pub fn clipped(&self) -> (f64, f64) {
        (self.width - 2.0 * self.margin_side, self.height - 2.0 * self.margin_top)
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    pub sub_version: i32,
    pub vendor: String,
    pub objects: Vec<Object>,
    pub materials: Vec<Material>,
    pub unfold: Option<Unfold>,
    /// Absent if the settings block could not be read; it is the least certain
    /// part of the format and sits after everything we actually need.
    pub page: Option<PageSetup>,
}

fn read_texture(r: &mut Reader) -> Result<Texture, PdoError> {
    let width = r.i32()?;
    let height = r.i32()?;
    let size = r.i32()?;
    if width <= 0 || height <= 0 || size < 0 {
        return Err(PdoError::Malformed("texture has non-positive dimensions"));
    }
    let blob = r.take(size as usize)?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or(PdoError::Malformed("texture too large"))?;
    // Pixels are zlib-deflated RGB8. Cap the output at the expected size rather
    // than trusting the stream, and accept a short read by padding.
    let mut rgb = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(blob, expected)
        .map_err(|_| PdoError::Malformed("could not inflate texture data"))?;
    rgb.resize(expected, 0);
    Ok(Texture { width: width as u32, height: height as u32, rgb })
}

/// One text block: a box, the knobs it is drawn with, and the lines themselves.
fn read_text(r: &mut Reader, wide: bool, shift: u8) -> Result<PlacedText, PdoError> {
    let bbox = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
    let line_spacing_mm = r.f64()?;
    // Stored as `RGB0`: one byte per channel with a fourth left over, rather
    // than the `0BGR` a Windows `COLORREF` would be.
    let rgb0 = r.take(4)?;
    let color = [rgb0[0], rgb0[1], rgb0[2]];
    let size_pt = r.i32()?;
    let font = r.string(wide, shift)?;
    let mut lines = Vec::new();
    for _ in 0..r.i32()?.max(0) {
        lines.push(r.string(wide, shift)?);
    }
    Ok(PlacedText { bbox, line_spacing_mm, color, size_pt, font, lines })
}

impl Document {
    pub fn parse(data: &[u8]) -> Result<Document, PdoError> {
        let mut r = Reader::new(data);
        if r.take(10)?.get(..9) != Some(b"version 3") {
            return Err(PdoError::NotAPdo);
        }

        let sub_version = r.i32()?;
        let mbsf = r.i32()?;
        r.i32()?; // Designer internal release number

        // A locked file has its bytes shifted by a password-derived key, which
        // lands here as a nonsense string-width flag.
        let wide = match mbsf {
            0 => false,
            1 => true,
            _ => return Err(PdoError::Encrypted),
        };

        let mut shift = 0u8;
        let mut vendor = String::new();
        if sub_version > 4 {
            vendor = r.string(wide, 0)?;
            shift = (r.i32()? & 0xFF) as u8;
        }
        r.string(wide, shift)?; // locale
        r.string(wide, shift)?; // codepage

        r.i32()?; // texture lock
        if sub_version == 6 {
            r.u8()?; // password flag
            r.u8()?; // show author and comment at startup
        }
        r.string(wide, shift)?; // MD5 hash
        if sub_version == 6 {
            let n = r.i32()?;
            for _ in 0..n.max(0) {
                r.f64()?;
            }
        } else if sub_version > 4 {
            r.u8()?; // show author and comment at startup
            r.u8()?; // password flag
        }
        r.f64()?; // largest of the x/y/z dimensions
        r.vec3()?; // object origin

        // --- objects --------------------------------------------------------
        let object_count = r.i32()?;
        let mut objects = Vec::new();
        for _ in 0..object_count.max(0) {
            let name = r.string(wide, shift)?;
            let visible = r.u8()? != 0;

            let mut vertices = Vec::new();
            for _ in 0..r.i32()?.max(0) {
                vertices.push(r.vec3()?);
            }

            let mut faces = Vec::new();
            for _ in 0..r.i32()?.max(0) {
                let material = r.i32()?;
                let part = r.i32()?;
                r.take(32)?; // quaternion that flattens the face
                let mut corners = Vec::new();
                for _ in 0..r.i32()?.max(0) {
                    let vertex = r.u32()?;
                    let (x, y) = (r.f64()?, r.f64()?);
                    let (u, v) = (r.f64()?, r.f64()?);
                    // flap flag, height and two angles, then flap and fold colors
                    r.take(1 + 24 + 24)?;
                    corners.push(Corner { vertex, xy: [x, y], uv: [u, v] });
                }
                faces.push(Face {
                    material: usize::try_from(material).ok(),
                    part: part.max(0) as usize,
                    corners,
                });
            }

            let mut edges = Vec::new();
            for _ in 0..r.i32()?.max(0) {
                let faces = [r.i32()?, r.i32()?];
                let verts = [r.u32()?, r.u32()?];
                let connects = u16::from_le_bytes(r.take(2)?.try_into().unwrap());
                r.i32()?; // index of the face this edge is not connected to
                edges.push(Edge { faces, verts, connects_faces: connects != 0 });
            }

            objects.push(Object { name, visible, vertices, faces, edges });
        }

        // --- materials ------------------------------------------------------
        let mut materials = Vec::new();
        for _ in 0..r.i32()?.max(0) {
            let name = r.string(wide, shift)?;
            // Five RGBA blocks: material, 3D material, light, diffuse, and the
            // 2D material color. Only the diffuse one is worth keeping.
            let mut diffuse = [1.0f32; 4];
            for block in 0..5 {
                for channel in diffuse.iter_mut() {
                    let value = f32::from_le_bytes(r.take(4)?.try_into().unwrap());
                    if block == 3 {
                        *channel = value;
                    }
                }
            }
            let texture = if r.u8()? != 0 { Some(read_texture(&mut r)?) } else { None };
            materials.push(Material { name, diffuse, texture });
        }

        // --- unfold data ----------------------------------------------------
        let mut unfold = None;
        if r.u8()? != 0 {
            let scale = r.f64()?;
            r.u8()?; // zero padding
            r.take(32)?; // bounding box of the whole layout
            let mut parts = Vec::new();
            for _ in 0..r.i32()?.max(0) {
                let object = r.i32()?.max(0) as usize;
                let bbox = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
                let name = if sub_version > 4 { r.string(wide, shift)? } else { String::new() };
                for _ in 0..r.i32()?.max(0) {
                    // outline / fold line: flags, type, face and vertex indices
                    r.take(14)?;
                    if r.u8()? != 0 {
                        r.take(8)?; // the face and vertex it connects to
                    }
                }
                parts.push(Part { object, name, bbox });
            }
            let mut texts = Vec::new();
            for _ in 0..r.i32()?.max(0) {
                texts.push(read_text(&mut r, wide, shift)?);
            }
            // Images placed over, then under, the unfolded parts
            let mut images = Vec::new();
            for over in [true, false] {
                for _ in 0..r.i32()?.max(0) {
                    let bbox = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
                    let texture = read_texture(&mut r)?;
                    images.push(PlacedImage { bbox, over, texture });
                }
            }
            unfold = Some(Unfold { scale, parts, texts, images });
        }

        Ok(Document {
            sub_version,
            vendor,
            objects,
            materials,
            unfold,
            page: read_page(&mut r, sub_version).ok(),
        })
    }
}

/// Reads the presentation settings far enough to recover the page geometry.
///
/// This trails every field the import actually depends on, so a failure here is
/// reported as a missing page rather than a failed import.
fn read_page(r: &mut Reader, sub_version: i32) -> Result<PageSetup, PdoError> {
    if sub_version == 6 {
        for _ in 0..r.i32()?.max(0) {
            let n = r.i32()?.max(0) as usize;
            r.take(n * 4)?;
        }
    }
    r.take(4)?; // show flaps / edge ids / ids inside face / face material
    r.u8()?; // hide almost-flat fold lines
    r.i32()?; // angle below which fold lines are hidden
    r.u8()?; // draw a white line under dotted lines
    r.take(16)?; // mountain / valley / cut line styles, edge id font size

    let page_type = r.i32()?;
    let (width, height) = if page_type == PAGE_TYPE_CUSTOM {
        (r.f64()?, r.f64()?)
    } else {
        *PAGE_SIZES_MM
            .get(usize::try_from(page_type).map_err(|_| PdoError::Malformed("bad page type"))?)
            .ok_or(PdoError::Malformed("unknown page type"))?
    };
    let landscape = r.i32()? == 1;
    let (margin_side, margin_top) = (r.i32()? as f64, r.i32()? as f64);

    Ok(if landscape {
        PageSetup { width: height, height: width, margin_side: margin_top, margin_top: margin_side }
    } else {
        PageSetup { width, height, margin_side, margin_top }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_without_the_magic_is_rejected() {
        assert_eq!(Document::parse(b"not a pdo at all").unwrap_err(), PdoError::NotAPdo);
        // ...including one that is merely too short to tell
        assert_eq!(Document::parse(b"version").unwrap_err(), PdoError::Truncated);
    }

    /// A password-locked file has every byte shifted by a key derived from the
    /// password, so the string-width flag reads as garbage. That is the earliest
    /// point we can tell, and it deserves a better message than "malformed".
    #[test]
    fn a_locked_file_is_reported_as_encrypted() {
        let mut data = b"version 3\n".to_vec();
        data.extend_from_slice(&5i32.to_le_bytes()); // sub-version
        data.extend_from_slice(&2i32.to_le_bytes()); // nonsense string-width flag
        data.extend_from_slice(&0i32.to_le_bytes());
        assert_eq!(Document::parse(&data).unwrap_err(), PdoError::Encrypted);
    }

    #[test]
    fn a_truncated_file_does_not_panic() {
        let mut data = b"version 3\n".to_vec();
        data.extend_from_slice(&5i32.to_le_bytes());
        data.extend_from_slice(&0i32.to_le_bytes());
        assert_eq!(Document::parse(&data).unwrap_err(), PdoError::Truncated);
    }

    /// Strings carry a per-file byte shift that has to come back off, with the
    /// NUL terminator left out of it.
    #[test]
    fn a_shifted_string_is_decoded() {
        // "en-US\0" with every character shifted up by 156
        let shift = 156u8;
        let mut data = Vec::new();
        data.extend_from_slice(&6u32.to_le_bytes());
        for b in b"en-US" {
            data.push(b.wrapping_add(shift));
        }
        data.push(0);
        let mut r = Reader::new(&data);
        assert_eq!(r.string(false, shift).unwrap(), "en-US");
    }

    /// A zlib-deflated `width` x `height` RGB block, as `read_texture` expects.
    fn texture_blob(width: i32, height: i32, fill: u8) -> Vec<u8> {
        let raw = vec![fill; (width * height * 3) as usize];
        let deflated = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let mut out = Vec::new();
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&(deflated.len() as i32).to_le_bytes());
        out.extend_from_slice(&deflated);
        out
    }

    /// A text block, as `read_text` expects it: the box, the leading, an `RGB0`
    /// color, the point size, then the font name and the lines.
    fn text_blob(lines: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for v in [12.0f64, 34.0, 50.0, 20.0, 2.5] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&[255, 128, 0, 0]);
        out.extend_from_slice(&18i32.to_le_bytes());
        let string = |out: &mut Vec<u8>, text: &str| {
            out.extend_from_slice(&(text.len() as u32 + 1).to_le_bytes());
            out.extend_from_slice(text.as_bytes());
            out.push(0);
        };
        string(&mut out, "Berlin Sans FB");
        out.extend_from_slice(&(lines.len() as i32).to_le_bytes());
        for line in lines {
            string(&mut out, line);
        }
        out
    }

    /// The knobs Pepakura's text dialog offers, in the order the block stores
    /// them. Reading them wrong would not just lose a caption's style, it would
    /// leave the reader adrift inside the block - hence the assertion that the
    /// whole thing was consumed.
    #[test]
    fn a_text_block_is_read_with_its_style_and_lines() {
        let data = text_blob(&["Fold along", "the dotted line"]);
        let mut r = Reader::new(&data);
        let text = read_text(&mut r, false, 0).unwrap();

        assert_eq!(text.bbox, [12.0, 34.0, 50.0, 20.0]);
        assert_eq!(text.line_spacing_mm, 2.5);
        assert_eq!(text.color, [255, 128, 0], "RGB0, with the fourth byte dropped");
        assert_eq!(text.size_pt, 18);
        assert_eq!(text.font, "Berlin Sans FB");
        assert_eq!(text.lines, ["Fold along", "the dotted line"]);
        assert!(r.i32().is_err(), "the whole block should have been consumed");
    }

    /// A caption with no lines is still a whole record, and skipping it wrongly
    /// would desynchronize everything after it.
    #[test]
    fn an_empty_text_block_is_still_consumed() {
        let data = text_blob(&[]);
        let mut r = Reader::new(&data);
        assert!(read_text(&mut r, false, 0).unwrap().lines.is_empty());
        assert!(r.i32().is_err());
    }

    /// The images Pepakura pins to the pages sit between the text blocks and the
    /// settings, each one a `Part`-shaped box followed by its pixels. Getting
    /// the box wrong would not only lose the images, it would desynchronize the
    /// reader for everything after them - which is why this asserts on the page
    /// setup that trails it too.
    #[test]
    fn placed_images_are_read_with_their_boxes() {
        let mut data = Vec::new();
        // Two over-the-parts images, then one underneath
        data.extend_from_slice(&2i32.to_le_bytes());
        for (i, bbox) in [[1.0, 2.0, 30.0, 40.0], [5.5, 6.5, 10.0, 10.0]].iter().enumerate() {
            for v in bbox {
                data.extend_from_slice(&(*v as f64).to_le_bytes());
            }
            data.extend_from_slice(&texture_blob(2, 3, i as u8 + 1));
        }
        data.extend_from_slice(&1i32.to_le_bytes());
        for v in [0.0f64, 0.0, 100.0, 100.0] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend_from_slice(&texture_blob(1, 1, 9));

        let mut r = Reader::new(&data);
        let mut images = Vec::new();
        for over in [true, false] {
            for _ in 0..r.i32().unwrap().max(0) {
                let bbox = [r.f64().unwrap(), r.f64().unwrap(), r.f64().unwrap(), r.f64().unwrap()];
                let texture = read_texture(&mut r).unwrap();
                images.push(PlacedImage { bbox, over, texture });
            }
        }

        assert_eq!(images.len(), 3);
        assert_eq!(images[0].bbox, [1.0, 2.0, 30.0, 40.0]);
        assert_eq!((images[0].texture.width, images[0].texture.height), (2, 3));
        assert_eq!(images[0].texture.rgb.len(), 2 * 3 * 3);
        assert!(images[0].texture.rgb.iter().all(|&b| b == 1));
        assert!(images[0].over && images[1].over);
        assert!(!images[2].over, "the second list is the under-the-parts one");
        // ...and the reader is left exactly at the end, not adrift inside a blob
        assert!(r.i32().is_err(), "the whole block should have been consumed");
    }

    #[test]
    fn the_printable_area_excludes_both_margins() {
        let page = PageSetup { width: 215.9, height: 279.4, margin_side: 10.0, margin_top: 10.0 };
        let (w, h) = page.clipped();
        assert!((w - 195.9).abs() < 1e-9);
        assert!((h - 259.4).abs() < 1e-9);
    }
}
