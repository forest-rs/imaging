// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::Error;
use imaging::render::ImageDataKey;
use peniko::ImageData;
use std::collections::VecDeque;
use std::sync::Arc;
use vello_common::TextureId;
use vello_common::paint::ImageSource;
use vello_common::pixmap::Pixmap;

#[derive(Debug)]
pub(crate) struct ImageTexture {
    pub(crate) id: TextureId,
    pub(crate) binding: ImageTextureBinding,
    pub(crate) may_have_transparency: bool,
}

#[derive(Debug)]
pub(crate) enum ImageTextureBinding {
    View(wgpu::TextureView),
    External {
        texture: wgpu::ExternalTexture,
        width: u32,
        height: u32,
    },
}

#[derive(Debug)]
pub(crate) struct ImageRegistry {
    next_id: u64,
    live: VecDeque<RegisteredImage>,
    bytes_used: u64,
    max_bytes: u64,
}

impl Default for ImageRegistry {
    fn default() -> Self {
        Self::new(64 * 1024 * 1024)
    }
}

impl ImageRegistry {
    pub(crate) fn new(max_bytes: u64) -> Self {
        Self {
            next_id: 0,
            live: VecDeque::new(),
            bytes_used: 0,
            max_bytes,
        }
    }

    // A texture keeps its ID across scenes and draw order changes. Luminance masks
    // allocate downwards from u64::MAX, so reserve the upper half for them.
    pub(crate) fn allocate_id(&mut self) -> TextureId {
        assert!(self.next_id < 1 << 63, "exhausted texture IDs");
        let id = TextureId(self.next_id);
        self.next_id += 1;
        id
    }

    pub(crate) fn begin_upload_session<'a>(
        &'a mut self,
        device: &'a wgpu::Device,
        queue: &'a wgpu::Queue,
    ) -> ImageUploadSession<'a> {
        // Retained scenes pin their textures even when the cache exceeds its budget.
        self.evict_unused(self.max_bytes);
        ImageUploadSession {
            registry: self,
            device,
            queue,
            pending: Vec::new(),
        }
    }

    fn evict_unused(&mut self, target_bytes: u64) {
        self.live.retain(|image| {
            if self.bytes_used > target_bytes && Arc::strong_count(&image.texture) == 1 {
                self.bytes_used -= image.bytes;
                false
            } else {
                true
            }
        });
    }

    pub(crate) fn clear(&mut self) {
        self.evict_unused(0);
    }
}

pub(crate) struct ImageUploadSession<'a> {
    registry: &'a mut ImageRegistry,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    pending: Vec<PendingUpload>,
}

struct PendingUpload {
    /// Cache entry to publish after recording succeeds, or `None` for a scene-owned upload.
    cache_entry: Option<RegisteredImage>,
    pixmap: Arc<Pixmap>,
    texture: wgpu::Texture,
}

impl ImageUploadSession<'_> {
    pub(crate) fn resolve_image(&mut self, data: &ImageData) -> Result<Arc<ImageTexture>, Error> {
        let key = ImageDataKey::from(data);
        if let Some(image) = self
            .pending
            .iter()
            .filter_map(|upload| upload.cache_entry.as_ref())
            .find(|image| image.key == key)
        {
            return Ok(Arc::clone(&image.texture));
        }
        if let Some(index) = self.registry.live.iter().position(|image| image.key == key) {
            let image = self.registry.live.remove(index).unwrap();
            let texture = Arc::clone(&image.texture);
            self.registry.live.push_back(image);
            return Ok(texture);
        }

        let limit = self
            .device
            .limits()
            .max_texture_dimension_2d
            .min(u32::from(u16::MAX));
        if data.width == 0 || data.height == 0 || data.width > limit || data.height > limit {
            return Err(Error::UnsupportedImageBrush);
        }
        if !matches!(
            data.format,
            peniko::ImageFormat::Rgba8 | peniko::ImageFormat::Bgra8
        ) || data.format.size_in_bytes(data.width, data.height) != Some(data.data.len())
        {
            return Err(Error::UnsupportedImageBrush);
        }
        let ImageSource::Pixmap(pixmap) = ImageSource::from_peniko_image_data(data) else {
            unreachable!("peniko image conversion always produces a pixmap");
        };
        let (image, texture) = self.create_texture(&pixmap, "imaging_vello_gpu inline image");
        self.pending.push(PendingUpload {
            cache_entry: Some(RegisteredImage {
                key,
                texture: Arc::clone(&image),
                bytes: u64::from(data.width) * u64::from(data.height) * 4,
            }),
            pixmap,
            texture,
        });
        Ok(image)
    }

    /// Upload a premultiplied pixmap that only the recording scene references.
    ///
    /// Unlike [`Self::resolve_image`], the texture is not published to the renderer's image
    /// cache because the pixmap has no stable identity. It is released with the scene.
    pub(crate) fn upload_scene_pixmap(&mut self, pixmap: Arc<Pixmap>) -> Option<Arc<ImageTexture>> {
        let limit = self.device.limits().max_texture_dimension_2d;
        let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        if width == 0 || height == 0 || width > limit || height > limit {
            return None;
        }
        let (image, texture) = self.create_texture(&pixmap, "imaging_vello_gpu bitmap glyph");
        self.pending.push(PendingUpload {
            cache_entry: None,
            pixmap,
            texture,
        });
        Some(image)
    }

    fn create_texture(
        &mut self,
        pixmap: &Pixmap,
        label: &'static str,
    ) -> (Arc<ImageTexture>, wgpu::Texture) {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: u32::from(pixmap.width()),
                height: u32::from(pixmap.height()),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let image = Arc::new(ImageTexture {
            id: self.registry.allocate_id(),
            binding: ImageTextureBinding::View(
                texture.create_view(&wgpu::TextureViewDescriptor::default()),
            ),
            may_have_transparency: pixmap.may_have_transparency(),
        });
        (image, texture)
    }

    /// Submit uploads and publish cache entries only after recording succeeds.
    pub(crate) fn finish(self) {
        if self.pending.is_empty() {
            return;
        }
        for PendingUpload {
            cache_entry,
            pixmap,
            texture,
        } in self.pending
        {
            self.queue.write_texture(
                texture.as_image_copy(),
                pixmap.data_as_u8_slice(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(texture.width() * 4),
                    rows_per_image: None,
                },
                texture.size(),
            );
            if let Some(image) = cache_entry {
                self.registry.bytes_used += image.bytes;
                self.registry.live.push_back(image);
            }
        }
        self.queue.submit([]);
    }
}

#[derive(Debug)]
struct RegisteredImage {
    key: ImageDataKey,
    texture: Arc<ImageTexture>,
    bytes: u64,
}
