// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Optional draw and resource sections of the inventory.

use std::io::{self, Write};

use imaging::kurbo::{Affine, Rect};
use imaging::peniko::{BlendMode, Fill, GradientKind};
use imaging::{AntiAliasing, GeometryRef, GlyphPixelSnap, GlyphStyle};
use imaging::{GlyphText, TextDirection};
use imaging_scene_io::{
    ArchivedBrush, ArchivedDraw, ArchivedDrawKind, ArchivedResource, ArchivedResourceKind,
    SceneArchive,
};
use serde_json::{Value, json};

pub(super) fn write_resource(
    out: &mut impl Write,
    resource: ArchivedResource<'_>,
) -> io::Result<()> {
    let id = resource.id;
    match resource.kind {
        ArchivedResourceKind::Font { stored_face } => {
            write!(out, "Font {id}")?;
            if let Some(face) = stored_face {
                write!(out, " (stored face {face})")?;
            }
        }
        ArchivedResourceKind::Image {
            width,
            height,
            format,
            alpha_type,
        } => {
            write!(
                out,
                "Image {id} ({width} × {height} px, {format:?}, {alpha_type:?})"
            )?;
        }
    }
    writeln!(
        out,
        ": {}, {} bytes, SHA-256 {}",
        resource.path.escape_debug(),
        resource.bytes,
        resource.sha256.escape_debug()
    )
}

pub(super) fn resource_json(resource: ArchivedResource<'_>) -> Value {
    let mut value = match resource.kind {
        ArchivedResourceKind::Font { stored_face } => {
            json!({"kind":"font","stored_face":stored_face})
        }
        ArchivedResourceKind::Image {
            width,
            height,
            format,
            alpha_type,
        } => {
            json!({"kind":"image","width":width,"height":height,"format":format,"alpha_type":alpha_type})
        }
    };
    value["id"] = json!(resource.id);
    value["path"] = json!(resource.path);
    value["bytes"] = json!(resource.bytes);
    value["sha256"] = json!(resource.sha256);
    value
}

pub(super) fn text_runs(
    archive: &SceneArchive,
) -> impl Iterator<Item = (ArchivedDraw<'_>, &GlyphText)> {
    archive.draws().filter_map(|draw| {
        let ArchivedDrawKind::GlyphRun {
            source_text: Some(source),
            ..
        } = draw.kind
        else {
            return None;
        };
        Some((draw, source))
    })
}

fn direction(source: &GlyphText) -> &'static str {
    match source.direction() {
        TextDirection::LeftToRight => "ltr",
        TextDirection::RightToLeft => "rtl",
    }
}

pub(super) fn write_text(
    out: &mut impl Write,
    draw: &ArchivedDraw<'_>,
    source: &GlyphText,
) -> io::Result<()> {
    write_location(out, "Text", draw)?;
    write!(
        out,
        "{} {:?}, clusters (bytes/glyphs)",
        direction(source),
        source.text()
    )?;
    for cluster in source.clusters() {
        write!(out, " {}/{}", cluster.bytes, cluster.glyphs)?;
    }
    if let Some(index) = draw.context_command_index {
        write!(out, ", context command {index}")?;
    }
    writeln!(out)
}

pub(super) fn text_json(draw: &ArchivedDraw<'_>, source: &GlyphText) -> Value {
    json!({
        "subscene":draw.subscene, "command_index":draw.command_index, "draw_index":draw.draw_index,
        "context_command_index":draw.context_command_index,
        "text":source.text(), "direction":direction(source),
        "clusters":source.clusters().iter().map(|c|[c.bytes,c.glyphs]).collect::<Vec<_>>(),
    })
}

fn write_location(out: &mut impl Write, kind: &str, draw: &ArchivedDraw<'_>) -> io::Result<()> {
    match draw.subscene {
        None => write!(out, "{kind}: root")?,
        Some(i) => write!(out, "{kind}: subscene {i}")?,
    }
    write!(
        out,
        " command {} (draw {}): ",
        draw.command_index, draw.draw_index
    )
}

pub(super) fn write_draw(out: &mut impl Write, draw: ArchivedDraw<'_>) -> io::Result<()> {
    write_location(out, "Draw", &draw)?;
    match draw.kind {
        ArchivedDrawKind::Fill { shape, fill_rule } => {
            write!(out, "fill {fill_rule:?} ")?;
            write_shape(out, shape)?;
        }
        ArchivedDrawKind::Stroke { shape, stroke } => {
            write!(out, "stroke width {} ", stroke.width)?;
            write_shape(out, shape)?;
        }
        ArchivedDrawKind::GlyphRun {
            font_id,
            face_index,
            font_size,
            glyph_count,
            style,
            pixel_snap,
            ..
        } => {
            write!(
                out,
                "glyph run ({glyph_count} glyphs, font {font_id} face {face_index}, size {font_size}, snap {pixel_snap:?})"
            )?;
            if let GlyphStyle::Stroke(s) = style {
                write!(out, ", stroke width {}", s.width)?;
            }
        }
        ArchivedDrawKind::BlurredRoundedRect {
            rect: bounds,
            radius,
            std_dev,
        } => {
            write!(
                out,
                "blurred rect {:?}, radius {radius}, std dev {std_dev}",
                rect(bounds)
            )?;
        }
    }
    match draw.brush {
        ArchivedBrush::Solid(color) => write!(out, ", rgba {:?}", color.components)?,
        ArchivedBrush::Gradient(g) => write!(
            out,
            ", {} gradient ({} stops)",
            gradient_kind(&g.kind),
            g.stops.len()
        )?,
        ArchivedBrush::Image { image_id, sampler } => {
            write!(out, ", image {image_id} ({:?})", sampler.quality)?;
        }
        ArchivedBrush::Pattern { subscene, tile } => {
            write!(out, ", pattern subscene {subscene} tile {:?}", rect(tile))?;
        }
    }
    if draw.transform != Affine::IDENTITY {
        write!(out, ", transform {:?}", draw.transform.as_coeffs())?;
    }
    if let Some(t) = draw.brush_transform {
        write!(out, ", brush transform {:?}", t.as_coeffs())?;
    }
    if draw.anti_aliasing == Some(AntiAliasing::Disabled) {
        write!(out, ", aliased")?;
    }
    if draw.composite.blend != BlendMode::default() {
        write!(
            out,
            ", blend {:?} {:?}",
            draw.composite.blend.mix, draw.composite.blend.compose
        )?;
    }
    if draw.composite.alpha != 1.0 {
        write!(out, ", alpha {}", draw.composite.alpha)?;
    }
    if let Some(index) = draw.context_command_index {
        write!(out, ", context command {index}")?;
    }
    writeln!(out)
}

fn write_shape(out: &mut impl Write, shape: GeometryRef<'_>) -> io::Result<()> {
    match shape {
        GeometryRef::Rect(r) => write!(out, "rect {:?}", rect(r)),
        GeometryRef::RoundedRect(r) => write!(out, "rounded rect {:?}", rect(r.rect())),
        GeometryRef::OwnedPath(p) => write_shape(out, GeometryRef::Path(&p)),
        GeometryRef::Path(p) => {
            write!(out, "path ({} elements)", p.elements().len())
        }
    }
}

fn gradient_kind(kind: &GradientKind) -> &'static str {
    match kind {
        GradientKind::Linear(_) => "linear",
        GradientKind::Radial(_) => "radial",
        GradientKind::Sweep(_) => "sweep",
    }
}

fn rect(r: Rect) -> [f64; 4] {
    [r.x0, r.y0, r.x1, r.y1]
}

fn shape_json(shape: GeometryRef<'_>) -> Value {
    match shape {
        GeometryRef::Rect(r) => json!({"kind":"rect","rect":rect(r)}),
        GeometryRef::RoundedRect(r) => {
            let radii = r.radii();
            json!({
                "kind": "rounded_rect", "rect": rect(r.rect()),
                "radii": [radii.top_left,radii.top_right,radii.bottom_right,radii.bottom_left],
            })
        }
        GeometryRef::OwnedPath(p) => shape_json(GeometryRef::Path(&p)),
        GeometryRef::Path(p) => {
            json!({"kind":"path","elements":p.elements().len()})
        }
    }
}

pub(super) fn draw_json(draw: ArchivedDraw<'_>) -> Value {
    let mut value = match draw.kind {
        ArchivedDrawKind::Fill { shape, fill_rule } => {
            let rule = match fill_rule {
                Fill::EvenOdd => "even_odd",
                Fill::NonZero => "non_zero",
            };
            json!({"kind":"fill","shape":shape_json(shape),"fill_rule":rule})
        }
        ArchivedDrawKind::Stroke { shape, stroke } => {
            json!({"kind":"stroke","shape":shape_json(shape),"stroke_width":stroke.width})
        }
        ArchivedDrawKind::GlyphRun {
            font_id,
            face_index,
            glyph_count,
            font_size,
            glyph_transform,
            style,
            pixel_snap,
            ..
        } => {
            let stroke_width = match style {
                GlyphStyle::Fill => None,
                GlyphStyle::Stroke(s) => Some(s.width),
            };
            let snap = match pixel_snap {
                GlyphPixelSnap::None => "none",
                GlyphPixelSnap::Baseline => "baseline",
                GlyphPixelSnap::Hinted => "hinted",
            };
            json!({
                "kind": "glyph_run",
                "font_id": font_id, "face_index": face_index, "font_size": font_size,
                "glyph_count": glyph_count, "glyph_transform": glyph_transform.map(|t|t.as_coeffs()),
                "stroke_width": stroke_width, "pixel_snap": snap,
            })
        }
        ArchivedDrawKind::BlurredRoundedRect {
            rect: bounds,
            radius,
            std_dev,
        } => {
            json!({"kind":"blurred_rounded_rect","rect":rect(bounds),"radius":radius,"std_dev":std_dev})
        }
    };
    value["subscene"] = json!(draw.subscene);
    value["command_index"] = json!(draw.command_index);
    value["draw_index"] = json!(draw.draw_index);
    value["context_command_index"] = json!(draw.context_command_index);
    value["transform"] = json!(draw.transform.as_coeffs());
    value["brush_transform"] = json!(draw.brush_transform.map(|t| t.as_coeffs()));
    value["anti_aliasing"] = json!(draw.anti_aliasing.map(AntiAliasing::is_enabled));
    value["alpha"] = json!(draw.composite.alpha);
    value["blend"] = json!(draw.composite.blend);
    value["brush"] = match draw.brush {
        ArchivedBrush::Solid(color) => json!({"kind":"solid","rgba":color.components}),
        ArchivedBrush::Gradient(g) => {
            json!({"kind":"gradient","gradient_kind":gradient_kind(&g.kind),"stops":g.stops.len()})
        }
        ArchivedBrush::Image { image_id, sampler } => {
            json!({"kind":"image","image_id":image_id,"sampler":sampler})
        }
        ArchivedBrush::Pattern { subscene, tile } => {
            json!({"kind":"pattern","pattern_subscene":subscene,"tile":rect(tile)})
        }
    };
    value
}
