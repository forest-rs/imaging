// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Export a recorded Imaging scene as a self-contained SVG document.
//!
//! [`to_svg`] keeps paths, gradients, masks and supported filters as SVG primitives.
//! It outlines positioned glyphs and embeds raster images in PNG format. The output needs
//! no installed fonts. Glyph outlines are unhinted and text cannot be selected.
//! Unsupported operations return a contextual error before any output is published.
//!
//! When a glyph run carries source text, its outline path includes the original
//! string in an `aria-label` attribute and the run direction in `direction`.
//! Omit sensitive text when recording. The exporter never guesses text from glyph IDs.
//!
//! Strokes and stroke clips become filled outlines. Solid colors and gradient stops
//! use 8-bit sRGB channels. Viewers can differ in antialiasing, interpolation,
//! image sampling, mask color spaces and support for SVG 2 and CSS blend modes.
//! This exporter targets visual reuse. Keep the original scene to edit or replay it.
//!
//! Backdrop filters, filter graphs, sweep gradients, reflected image sampling,
//! live external images, color glyphs and synthetic emboldening are unsupported.
//! Clamped image fills can require embedding extra edge pixels. Export rejects
//! padding that would add more than 16 MiB of uncompressed pixels to one image.
//!
//! ```
//! use imaging::{Painter, kurbo::Rect, peniko::Color, record::Scene};
//!
//! let mut scene = Scene::new();
//! Painter::new(&mut scene).fill_rect(Rect::new(0., 0., 20., 10.), Color::BLACK);
//! let svg = imaging_svg::to_svg(&scene, 20, 10)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![deny(unsafe_code)]

mod effects;
mod paint;
mod text;

use std::collections::HashMap;
use std::fmt;

use imaging::{
    AntiAliasing, Composite, ContextRef, Filter, GlyphStyle, MaskColorSpace, MaskMode,
    filter::FilterEffects,
    kurbo::{self, Affine, BezPath, Rect, Shape, Stroke},
    peniko::{Compose, Fill, Mix},
    record::{Clip, Command, Draw, Group, Scene, ValidateError},
    render::{ImageDataKey, SceneRenderError},
};
use xmlwriter::XmlWriter;

/// Why a scene could not be exported.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The SVG viewport must have positive dimensions.
    EmptyViewport,
    /// The source failed shared scene validation.
    InvalidScene(ValidateError),
    /// The exporter cannot represent this operation.
    Unsupported(&'static str),
    /// A raster resource could not be encoded.
    Image(image::ImageError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyViewport => f.write_str("SVG viewport dimensions must be positive"),
            Self::InvalidScene(e) => e.fmt(f),
            Self::Unsupported(reason) => write!(f, "SVG export does not support {reason}"),
            Self::Image(e) => write!(f, "could not encode SVG image: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidScene(e) => Some(e),
            Self::Image(e) => Some(e),
            _ => None,
        }
    }
}

/// Serialize a scene at its authored scale in a viewport of `width` × `height` pixels.
///
/// Returns the complete document or an error with the active drawing scopes.
/// The viewport sets the canvas size without stretching the drawing.
/// Resolve live images before export, for example by capturing their current pixels.
/// Labels expose the supplied source text. Export fails if a label contains
/// characters forbidden by XML 1.0.
pub fn to_svg(scene: &Scene, width: u32, height: u32) -> Result<String, SceneRenderError<Error>> {
    if width == 0 || height == 0 {
        return Err(Error::EmptyViewport.into());
    }
    scene.validate().map_err(Error::InvalidScene)?;
    let mut xml = XmlWriter::new(xmlwriter::Options::default());
    xml.start_element("svg");
    xml.write_attribute("xmlns", "http://www.w3.org/2000/svg");
    xml.write_attribute("xmlns:xlink", "http://www.w3.org/1999/xlink");
    xml.write_attribute("width", &width);
    xml.write_attribute("height", &height);
    xml.write_attribute("viewBox", &format_args!("0 0 {width} {height}"));
    let mut exporter = Exporter {
        xml,
        viewport: Rect::new(0., 0., f64::from(width), f64::from(height)),
        next: 0,
        images: HashMap::new(),
        contexts: Vec::new(),
    };
    if let Err(error) = exporter.scene(scene) {
        return Err(SceneRenderError {
            error,
            contexts: exporter.contexts.into_iter().map(Into::into).collect(),
        });
    }
    Ok(exporter.xml.end_document())
}

struct Exporter<'a> {
    xml: XmlWriter,
    viewport: Rect,
    next: usize,
    images: HashMap<(ImageDataKey, paint::Tile), usize>,
    contexts: Vec<ContextRef<'a>>,
}

impl<'a> Exporter<'a> {
    // Definitions precede their first use. Generate IDs locally so application
    // context stays in error reports.
    fn definition(&mut self, tag: &str) -> usize {
        self.next += 1;
        self.xml.start_element("defs");
        self.xml.start_element(tag);
        self.xml
            .write_attribute("id", &format_args!("i{}", self.next));
        self.next
    }

    fn end_definition(&mut self) {
        self.xml.end_element();
        self.xml.end_element();
    }

    fn scene(&mut self, scene: &'a Scene) -> Result<(), Error> {
        let mut groups = Vec::new();
        for command in scene.commands() {
            match *command {
                Command::PushContext(id) => self.contexts.push(scene.context(id).as_ref(scene)),
                Command::PopContext => {
                    self.contexts.pop();
                }
                Command::PushClip(id) => {
                    let clip = self.clip(scene.clip(id));
                    self.xml.start_element("g");
                    self.reference("clip-path", clip);
                }
                Command::PopClip => self.xml.end_element(),
                Command::PushGroup(id) => groups.push(self.group(scene, scene.group(id))?),
                Command::PopGroup => {
                    for _ in 0..groups.pop().expect("validated group nesting") {
                        self.xml.end_element();
                    }
                }
                Command::Draw(id) => self.draw(scene.draw_op(id))?,
            }
        }
        Ok(())
    }

    fn reference(&mut self, attr: &str, id: usize) {
        self.xml.write_attribute(attr, &format_args!("url(#i{id})"));
    }

    fn transform(&mut self, name: &str, xf: Affine) {
        if xf != Affine::IDENTITY {
            let [a, b, c, d, e, f] = xf.as_coeffs();
            self.xml
                .write_attribute(name, &format_args!("matrix({a} {b} {c} {d} {e} {f})"));
        }
    }

    fn clip(&mut self, clip: &Clip) -> usize {
        let (xf, path, rule) = match clip {
            Clip::Fill {
                transform,
                shape,
                fill_rule,
            } => (*transform, shape.to_path(0.1), *fill_rule),
            Clip::Stroke {
                transform,
                shape,
                stroke,
            } => (
                *transform,
                outline(shape.to_path(0.1), stroke),
                Fill::NonZero,
            ),
        };
        let id = self.definition("clipPath");
        self.xml.start_element("path");
        self.xml.write_attribute("d", &path.to_svg());
        self.transform("transform", xf);
        if rule == Fill::EvenOdd {
            self.xml.write_attribute("clip-rule", "evenodd");
        }
        self.xml.end_element();
        self.end_definition();
        id
    }

    fn group(&mut self, scene: &'a Scene, group: &'a Group) -> Result<usize, Error> {
        if !group.backdrop_filters.is_empty() {
            return Err(Error::Unsupported("backdrop filters"));
        }
        let FilterEffects::Chain(chain) = &group.filters else {
            return Err(Error::Unsupported("filter graphs"));
        };
        let clip = group.clip.as_ref().map(|clip| self.clip(clip));
        let mask = if let Some(applied) = &group.mask {
            let mask = scene.mask(applied.mask);
            let id = self.definition("mask");
            self.xml.write_attribute("maskUnits", "userSpaceOnUse");
            self.rect(self.viewport);
            match mask.mode {
                MaskMode::Alpha => self.xml.write_attribute("mask-type", "alpha"),
                MaskMode::Luminance { color_space } => {
                    self.xml.write_attribute("mask-type", "luminance");
                    if color_space == MaskColorSpace::LinearSrgb {
                        self.xml.write_attribute("color-interpolation", "linearRGB");
                    }
                }
            }
            self.xml.start_element("g");
            self.transform("transform", applied.transform);
            let viewport = self.viewport;
            if applied.transform.inverse().is_finite() {
                self.viewport = applied.transform.inverse().transform_rect_bbox(viewport);
            }
            self.scene(&mask.scene)?;
            self.viewport = viewport;
            self.xml.end_element();
            self.end_definition();
            Some(id)
        } else {
            None
        };
        self.xml.start_element("g");
        self.composite(group.composite, true)?;
        if let Some(id) = mask {
            self.reference("mask", id);
        }
        if let Some(id) = clip {
            self.reference("clip-path", id);
        }
        if chain.is_empty() {
            return Ok(1);
        }
        // Apply the filter in its own coordinate system, restoring drawing
        // coordinates for the children. The outer mask and clip apply last.
        let xf = group.filter_transform;
        let filter = self.filter(chain, xf)?;
        self.xml.start_element("g");
        self.transform("transform", xf);
        self.reference("filter", filter);
        self.xml.start_element("g");
        self.transform("transform", xf.inverse());
        Ok(3)
    }

    fn rect(&mut self, rect: Rect) {
        self.xml.write_attribute("x", &rect.x0);
        self.xml.write_attribute("y", &rect.y0);
        self.xml.write_attribute("width", &rect.width());
        self.xml.write_attribute("height", &rect.height());
    }

    fn draw(&mut self, draw: &'a Draw) -> Result<(), Error> {
        let (path, xf, brush, paint_xf, style, aa, composite) = match draw {
            Draw::Fill {
                shape,
                transform,
                brush,
                brush_transform,
                fill_rule,
                anti_aliasing,
                composite,
            } => (
                shape.to_path(0.1),
                *transform,
                brush,
                *brush_transform,
                Style::Fill(*fill_rule),
                *anti_aliasing,
                *composite,
            ),
            Draw::Stroke {
                shape,
                transform,
                brush,
                brush_transform,
                stroke,
                anti_aliasing,
                composite,
            } => (
                shape.to_path(0.1),
                *transform,
                brush,
                *brush_transform,
                Style::Stroke(stroke),
                *anti_aliasing,
                *composite,
            ),
            Draw::GlyphRun(run) => {
                let style = match &run.style {
                    GlyphStyle::Fill => Style::Fill(Fill::NonZero),
                    GlyphStyle::Stroke(s) => Style::Stroke(s),
                };
                (
                    text::outlines(run).map_err(Error::Unsupported)?,
                    run.transform,
                    &run.brush,
                    run.brush_transform,
                    style,
                    run.anti_aliasing,
                    run.composite,
                )
            }
            Draw::BlurredRoundedRect(r) => {
                let filter = if r.std_dev > 0. {
                    Some(self.filter(&[Filter::blur(r.std_dev)], r.transform)?)
                } else {
                    None
                };
                self.xml.start_element("rect");
                self.rect(r.rect);
                self.xml.write_attribute("rx", &r.radius);
                self.transform("transform", r.transform);
                self.color("fill", r.color);
                self.composite(r.composite, false)?;
                if let Some(id) = filter {
                    self.reference("filter", id);
                }
                self.xml.end_element();
                return Ok(());
            }
        };
        if path.is_empty() {
            return Ok(());
        }
        // Expand strokes so distinct caps, dash phase and stroke clips all
        // use the same geometry as the other Imaging consumers.
        let (path, rule) = match style {
            Style::Fill(rule) => (path, rule),
            Style::Stroke(stroke) => (outline(path, stroke), Fill::NonZero),
        };
        let paint = self.paint(brush, paint_xf.unwrap_or_default(), path.bounding_box())?;
        self.xml.start_element("path");
        self.transform("transform", xf);
        self.xml.write_attribute("d", &path.to_svg());
        if let Draw::GlyphRun(run) = draw
            && let Some(source) = &run.source_text
        {
            text::label(&mut self.xml, source).map_err(Error::Unsupported)?;
        }
        if rule == Fill::EvenOdd {
            self.xml.write_attribute("fill-rule", "evenodd");
        }
        if aa == AntiAliasing::Disabled {
            self.xml.write_attribute("shape-rendering", "crispEdges");
        }
        self.composite(composite, false)?;
        match paint {
            paint::Paint::Solid(color) => self.color("fill", color),
            paint::Paint::Server(id, opacity) => {
                self.reference("fill", id);
                if opacity != 1. {
                    self.xml.write_attribute("fill-opacity", &opacity);
                }
            }
        }
        self.xml.end_element();
        Ok(())
    }

    fn composite(&mut self, composite: Composite, isolated: bool) -> Result<(), Error> {
        if composite.alpha != 1. {
            self.xml.write_attribute("opacity", &composite.alpha);
        }
        let mode = match (composite.blend.compose, composite.blend.mix) {
            (Compose::PlusLighter, Mix::Normal) => "plus-lighter",
            (Compose::SrcOver, mix) => match mix {
                Mix::Normal => "normal",
                Mix::Multiply => "multiply",
                Mix::Screen => "screen",
                Mix::Overlay => "overlay",
                Mix::Darken => "darken",
                Mix::Lighten => "lighten",
                Mix::ColorDodge => "color-dodge",
                Mix::ColorBurn => "color-burn",
                Mix::HardLight => "hard-light",
                Mix::SoftLight => "soft-light",
                Mix::Difference => "difference",
                Mix::Exclusion => "exclusion",
                Mix::Hue => "hue",
                Mix::Saturation => "saturation",
                Mix::Color => "color",
                Mix::Luminosity => "luminosity",
            },
            _ => return Err(Error::Unsupported("this Porter-Duff composition")),
        };
        let isolation = if isolated { "isolation:isolate;" } else { "" };
        if isolated || mode != "normal" {
            self.xml
                .write_attribute("style", &format_args!("{isolation}mix-blend-mode:{mode}"));
        }
        Ok(())
    }
}

enum Style<'a> {
    Fill(Fill),
    Stroke(&'a Stroke),
}

fn outline(path: BezPath, stroke: &Stroke) -> BezPath {
    kurbo::stroke(path, stroke, &kurbo::StrokeOpts::default(), 0.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::{ContextRef, GroupRef, Painter, peniko::Color};

    #[test]
    fn invalid_xml_in_source_text_reports_the_run_context() {
        use imaging::{
            GlyphText, TextCluster, TextDirection,
            peniko::{Blob, FontData},
            record::Glyph,
        };

        let source = GlyphText::new(
            "A\0",
            TextDirection::LeftToRight,
            [1, 0].map(|glyphs| TextCluster { bytes: 1, glyphs }),
        );
        let data = include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf");
        let font = FontData::new(Blob::from(data.to_vec()), 0);
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_context("caption", None, |p| {
            p.glyphs(&font, Color::BLACK)
                .source_text(&source)
                .fill_glyphs([Glyph {
                    id: 36,
                    x: 2.,
                    y: 18.,
                }]);
        });
        let error = to_svg(&scene, 32, 24).unwrap_err();
        assert!(matches!(error.error, Error::Unsupported(_)));
        assert!(error.to_string().contains("XML 1.0"));
        assert!(error.to_string().contains("caption"));
    }

    #[test]
    fn unsupported_effect_retains_the_authored_scope() {
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_context_ref(ContextRef::slot("menu", None), |p| {
            p.with_group(
                GroupRef::new().with_backdrop_filters(&[Filter::blur(2.)]),
                |_| {},
            );
        });
        let error = to_svg(&scene, 32, 32).unwrap_err();
        assert!(matches!(
            error.error,
            Error::Unsupported("backdrop filters")
        ));
        assert!(error.to_string().contains("menu"));
    }

    #[test]
    fn exports_ordered_filter_primitives_and_opacity() {
        let mut scene = Scene::new();
        let filters = [
            Filter::flood(Color::new([1., 0., 0., 0.5])),
            Filter::blur(2.),
        ];
        Painter::new(&mut scene).with_group(GroupRef::new().with_filters(&filters), |p| {
            p.fill_rect(Rect::new(1., 1., 6., 6.), Color::WHITE);
        });
        let svg = to_svg(&scene, 64, 48).unwrap();
        assert!(svg.contains("flood-opacity=\"0.5\""));
        assert!(svg.find("feFlood").unwrap() < svg.find("feGaussianBlur").unwrap());
        assert!(to_svg(&scene, 0, 48).is_err());
    }
}
