// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{HashMap, HashSet};

use peniko::FontData;
use read_fonts::FontRef;
use read_fonts::collections::int_set::IntSet;
use read_fonts::types::{GlyphId, Tag};
use skera::{Plan, SubsetFlags};

use crate::format::{FontResourceId, ResourceId};
use crate::{SerializeConfig, sha256_hex};

pub(crate) struct ProcessedFont {
    pub(crate) stored_data: Vec<u8>,
    pub(crate) stored_face: Option<u32>,
    pub(crate) filename: String,
    pub(crate) sha256_hash: String,
}

pub(crate) struct FontWriter {
    config: SerializeConfig,
    id_map: HashMap<(u64, u32), ResourceId>,
    fonts: Vec<FontData>,
    glyph_ids: Vec<HashSet<u32>>,
}

impl FontWriter {
    pub(crate) fn new(config: SerializeConfig) -> Self {
        Self {
            config,
            id_map: HashMap::new(),
            fonts: Vec::new(),
            glyph_ids: Vec::new(),
        }
    }

    pub(crate) fn register(&mut self, font: &FontData) -> FontResourceId {
        let key = if self.config.subset_fonts {
            (font.data.id(), font.index)
        } else {
            (font.data.id(), 0)
        };

        let resource_id = if let Some(id) = self.id_map.get(&key).copied() {
            id
        } else {
            let id = ResourceId(u32::try_from(self.fonts.len()).expect("font resource overflow"));
            self.id_map.insert(key, id);
            self.fonts.push(font.clone());
            self.glyph_ids.push(HashSet::new());
            id
        };

        FontResourceId {
            resource_id,
            index: font.index,
        }
    }

    pub(crate) fn record_glyphs(&mut self, resource_id: ResourceId, glyph_ids: &[u32]) {
        if !self.config.subset_fonts {
            return;
        }

        let glyph_set =
            &mut self.glyph_ids[usize::try_from(resource_id.0).expect("u32 fits usize")];
        glyph_set.extend(glyph_ids.iter().copied());
    }

    pub(crate) fn into_processed(self) -> impl Iterator<Item = ProcessedFont> {
        self.fonts
            .into_iter()
            .zip(self.glyph_ids)
            .map(move |(font, glyphs)| {
                let subset = if self.config.subset_fonts {
                    subset_font(&font, &glyphs)
                } else {
                    None
                };
                let (stored_data, stored_face) = match subset {
                    Some(data) if data.len() < font.data.data().len() => {
                        (data, (font.index != 0).then_some(0))
                    }
                    _ => (font.data.data().to_vec(), None),
                };

                let hash = sha256_hex(&stored_data);
                let extension = font_extension(&stored_data);
                ProcessedFont {
                    filename: format!("{hash}.{extension}"),
                    sha256_hash: hash,
                    stored_data,
                    stored_face,
                }
            })
    }
}

fn subset_font(font: &FontData, glyph_ids: &HashSet<u32>) -> Option<Vec<u8>> {
    let font_ref = FontRef::from_index(font.data.data(), font.index).ok()?;

    // Keep glyph formats that rely on embedded bitmaps, SVG documents, or color paint graphs
    // intact. The archive must preserve replay even when outline subsetting is available.
    let special_glyphs = [
        b"CBDT", b"CBLC", b"EBDT", b"EBLC", b"sbix", b"SVG ", b"COLR",
    ];
    if glyph_ids.is_empty()
        || special_glyphs
            .iter()
            .any(|tag| font_ref.table_data(Tag::new(tag)).is_some())
    {
        return None;
    }

    let mut input_gids: IntSet<GlyphId> = IntSet::empty();
    for &glyph_id in glyph_ids {
        input_gids.insert(GlyphId::new(glyph_id));
    }

    let plan = Plan::new(
        &input_gids,
        &IntSet::empty(),
        &font_ref,
        SubsetFlags::SUBSET_FLAGS_RETAIN_GIDS,
        &IntSet::empty(),
        &IntSet::empty(),
        &IntSet::empty(),
        &IntSet::empty(),
        &IntSet::empty(),
    );

    skera::subset_font(&font_ref, &plan).ok()
}

fn font_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"ttcf") {
        "ttc"
    } else if bytes.starts_with(b"OTTO") {
        "otf"
    } else {
        "ttf"
    }
}
