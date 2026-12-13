// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::{string::String, sync::Arc, vec::Vec};
use core::ops::Range;

/// Direction of a single shaped run in logical text order.
///
/// Split mixed-direction text into separate runs before painting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDirection {
    /// The first cluster starts at the beginning of the glyph slice.
    LeftToRight,
    /// The first cluster ends at the end of the glyph slice.
    RightToLeft,
}

/// One correspondence between consecutive UTF-8 bytes and consecutive glyphs.
///
/// Counts can differ, for example a ligature can combine three bytes into one
/// glyph. A control character can have zero glyphs and an inserted glyph can
/// have zero bytes. At least one count must be nonzero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextCluster {
    /// Number of bytes of logical source text.
    pub bytes: u32,
    /// Number of positioned glyphs in drawing order.
    pub glyphs: u32,
}

/// Shared source information for one positioned glyph run.
///
/// The producer supplies text in logical order and its shaping clusters.
/// Rendering still uses the supplied glyphs. Cloning this handle shares the
/// text and mapping across recordings. Use [`GlyphTextRef`] to borrow slices
/// directly. Captures preserve attached text by default. Omit sensitive text.
///
/// ```
/// use imaging::{GlyphText, TextCluster, TextDirection};
///
/// let source = GlyphText::new("ffi!", TextDirection::LeftToRight, [
///     TextCluster { bytes: 3, glyphs: 1 },
///     TextCluster { bytes: 1, glyphs: 1 },
/// ]);
/// let mut clusters = source.mapped_clusters(2).unwrap();
/// assert_eq!(clusters.next(), Some(("ffi", 0..1)));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphText(Arc<Source>);

#[derive(Debug, PartialEq, Eq)]
struct Source {
    text: String,
    direction: TextDirection,
    clusters: Vec<TextCluster>,
}

impl GlyphText {
    /// Attach shaping information in logical order. Scene validation checks
    /// character boundaries and exact coverage of the text and glyphs.
    #[must_use]
    pub fn new(
        text: impl Into<String>,
        direction: TextDirection,
        clusters: impl Into<Vec<TextCluster>>,
    ) -> Self {
        Self(Arc::new(Source {
            text: text.into(),
            direction,
            clusters: clusters.into(),
        }))
    }

    /// Original UTF-8 string in logical order.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.0.text
    }

    /// Relationship between logical clusters and glyph storage order.
    #[must_use]
    pub fn direction(&self) -> TextDirection {
        self.0.direction
    }

    /// Cluster counts in logical order, as supplied by the producer.
    #[must_use]
    pub fn clusters(&self) -> &[TextCluster] {
        &self.0.clusters
    }

    /// Pair each source substring with its range in the positioned glyph slice.
    ///
    /// Returns `None` for an invalid mapping or a different glyph count.
    /// Within each range the original glyph order is preserved in both directions.
    pub fn mapped_clusters(
        &self,
        glyph_count: usize,
    ) -> Option<impl Iterator<Item = (&str, Range<usize>)>> {
        self.as_ref().mapped_clusters(glyph_count)
    }

    /// Borrow this mapping, preserving its shared storage when recorded again.
    #[must_use]
    pub fn as_ref(&self) -> GlyphTextRef<'_> {
        self.into()
    }
}

/// Source information borrowed for the duration of a glyph draw.
///
/// Passing slices to a streaming sink requires no allocation. Recording the run
/// copies borrowed slices once. A reference to [`GlyphText`] shares its storage.
///
/// ```
/// use imaging::{GlyphTextRef, Painter, TextCluster, TextDirection, peniko::{Color, FontData}, record::Glyph};
/// # fn paint(painter: &mut Painter<'_>, font: &FontData, glyphs: &[Glyph]) {
/// let clusters = [TextCluster { bytes: 3, glyphs: 1 }];
/// let source = GlyphTextRef::new("ffi", TextDirection::LeftToRight, &clusters);
/// painter.glyphs(font, Color::BLACK).source_text(source).fill_glyphs(glyphs);
/// # }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct GlyphTextRef<'a>(Storage<'a>);

#[derive(Clone, Copy, Debug)]
enum Storage<'a> {
    Slices(&'a str, TextDirection, &'a [TextCluster]),
    Shared(&'a GlyphText),
}

impl<'a> From<&'a GlyphText> for GlyphTextRef<'a> {
    fn from(source: &'a GlyphText) -> Self {
        Self(Storage::Shared(source))
    }
}

impl Eq for GlyphTextRef<'_> {}

impl PartialEq for GlyphTextRef<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl<'a> GlyphTextRef<'a> {
    /// Borrow logical text and its cluster counts for a single directional run.
    #[must_use]
    pub const fn new(text: &'a str, direction: TextDirection, clusters: &'a [TextCluster]) -> Self {
        Self(Storage::Slices(text, direction, clusters))
    }

    fn parts(self) -> (&'a str, TextDirection, &'a [TextCluster]) {
        match self.0 {
            Storage::Slices(text, direction, clusters) => (text, direction, clusters),
            Storage::Shared(source) => (source.text(), source.direction(), source.clusters()),
        }
    }

    /// Original UTF-8 string in logical order.
    #[must_use]
    pub fn text(self) -> &'a str {
        self.parts().0
    }

    /// Relationship between logical clusters and glyph storage order.
    #[must_use]
    pub fn direction(self) -> TextDirection {
        self.parts().1
    }

    /// Cluster counts in logical order.
    #[must_use]
    pub fn clusters(self) -> &'a [TextCluster] {
        self.parts().2
    }

    /// Retain this mapping, sharing an existing handle when available.
    #[must_use]
    pub fn to_owned(self) -> GlyphText {
        match self.0 {
            Storage::Slices(text, direction, clusters) => GlyphText::new(text, direction, clusters),
            Storage::Shared(source) => source.clone(),
        }
    }

    /// Map logical text to glyph ranges as in [`GlyphText::mapped_clusters`].
    pub fn mapped_clusters(
        self,
        glyph_count: usize,
    ) -> Option<impl Iterator<Item = (&'a str, Range<usize>)>> {
        let (text, direction, clusters) = self.parts();
        let mut bytes = 0_usize;
        let mut glyphs = 0_usize;
        for cluster in clusters {
            if cluster.bytes == 0 && cluster.glyphs == 0 {
                return None;
            }
            bytes = bytes.checked_add(usize::try_from(cluster.bytes).ok()?)?;
            glyphs = glyphs.checked_add(usize::try_from(cluster.glyphs).ok()?)?;
            if !text.is_char_boundary(bytes) {
                return None;
            }
        }
        if bytes != text.len() || glyphs != glyph_count {
            return None;
        }
        let mut offset = 0;
        let mut start = 0;
        Some(clusters.iter().map(move |cluster| {
            let end = start + cluster.bytes as usize;
            let text = &text[start..end];
            start = end;
            let next = offset + cluster.glyphs as usize;
            let range = match direction {
                TextDirection::LeftToRight => offset..next,
                TextDirection::RightToLeft => glyph_count - next..glyph_count - offset,
            };
            offset = next;
            (text, range)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn borrowed_text_is_owned_on_recording_then_shared_across_replay() {
        use crate::{
            Painter,
            kurbo::Affine,
            peniko::{Blob, Color, FontData},
            record::{Draw, Glyph, Scene},
        };
        let font = FontData::new(Blob::from(vec![1]), 0);
        let mut scene = Scene::new();
        {
            let text = String::from("ffi");
            let clusters = [TextCluster {
                bytes: 3,
                glyphs: 1,
            }];
            let source = GlyphTextRef::new(&text, TextDirection::LeftToRight, &clusters);
            assert!(core::ptr::eq(source.text(), text.as_str()));
            assert!(core::ptr::eq(source.clusters(), clusters.as_slice()));
            Painter::new(&mut scene)
                .glyphs(&font, Color::BLACK)
                .source_text(source)
                .fill_glyphs([Glyph {
                    id: 1,
                    x: 0.,
                    y: 0.,
                }]);
            let Draw::GlyphRun(run) = &scene.draws()[0] else {
                panic!()
            };
            assert_eq!(run.as_ref().source_text, Some(source));
        }
        scene.validate().unwrap();
        let Draw::GlyphRun(run) = &scene.draws()[0] else {
            panic!()
        };
        let source = run.source_text.as_ref().unwrap();
        assert_eq!(
            source.mapped_clusters(1).unwrap().next(),
            Some(("ffi", 0..1))
        );

        let mut replay = Scene::new();
        replay.append_transformed(&scene, Affine::scale(2.));
        let Draw::GlyphRun(run) = &replay.draws()[0] else {
            panic!()
        };
        assert!(Arc::ptr_eq(&source.0, &run.source_text.as_ref().unwrap().0));
    }

    #[test]
    fn maps_rtl_clusters_without_reversing_glyphs_inside_a_cluster() {
        let source = GlyphText::new(
            "שָם",
            TextDirection::RightToLeft,
            [
                TextCluster {
                    bytes: 4,
                    glyphs: 2,
                },
                TextCluster {
                    bytes: 2,
                    glyphs: 1,
                },
            ],
        );
        assert_eq!(
            source.mapped_clusters(3).unwrap().collect::<Vec<_>>(),
            vec![("שָ", 1..3), ("ם", 0..1)]
        );
        assert!(source.mapped_clusters(2).is_none());
    }

    #[test]
    fn checks_boundaries_and_complete_coverage() {
        for (bytes, glyphs) in [(1, 1), (0, 0), (3, 1), (2, 0), (u32::MAX, 1)] {
            let source = GlyphText::new(
                "é",
                TextDirection::LeftToRight,
                [TextCluster { bytes, glyphs }],
            );
            assert!(source.mapped_clusters(1).is_none());
        }
        let split = GlyphText::new(
            "é",
            TextDirection::LeftToRight,
            [
                TextCluster {
                    bytes: 1,
                    glyphs: 1,
                },
                TextCluster {
                    bytes: 1,
                    glyphs: 0,
                },
            ],
        );
        assert!(split.mapped_clusters(1).is_none());
    }
}
