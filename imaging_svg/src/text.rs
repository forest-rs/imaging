// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::{
    GlyphText, TextDirection,
    kurbo::{Affine, BezPath, Point, Vec2},
    record::GlyphRun,
};
use skrifa::{
    DrawMemory, Font, GlyphId, PathSink, ScalerFont, font::NormalizedCoord, raw::TableProvider,
};
use xmlwriter::XmlWriter;

/// Keep the producer's logical string, even when one glyph covers several characters.
pub(super) fn label(xml: &mut XmlWriter, source: &GlyphText) -> Result<(), &'static str> {
    let text = source.text();
    if text.is_empty() {
        return Ok(());
    }
    // xmlwriter escapes attribute quotes only. Character references also
    // keep XML parsers from normalizing tabs and line endings to spaces.
    let mut label = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => label.push_str("&amp;"),
            '<' => label.push_str("&lt;"),
            '"' => label.push_str("&quot;"),
            '\t' => label.push_str("&#9;"),
            '\n' => label.push_str("&#10;"),
            '\r' => label.push_str("&#13;"),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
                return Err("glyph source text containing characters forbidden by XML 1.0");
            }
            _ => label.push(ch),
        }
    }
    xml.write_attribute("aria-label", &label);
    let direction = match source.direction() {
        TextDirection::LeftToRight => "ltr",
        TextDirection::RightToLeft => "rtl",
    };
    xml.write_attribute("direction", direction);
    Ok(())
}

/// Bake glyph placement into a single path. The SVG element carries the run transform.
pub(super) fn outlines(run: &GlyphRun) -> Result<BezPath, &'static str> {
    let mut path = BezPath::new();
    if run.glyphs.is_empty() {
        return Ok(path);
    }
    if run.font_embolden != Vec2::ZERO {
        return Err("synthetic glyph emboldening");
    }

    let (data, _) = run.font.data.clone().into_raw_parts();
    let mut font = Font::new(data, run.font.index).ok_or("invalid font or face index")?;
    if !run.normalized_coords.is_empty() {
        font = font
            .instance_builder()
            .normalized_coords(
                run.normalized_coords
                    .iter()
                    .copied()
                    .map(NormalizedCoord::from_bits),
            )
            .build();
    }
    // SVG has no fixed device grid for hinting. Preserve baseline snapping at export size.
    let scaler = ScalerFont::unhinted(font, Some(run.font_size));
    let colors = scaler.font().color_glyphs();
    let bitmaps = scaler.font().bitmap_strikes();
    let svg = scaler.font().tables().svg().ok();
    let borrowed = run.as_ref();
    let local = run.glyph_transform.unwrap_or(Affine::IDENTITY) * Affine::FLIP_Y;
    for glyph in &run.glyphs {
        let id = GlyphId::new(glyph.id);
        if colors.get(id).is_some()
            || svg
                .as_ref()
                .is_some_and(|table| table.glyph_data(id).is_some())
        {
            return Err("color or SVG glyph");
        }
        if bitmaps.select_bitmap(id, Some(run.font_size)).is_some() {
            return Err("bitmap glyph");
        }
        let offset = (f64::from(glyph.x), f64::from(borrowed.baseline_y(glyph.y)));
        let mut pen = Pen {
            path: &mut path,
            transform: Affine::translate(offset) * local,
        };
        scaler
            .outline(id)
            .ok_or("missing glyph outline")?
            .draw(DrawMemory::Scratch, &mut pen)
            .map_err(|_| "invalid glyph outline")?;
    }
    Ok(path)
}

struct Pen<'a> {
    path: &'a mut BezPath,
    transform: Affine,
}

impl Pen<'_> {
    fn point(&self, x: f32, y: f32) -> Point {
        self.transform * Point::new(f64::from(x), f64::from(y))
    }
}

impl PathSink for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.point(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.point(x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.path.quad_to(self.point(cx, cy), self.point(x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.path
            .curve_to(self.point(cx0, cy0), self.point(cx1, cy1), self.point(x, y));
    }

    fn close(&mut self) {
        self.path.close_path();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::{
        GlyphPixelSnap, TextCluster,
        kurbo::Shape as _,
        peniko::{Blob, FontData},
        record::Glyph,
    };

    #[test]
    fn right_to_left_label_keeps_logical_order_and_escapes_xml() {
        let text = "אב & <\"שלום\">\r\n\t";
        let source = GlyphText::new(
            text,
            TextDirection::RightToLeft,
            [TextCluster {
                bytes: u32::try_from(text.len()).unwrap(),
                glyphs: 1,
            }],
        );
        let mut xml = XmlWriter::new(xmlwriter::Options::default());
        xml.start_element("path");
        label(&mut xml, &source).unwrap();
        assert_eq!(
            xml.end_document().trim(),
            r#"<path aria-label="אב &amp; &lt;&quot;שלום&quot;>&#13;&#10;&#9;" direction="rtl"/>"#
        );
    }

    #[test]
    fn variable_face_and_snapped_run_local_placement() {
        let collection = include_bytes!("../../test_assets/fonts/NotoSans-RobotoFlex-test.ttc");
        let mut run = GlyphRun::new(FontData::new(Blob::from(collection.to_vec()), 1));
        run.glyphs.push(Glyph {
            id: 36,
            x: 0.0,
            y: 0.0,
        });
        let regular = outlines(&run).unwrap();
        assert!(regular.bounding_box().y0 < -8.0);

        // Weight is the second axis of the second face. The first face is static.
        run.normalized_coords = vec![0, 16_384];
        let bold = outlines(&run).unwrap();
        assert_ne!(regular, bold);

        run.transform = Affine::translate((30.0, 0.25));
        run.glyph_transform = Some(Affine::scale(2.0));
        run.glyphs[0].x = 4.0;
        run.glyphs[0].y = 1.5;
        run.pixel_snap = GlyphPixelSnap::Baseline;
        let expected = Affine::translate((4.0, 1.75)) * Affine::scale(2.0) * bold;
        assert_eq!(outlines(&run).unwrap(), expected);
    }

    #[test]
    fn space_is_a_valid_empty_outline() {
        let data = include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf");
        let mut run = GlyphRun::new(FontData::new(Blob::from(data.to_vec()), 0));
        run.glyphs.push(Glyph {
            id: 3,
            x: 0.0,
            y: 0.0,
        });
        assert!(outlines(&run).unwrap().is_empty());
        run.glyphs[0].id = u32::MAX;
        assert!(outlines(&run).is_err());
    }
}
