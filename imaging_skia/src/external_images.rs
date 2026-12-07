// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{filter_graph, ganesh::GaneshBackend};
use crate::Error;
use imaging::filter::{FilterEffects, FilterPrimitiveKind};
use imaging::record::{Command, Draw, Scene};
use imaging::{Brush, ExternalImage, Image, ImageBrush};
use imaging_wgpu::{TextureImageError, validate_image_texture};
use peniko::ImageAlphaType;
use skia_safe as sk;
use std::collections::HashMap;
use std::future::Future;
use std::task::{Context, Poll, Waker};

pub(super) type ExternalTextures = HashMap<ExternalImage, wgpu::Texture>;

pub(super) const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "ios"));

pub(super) fn validate_binding(
    image: &ExternalImage,
    texture: &wgpu::Texture,
) -> Result<(), TextureImageError> {
    if !SUPPORTED {
        return Err(TextureImageError::UnsupportedBackend);
    }
    validate_image_texture(image, texture)?;
    if !matches!(
        texture.format(),
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
    ) {
        return Err(TextureImageError::UnsupportedFormat);
    }
    if image.alpha_type() != ImageAlphaType::AlphaPremultiplied {
        return Err(TextureImageError::UnsupportedAlphaType);
    }
    if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) {
        return Err(TextureImageError::InvalidTexture(
            "Skia external images require COPY_SRC usage",
        ));
    }
    Ok(())
}

pub(super) fn scene_bindings(
    scene: &Scene,
    bindings: &ExternalTextures,
) -> Result<ExternalTextures, Error> {
    let mut used = ExternalTextures::new();
    collect_bindings(scene, bindings, &mut used)?;
    Ok(used)
}

fn collect_bindings(
    scene: &Scene,
    bindings: &ExternalTextures,
    used: &mut ExternalTextures,
) -> Result<(), Error> {
    for command in scene.commands() {
        match *command {
            Command::Draw(id) => {
                let brush = match scene.draw_op(id) {
                    Draw::Fill { brush, .. } | Draw::Stroke { brush, .. } => brush,
                    Draw::GlyphRun(run) => &run.brush,
                    Draw::BlurredRoundedRect(_) => continue,
                };
                if let Brush::Image(ImageBrush {
                    image: Image::External(image),
                    ..
                }) = brush
                    && !used.contains_key(image)
                {
                    if !SUPPORTED {
                        return Err(Error::UnsupportedExternalImage);
                    }
                    let texture = bindings
                        .get(image)
                        .ok_or_else(|| Error::UnboundImage(image.clone()))?;
                    used.insert(image.clone(), texture.clone());
                }
            }
            Command::PushGroup(id) => {
                let group = scene.group(id);
                if let Some(mask) = &group.mask {
                    collect_bindings(&scene.mask(mask.mask).scene, bindings, used)?;
                }
                if let FilterEffects::Graph(graph) = &group.filters
                    && !filter_graph::sk_rect(graph.region)?.is_empty()
                {
                    let needed = filter_graph::needed_primitives(graph)?;
                    for (primitive, needed) in graph.primitives.iter().zip(needed) {
                        let bounds = primitive
                            .subregion
                            .unwrap_or(graph.region)
                            .intersect(graph.region);
                        if needed
                            && !filter_graph::sk_rect(bounds)?.is_empty()
                            && let FilterPrimitiveKind::Image { scene } = &primitive.kind
                        {
                            collect_bindings(scene, bindings, used)?;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn snapshot_images(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    backend: &mut GaneshBackend,
    textures: &ExternalTextures,
) -> Result<HashMap<ExternalImage, sk::Image>, Error> {
    if textures.is_empty() {
        return Ok(HashMap::new());
    }

    // These private textures are filled once and never written again. In particular, Skia
    // cannot cache an image backed by mutable caller-owned pixels across submissions.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("imaging_skia external image copies"),
    });
    let copies: Vec<_> = textures
        .iter()
        .map(|(image, source)| {
            let size = source.size();
            let copy = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("imaging_skia external image snapshot"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: source.dimension(),
                format: source.format(),
                usage: wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            encoder.copy_texture_to_texture(source.as_image_copy(), copy.as_image_copy(), size);
            (image.clone(), copy)
        })
        .collect();
    queue.submit([encoder.finish()]);

    // The native wgpu error scope resolves as soon as it is popped. Its validation includes
    // cross-device and destroyed textures, which cannot be checked through texture metadata.
    let mut error = std::pin::pin!(scope.pop());
    match error.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(None) => {}
        Poll::Ready(Some(error)) => return Err(Error::CopyExternalImage(error)),
        Poll::Pending => return Err(Error::Internal("external image validation did not finish")),
    }

    // Ganesh uses the same Metal queue. The temporary image retains the native texture
    // after its surface is dropped and needs no additional GPU copy.
    copies
        .into_iter()
        .map(|(image, copy)| {
            let mut surface = backend.wrap_texture(&copy)?;
            let snapshot = surface.make_temporary_image().ok_or(Error::Internal(
                "could not make a Skia external image snapshot",
            ))?;
            Ok((image, snapshot))
        })
        .collect()
}
