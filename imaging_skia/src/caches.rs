// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use skia_safe as sk;

use super::text::SkiaFontCache;
use crate::Error;
use imaging::{ExternalImage, ImageRef};
use peniko::{ImageAlphaType, ImageData, ImageFormat};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ImageCacheKey {
    blob_id: u64,
    format: core::mem::Discriminant<ImageFormat>,
    alpha_type: core::mem::Discriminant<ImageAlphaType>,
    width: u32,
    height: u32,
}

impl ImageCacheKey {
    fn new(image: &ImageData) -> Self {
        Self {
            blob_id: image.data.id(),
            format: core::mem::discriminant(&image.format),
            alpha_type: core::mem::discriminant(&image.alpha_type),
            width: image.width,
            height: image.height,
        }
    }
}

#[derive(Clone, Debug)]
struct CachedImage {
    key: ImageCacheKey,
    image: sk::Image,
    bytes: usize,
}

#[derive(Debug)]
pub(super) struct ImageCache {
    bytes_used: usize,
    max_bytes: usize,
    entries: VecDeque<CachedImage>,
}

impl ImageCache {
    fn new(max_bytes: usize) -> Self {
        Self {
            bytes_used: 0,
            max_bytes,
            entries: VecDeque::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.bytes_used = 0;
        self.entries.clear();
    }

    fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes;
        self.evict_to_budget();
    }

    fn touch(&mut self, index: usize) {
        if index + 1 == self.entries.len() {
            return;
        }
        if let Some(entry) = self.entries.remove(index) {
            self.entries.push_back(entry);
        }
    }

    pub(super) fn evict_to_budget(&mut self) {
        while self.bytes_used > self.max_bytes {
            let Some(oldest) = self.entries.pop_front() else {
                break;
            };
            self.bytes_used = self.bytes_used.saturating_sub(oldest.bytes);
        }
    }

    pub(super) fn get_or_create(&mut self, image: &ImageData) -> Option<sk::Image> {
        let key = ImageCacheKey::new(image);
        if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
            let cached = self.entries.get(index)?.image.clone();
            self.touch(index);
            return Some(cached);
        }

        let cached = CachedImage {
            key,
            image: make_skia_image_from_peniko(image)?,
            bytes: image
                .format
                .size_in_bytes(image.width, image.height)
                .unwrap_or_else(|| image.data.data().len()),
        };
        let image = cached.image.clone();
        self.bytes_used = self.bytes_used.saturating_add(cached.bytes);
        self.entries.push_back(cached);
        self.evict_to_budget();
        Some(image)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new(64 * 1024 * 1024)
    }
}

/// Shared cache bundle for Skia renderers.
///
/// This exists so renderer construction does not grow a new constructor every time more shareable
/// Skia state is introduced.
#[derive(Clone, Debug, Default)]
pub struct SkiaCaches {
    font_cache: SkiaFontCache,
    image_cache: Rc<RefCell<ImageCache>>,
}

impl SkiaCaches {
    /// Create a cache bundle with fresh default caches.
    #[must_use]
    pub fn new() -> Self {
        Self {
            font_cache: SkiaFontCache::new(),
            image_cache: Rc::new(RefCell::new(ImageCache::default())),
        }
    }

    /// Replace the shared font cache in this bundle.
    #[must_use]
    pub fn with_font_cache(mut self, font_cache: SkiaFontCache) -> Self {
        self.font_cache = font_cache;
        self
    }

    pub(super) fn font_cache(&self) -> SkiaFontCache {
        self.font_cache.clone()
    }

    pub(super) fn image_cache(&self) -> Rc<RefCell<ImageCache>> {
        Rc::clone(&self.image_cache)
    }

    pub(super) fn clear(&self) {
        self.font_cache.clear();
        self.image_cache.borrow_mut().clear();
    }

    pub(super) fn set_image_cache_total_bytes_limit(&self, limit: usize) {
        self.image_cache.borrow_mut().set_max_bytes(limit);
    }
}

/// Configurable cache and resource budgets for Skia-backed rendering.
///
/// These limits are applied through Skia's process-global `graphics` cache settings when a
/// renderer is constructed from [`SkiaConfig`]. If multiple renderers apply different cache
/// configs, the most recently constructed renderer wins for Skia's global resource limits.
#[derive(Clone, Copy, Debug)]
pub struct SkiaCacheConfig {
    /// Maximum number of entries Skia keeps in its global font cache.
    pub font_cache_count_limit: i32,
    /// Maximum number of cached typefaces Skia keeps globally.
    pub typeface_cache_count_limit: i32,
    /// Maximum number of bytes Skia keeps in its global resource cache.
    pub resource_cache_total_bytes_limit: usize,
    /// Maximum size of a single entry in Skia's global resource cache.
    pub resource_cache_single_allocation_byte_limit: Option<usize>,
    /// Maximum number of bytes retained by the shared realized-image cache.
    pub image_cache_total_bytes_limit: usize,
}

impl Default for SkiaCacheConfig {
    fn default() -> Self {
        Self {
            font_cache_count_limit: 100,
            typeface_cache_count_limit: 100,
            resource_cache_total_bytes_limit: 10 * 1024 * 1024,
            resource_cache_single_allocation_byte_limit: None,
            image_cache_total_bytes_limit: 64 * 1024 * 1024,
        }
    }
}

impl SkiaCacheConfig {
    /// Create cache budgets with the default limits.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Override the Skia global font-cache entry limit.
    #[must_use]
    pub fn with_font_cache_count_limit(mut self, limit: i32) -> Self {
        self.font_cache_count_limit = limit;
        self
    }

    /// Override the Skia global typeface-cache entry limit.
    #[must_use]
    pub fn with_typeface_cache_count_limit(mut self, limit: i32) -> Self {
        self.typeface_cache_count_limit = limit;
        self
    }

    /// Override the Skia global resource-cache byte limit.
    #[must_use]
    pub fn with_resource_cache_total_bytes_limit(mut self, limit: usize) -> Self {
        self.resource_cache_total_bytes_limit = limit;
        self
    }

    /// Override the Skia global single-allocation resource-cache byte limit.
    #[must_use]
    pub fn with_resource_cache_single_allocation_byte_limit(
        mut self,
        limit: Option<usize>,
    ) -> Self {
        self.resource_cache_single_allocation_byte_limit = limit;
        self
    }

    /// Override the shared realized-image cache byte limit.
    #[must_use]
    pub fn with_image_cache_total_bytes_limit(mut self, limit: usize) -> Self {
        self.image_cache_total_bytes_limit = limit;
        self
    }

    pub(super) fn apply(self) {
        sk::graphics::set_font_cache_count_limit(self.font_cache_count_limit);
        sk::graphics::set_typeface_cache_count_limit(self.typeface_cache_count_limit);
        sk::graphics::set_resource_cache_total_bytes_limit(self.resource_cache_total_bytes_limit);
        sk::graphics::set_resource_cache_single_allocation_byte_limit(
            self.resource_cache_single_allocation_byte_limit,
        );
    }
}

/// Shared renderer configuration for Skia backends.
///
/// This groups shareable renderer state and cache budgets so construction stays stable as Skia
/// grows more configurable over time.
#[derive(Clone, Debug, Default)]
pub struct SkiaConfig {
    pub(super) caches: SkiaCaches,
    pub(super) cache_config: SkiaCacheConfig,
}

impl SkiaConfig {
    /// Create renderer configuration with fresh default caches and cache budgets.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the shared caches in this config.
    #[must_use]
    pub fn with_caches(mut self, caches: SkiaCaches) -> Self {
        self.caches = caches;
        self
    }

    /// Replace the cache budgets in this config.
    #[must_use]
    pub fn with_cache_config(mut self, cache_config: SkiaCacheConfig) -> Self {
        self.cache_config = cache_config;
        self
    }
}

#[derive(Clone, Default)]
pub(super) struct ImageSources {
    pub(super) raster: Option<Rc<RefCell<ImageCache>>>,
    pub(super) external: Option<Rc<HashMap<ExternalImage, sk::Image>>>,
}

impl ImageSources {
    pub(super) fn resolve(&self, image: ImageRef<'_>) -> Result<sk::Image, Error> {
        match image {
            ImageRef::Raster(image) => match &self.raster {
                Some(cache) => cache.borrow_mut().get_or_create(image),
                None => make_skia_image_from_peniko(image),
            }
            .ok_or(Error::Internal("invalid image brush")),
            ImageRef::External(image) => self
                .external
                .as_ref()
                .ok_or(Error::UnsupportedExternalImage)?
                .get(image)
                .cloned()
                .ok_or_else(|| Error::UnboundImage(image.clone())),
        }
    }
}

fn make_skia_image_from_peniko(image: &ImageData) -> Option<sk::Image> {
    let color_type = match image.format {
        ImageFormat::Rgba8 => sk::ColorType::RGBA8888,
        ImageFormat::Bgra8 => sk::ColorType::BGRA8888,
        _ => return None,
    };
    let alpha_type = match image.alpha_type {
        ImageAlphaType::Alpha => sk::AlphaType::Unpremul,
        ImageAlphaType::AlphaPremultiplied => sk::AlphaType::Premul,
    };
    let info = sk::ImageInfo::new(
        (
            i32::try_from(image.width).ok()?,
            i32::try_from(image.height).ok()?,
        ),
        color_type,
        alpha_type,
        None,
    );
    let row_bytes = image.format.size_in_bytes(image.width, 1)?;
    sk::images::raster_from_data(&info, sk::Data::new_copy(image.data.data()), row_bytes)
}
