// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render the complete mask before mapping its composited color to coverage.

use crate::{Error, VelloHybridRendererState, VelloHybridScene, wgpu_support::create_texture};
use imaging::MaskColorSpace;
use vello_common::TextureId;
use vello_gpu::{RenderOptions, RenderTarget, TextureBindings};

#[derive(Debug)]
pub(crate) struct LuminanceMask {
    pub(crate) native: vello_gpu::Scene,
    pub(crate) color_space: MaskColorSpace,
}

impl LuminanceMask {
    // Ordinary images grow from zero. Mask references must stay valid when
    // recording more images after a masked group.
    pub(crate) fn texture_id(index: usize) -> TextureId {
        TextureId(u64::MAX - index as u64)
    }
}

#[derive(Debug, Default)]
pub(crate) struct LuminancePass {
    srgb: Option<wgpu::RenderPipeline>,
    linear: Option<wgpu::RenderPipeline>,
}

impl VelloHybridRendererState {
    pub(super) fn encode_masks(
        &mut self,
        scene: &VelloHybridScene,
        encoder: &mut wgpu::CommandEncoder,
        bindings: &mut TextureBindings,
    ) -> Result<(), Error> {
        let width = u32::from(scene.width());
        let height = u32::from(scene.height());
        if width.min(height) == 0
            || width.max(height) > self.device.limits().max_texture_dimension_2d
        {
            return Err(Error::UnsupportedMask);
        }
        let surface = || {
            create_texture(&self.device, width, height)
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let color = surface();
        // A mask can reference earlier masks. Each result stays bound for the
        // rest of this render, but all passes share the same scratch surface.
        for (index, mask) in scene.masks.iter().enumerate() {
            self.renderer
                .render(
                    &mask.native,
                    &mut self.resources,
                    encoder,
                    RenderTarget {
                        view: &color,
                        depth_view: None,
                    },
                    bindings,
                    RenderOptions::default(),
                )
                .map_err(Error::Render)?;
            let output = surface();
            let (slot, entry) = match mask.color_space {
                MaskColorSpace::Srgb => (&mut self.luminance.srgb, "srgb"),
                MaskColorSpace::LinearSrgb => (&mut self.luminance.linear, "linear_srgb"),
            };
            let pipeline = slot.get_or_insert_with(|| create_pipeline(&self.device, entry));
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mask color"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color),
                }],
            });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("luminance to alpha"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &output,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
            }
            bindings.insert(LuminanceMask::texture_id(index), output);
        }
        Ok(())
    }
}

fn create_pipeline(device: &wgpu::Device, entry: &str) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::include_wgsl!("luminance.wgsl"));
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("luminance to alpha"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("fullscreen"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
        }),
        primitive: wgpu::PrimitiveState::default(),
        multisample: wgpu::MultisampleState::default(),
        depth_stencil: None,
        multiview_mask: None,
        cache: None,
    })
}
