// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render Velato animations through `imaging`.
//!
//! This crate adapts Velato's [`velato::RenderSink`] abstraction to [`imaging::PaintSink`].
//! Use [`ImagingSink`] when you want to stream Velato output directly into an imaging backend or
//! recorder, or use [`RendererExt`] when you want convenience helpers on [`velato::Renderer`].
//!
//! ```rust
//! use imaging::record::Scene;
//! use imaging::kurbo::Affine;
//! use velato::Composition;
//! use velato_imaging::{RendererExt, velato};
//!
//! let composition = Composition::default();
//! let mut renderer = velato::Renderer::new();
//! let mut scene = Scene::new();
//!
//! renderer.append_to_imaging(&composition, 0.0, Affine::IDENTITY, 1.0, &mut scene)?;
//! assert_eq!(scene.validate(), Ok(()));
//! # Ok::<(), velato_imaging::Error>(())
//! ```

#![deny(unsafe_code)]
#![cfg_attr(not(test), warn(unused_crate_dependencies))]

use imaging::{
    ClipRef, Composite, FillRef, Filter, GeometryRef, GroupRef, PaintSink, StrokeRef,
    filter::EdgeMode, record,
};
use kurbo::{Affine, BezPath};

use std::collections::HashMap;

pub use velato;

const DEFAULT_PATH_TOLERANCE: f64 = 0.1;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum LayerKind {
    Clip,
    Group,
}

/// Errors returned by the Velato-to-imaging adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The Velato layer stack did not balance correctly when translated to imaging.
    UnbalancedLayerStack,
    /// Velato could not evaluate the composition at the requested frame.
    Evaluation(velato::EvaluationError),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnbalancedLayerStack => write!(f, "unbalanced Velato layer stack"),
            Self::Evaluation(error) => error.fmt(f),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::UnbalancedLayerStack => None,
            Self::Evaluation(error) => Some(error),
        }
    }
}

/// Adapter that streams Velato rendering commands into an [`imaging::PaintSink`].
///
/// Velato exposes a single layer stack through [`velato::RenderSink`], while `imaging`
/// distinguishes isolated groups from non-isolated clips. `ImagingSink` tracks that stack shape
/// and translates it into the corresponding imaging commands.
///
/// Animated layer effects emit Imaging group filters. The replay backend must support the
/// corresponding blur edge mode, drop shadow, or color matrix.
#[derive(Debug)]
pub struct ImagingSink<'a, S: PaintSink + ?Sized = dyn PaintSink + 'a> {
    sink: &'a mut S,
    tolerance: f64,
    images: Option<&'a HashMap<String, peniko::ImageData>>,
    layer_stack: Vec<LayerKind>,
    error: Option<Error>,
}

impl<'a, S> ImagingSink<'a, S>
where
    S: PaintSink + ?Sized,
{
    /// Create an adapter around an imaging sink using the default path tolerance.
    #[must_use]
    pub fn new(sink: &'a mut S) -> Self {
        Self {
            sink,
            tolerance: DEFAULT_PATH_TOLERANCE,
            images: None,
            layer_stack: Vec::new(),
            error: None,
        }
    }

    /// Set the tolerance used when flattening Velato shapes into retained paths.
    #[must_use]
    pub fn with_tolerance(mut self, tolerance: f64) -> Self {
        self.tolerance = tolerance;
        self
    }

    /// Supply decoded raster images keyed by Lottie asset ID.
    ///
    /// Pass the configured sink to [`velato::Renderer::try_append`]. Image layers with no
    /// matching entry are skipped. Images are centered and scaled to fit their authored size.
    #[must_use]
    pub fn with_images(mut self, images: &'a HashMap<String, peniko::ImageData>) -> Self {
        self.images = Some(images);
        self
    }

    /// Borrow the wrapped sink.
    #[must_use]
    pub fn inner(&self) -> &S {
        self.sink
    }

    /// Mutably borrow the wrapped sink.
    #[must_use]
    pub fn inner_mut(&mut self) -> &mut S {
        self.sink
    }

    /// Finish the adapter and return any deferred stack error.
    pub fn finish(&mut self) -> Result<(), Error> {
        if let Some(err) = self.error.take() {
            return Err(err);
        }
        if !self.layer_stack.is_empty() {
            return Err(Error::UnbalancedLayerStack);
        }
        Ok(())
    }

    fn set_error_once(&mut self, err: Error) {
        if self.error.is_none() {
            self.error = Some(err);
        }
    }

    fn shape_to_path(&self, shape: &impl kurbo::Shape) -> BezPath {
        shape.to_path(self.tolerance)
    }
}

impl<S> velato::RenderSink for ImagingSink<'_, S>
where
    S: PaintSink + ?Sized,
{
    fn push_layer(
        &mut self,
        blend: impl Into<peniko::BlendMode>,
        alpha: f32,
        transform: Affine,
        shape: &impl kurbo::Shape,
    ) {
        if self.error.is_some() {
            return;
        }
        let clip = ClipRef::fill(GeometryRef::OwnedPath(self.shape_to_path(shape)))
            .with_transform(transform);
        let group = GroupRef::new()
            .with_clip(clip)
            .with_composite(Composite::new(blend.into(), alpha.clamp(0.0, 1.0)));
        self.sink.push_group(group);
        self.layer_stack.push(LayerKind::Group);
    }

    fn push_clip_layer(&mut self, transform: Affine, shape: &impl kurbo::Shape) {
        if self.error.is_some() {
            return;
        }
        let clip = ClipRef::fill(GeometryRef::OwnedPath(self.shape_to_path(shape)))
            .with_transform(transform);
        self.sink.push_clip(clip);
        self.layer_stack.push(LayerKind::Clip);
    }

    fn pop_layer(&mut self) {
        if self.error.is_some() {
            return;
        }
        match self.layer_stack.pop() {
            Some(LayerKind::Clip) => self.sink.pop_clip(),
            Some(LayerKind::Group) => self.sink.pop_group(),
            None => self.set_error_once(Error::UnbalancedLayerStack),
        }
    }

    fn push_filter(
        &mut self,
        transform: Affine,
        effect: &velato::FilterEffect,
    ) -> velato::FilterLayerResult {
        if self.error.is_some() {
            return velato::FilterLayerResult::Unsupported;
        }
        let filter = match *effect {
            velato::FilterEffect::GaussianBlur {
                std_deviation,
                edge_mode,
            } => Filter::Blur {
                std_deviation_x: std_deviation.x,
                std_deviation_y: std_deviation.y,
                edge_mode: match edge_mode {
                    velato::BlurEdgeMode::Duplicate => EdgeMode::Duplicate,
                    velato::BlurEdgeMode::Wrap => EdgeMode::Wrap,
                },
            },
            velato::FilterEffect::DropShadow {
                color,
                offset,
                std_deviation,
            } => Filter::DropShadow {
                dx: offset.x,
                dy: offset.y,
                std_deviation_x: std_deviation,
                std_deviation_y: std_deviation,
                color,
            },
            velato::FilterEffect::Fill { color } => {
                let [r, g, b, opacity] = color.components;
                #[rustfmt::skip]
                let coefficients = [
                    0.0, 0.0, 0.0, 0.0,     r,
                    0.0, 0.0, 0.0, 0.0,     g,
                    0.0, 0.0, 0.0, 0.0,     b,
                    0.0, 0.0, 0.0, opacity, 0.0,
                ];
                Filter::ColorMatrix { coefficients }
            }
            velato::FilterEffect::Tint {
                black,
                white,
                amount,
            } => Filter::ColorMatrix {
                coefficients: tint_matrix(black, white, amount),
            },
        };
        self.sink.push_group(
            GroupRef::new()
                .with_filters(&[filter])
                .with_filter_transform(transform),
        );
        self.layer_stack.push(LayerKind::Group);
        velato::FilterLayerResult::Pushed
    }

    fn draw_image(&mut self, asset: &velato::model::ImageAsset, mut transform: Affine, alpha: f64) {
        if self.error.is_some() {
            return;
        }
        let Some(image) = self.images.and_then(|images| images.get(&asset.id)) else {
            return;
        };
        if let (Some(width), Some(height)) = (asset.width, asset.height)
            && width > 0.0
            && height > 0.0
            && image.width > 0
            && image.height > 0
        {
            let (w, h) = (f64::from(image.width), f64::from(image.height));
            let scale = (width / w).min(height / h);
            let offset = ((width - w * scale) * 0.5, (height - h * scale) * 0.5);
            transform *= Affine::translate(offset) * Affine::scale(scale);
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Peniko stores opacity as f32"
        )]
        let opacity = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let brush = peniko::ImageBrushRef::from(image).with_alpha(opacity);
        imaging::Painter::new(self.sink).draw_image(brush, transform);
    }

    fn draw(
        &mut self,
        stroke: Option<&velato::model::fixed::Stroke>,
        transform: Affine,
        brush: &velato::model::fixed::Brush,
        shape: &impl kurbo::Shape,
    ) {
        if self.error.is_some() {
            return;
        }
        let geometry = GeometryRef::OwnedPath(self.shape_to_path(shape));
        match stroke {
            Some(stroke) => self
                .sink
                .stroke(StrokeRef::new(geometry, stroke, brush).transform(transform)),
            None => self
                .sink
                .fill(FillRef::new(geometry, brush).transform(transform)),
        }
    }
}

fn tint_matrix(black: peniko::Color, white: peniko::Color, amount: f64) -> [f32; 20] {
    // Interpolate between the source RGB and the tint's black-to-white ramp.
    const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
    #[expect(
        clippy::cast_possible_truncation,
        reason = "Color coefficients use f32"
    )]
    let amount = amount.clamp(0.0, 1.0) as f32;
    let mut coefficients = [0.0; 20];
    let (rows, _) = coefficients.as_chunks_mut::<5>();
    for (channel, row) in rows[..3].iter_mut().enumerate() {
        let black = black.components[channel];
        let slope = (white.components[channel] - black) * amount;
        for (coefficient, weight) in row.iter_mut().zip(LUMA) {
            *coefficient = slope * weight;
        }
        row[channel] += 1.0 - amount;
        row[4] = black * amount;
    }
    coefficients[18] = 1.0;
    coefficients
}

/// Convenience methods for rendering Velato compositions into imaging sinks.
/// For raster image layers, use [`ImagingSink::with_images`] with [`velato::Renderer::try_append`].
pub trait RendererExt {
    /// Render and append a composition into an imaging sink.
    fn append_to_imaging<S>(
        &mut self,
        animation: &velato::Composition,
        frame: f64,
        transform: Affine,
        alpha: f64,
        sink: &mut S,
    ) -> Result<(), Error>
    where
        S: PaintSink + ?Sized;

    /// Render a composition into a freshly allocated [`imaging::record::Scene`].
    fn render_to_imaging_scene(
        &mut self,
        animation: &velato::Composition,
        frame: f64,
        transform: Affine,
        alpha: f64,
    ) -> Result<record::Scene, Error>;
}

impl RendererExt for velato::Renderer {
    fn append_to_imaging<S>(
        &mut self,
        animation: &velato::Composition,
        frame: f64,
        transform: Affine,
        alpha: f64,
        sink: &mut S,
    ) -> Result<(), Error>
    where
        S: PaintSink + ?Sized,
    {
        let mut sink = ImagingSink::new(sink);
        self.try_append(animation, frame, transform, alpha, &mut sink)
            .map_err(Error::Evaluation)?;
        sink.finish()
    }

    fn render_to_imaging_scene(
        &mut self,
        animation: &velato::Composition,
        frame: f64,
        transform: Affine,
        alpha: f64,
    ) -> Result<record::Scene, Error> {
        let mut scene = record::Scene::new();
        self.append_to_imaging(animation, frame, transform, alpha, &mut scene)?;
        Ok(scene)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::record::{Command, Scene};
    use kurbo::Rect;
    use peniko::{BlendMode, Brush, Color, Mix};

    #[test]
    fn imaging_sink_translates_clip_layers_and_draws() {
        let mut scene = Scene::new();
        {
            let mut sink = ImagingSink::new(&mut scene);
            velato::RenderSink::push_clip_layer(
                &mut sink,
                Affine::IDENTITY,
                &Rect::new(0.0, 0.0, 10.0, 10.0),
            );
            velato::RenderSink::draw(
                &mut sink,
                None,
                Affine::translate((2.0, 3.0)),
                &Brush::Solid(Color::WHITE),
                &Rect::new(0.0, 0.0, 4.0, 5.0),
            );
            velato::RenderSink::pop_layer(&mut sink);
            sink.finish().expect("balanced sink");
        }

        assert_eq!(scene.validate(), Ok(()));
        assert_eq!(scene.commands().len(), 3);
        assert!(matches!(scene.commands()[0], Command::PushClip(_)));
        assert!(matches!(scene.commands()[1], Command::Draw(_)));
        assert!(matches!(scene.commands()[2], Command::PopClip));
    }

    #[test]
    fn imaging_sink_translates_isolated_groups() {
        for (opacity, expected) in [(-0.5, 0.0), (0.5, 0.5), (1.5, 1.0)] {
            let mut scene = Scene::new();
            {
                let mut sink = ImagingSink::new(&mut scene);
                velato::RenderSink::push_layer(
                    &mut sink,
                    BlendMode::from(Mix::Multiply),
                    opacity,
                    Affine::translate((4.0, 6.0)),
                    &Rect::new(0.0, 0.0, 8.0, 9.0),
                );
                velato::RenderSink::pop_layer(&mut sink);
                sink.finish().expect("balanced sink");
            }

            assert_eq!(scene.validate(), Ok(()));
            let Command::PushGroup(group_id) = scene.commands()[0] else {
                panic!("expected push group");
            };
            let group = scene.group(group_id);
            assert_eq!(
                group.composite,
                Composite::new(BlendMode::from(Mix::Multiply), expected)
            );
            assert!(group.clip.is_some());
            assert!(matches!(scene.commands()[1], Command::PopGroup));
        }
    }

    #[test]
    fn imaging_sink_fits_resolved_images_in_the_authored_box() {
        use velato::RenderSink;

        let image = peniko::ImageData {
            data: peniko::Blob::new(std::sync::Arc::new([255_u8; 8])),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 2,
            height: 1,
        };
        let images = HashMap::from([(String::from("logo"), image.clone())]);
        let mut asset = velato::model::ImageAsset {
            id: String::from("missing"),
            width: Some(4.0),
            height: Some(4.0),
            directory: None,
            file_name: String::from("logo.png"),
            embedded: false,
        };
        let transform = Affine::scale(3.0);
        let mut scene = Scene::new();
        let mut sink = ImagingSink::new(&mut scene).with_images(&images);
        sink.draw_image(&asset, transform, 0.5);
        asset.id = String::from("logo");
        sink.draw_image(&asset, transform, 0.5);
        sink.finish().unwrap();

        let [Command::Draw(id)] = scene.commands() else {
            panic!("expected one resolved image");
        };
        assert_eq!(
            scene.draw_op(*id),
            &record::Draw::Fill {
                transform: transform * Affine::translate((0.0, 1.0)) * Affine::scale(2.0),
                shape: record::Geometry::Rect(Rect::new(0.0, 0.0, 2.0, 1.0)),
                fill_rule: peniko::Fill::NonZero,
                brush: Brush::Image(peniko::ImageBrush::new(image).with_alpha(0.5)).into(),
                brush_transform: None,
                anti_aliasing: imaging::AntiAliasing::Enabled,
                composite: Composite::default(),
            }
        );
    }

    #[test]
    fn imaging_sink_reports_unbalanced_layer_stack() {
        let mut scene = Scene::new();
        let mut sink = ImagingSink::new(&mut scene);
        velato::RenderSink::pop_layer(&mut sink);
        assert_eq!(sink.finish(), Err(Error::UnbalancedLayerStack));
    }

    #[test]
    fn renderer_ext_renders_default_composition_to_scene() {
        let mut renderer = velato::Renderer::new();
        let composition = velato::Composition::default();
        let scene = renderer
            .render_to_imaging_scene(&composition, 0.0, Affine::IDENTITY, 1.0)
            .expect("render scene");
        assert_eq!(scene.validate(), Ok(()));
        assert_eq!(scene.commands().len(), 2);
        assert!(matches!(scene.commands()[0], Command::PushClip(_)));
        assert!(matches!(scene.commands()[1], Command::PopClip));
    }

    #[test]
    fn renderer_ext_reports_evaluation_errors_without_recording_commands() {
        let mut renderer = velato::Renderer::new();
        let mut scene = Scene::new();
        let result = renderer.append_to_imaging(
            &velato::Composition::default(),
            f64::NAN,
            Affine::IDENTITY,
            1.0,
            &mut scene,
        );
        assert_eq!(
            result,
            Err(Error::Evaluation(velato::EvaluationError::NonFiniteTime))
        );
        assert!(
            scene.commands().is_empty(),
            "evaluation left commands in the sink"
        );
    }
}
