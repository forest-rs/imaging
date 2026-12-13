// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Portable `.imgscene` archive I/O for [`imaging`] scenes.
//!
//! `imaging_scene_io` keeps serialization and resource-packaging policy out of core `imaging`.
//! The v1 format uses a ZIP container. Archives are built from the semantic paint stream by replaying a [`record::Scene`] into an
//! internal serializer sink, then storing:
//!
//! - `manifest.json` with resource metadata
//! - `scene.json` with semantic commands referencing resource IDs
//! - `fonts/*` raw font blobs, with optional face extraction and glyph subsetting
//! - `images/*` PNG-encoded image resources
//!
//! The archive format preserves scene semantics rather than the exact private table layout of
//! [`record::Scene`]. Unused retained payloads that are not observable through replay are not part
//! of the archive.
//!
//! Capture records the frame dimensions for replay and preserves the original font bytes and face
//! indices.
//!
//! # Basic Use
//!
//! ```rust
//! use imaging::{Painter, record};
//! use imaging_scene_io::SceneArchive;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::Color;
//!
//! let mut scene = record::Scene::new();
//! {
//!     let mut painter = Painter::new(&mut scene);
//!     painter.fill_rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::from_rgb8(0x12, 0x34, 0x56));
//! }
//!
//! let archive = SceneArchive::capture(&scene, 64, 64)?;
//! let rebuilt = archive.to_scene()?;
//! assert_eq!(scene, rebuilt);
//! # Ok::<(), imaging_scene_io::SceneArchiveError>(())
//! ```
//!
//! # Zip Roundtrip
//!
//! ```rust
//! use imaging::{Painter, record};
//! use imaging_scene_io::SceneArchive;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::Color;
//!
//! let mut scene = record::Scene::new();
//! {
//!     let mut painter = Painter::new(&mut scene);
//!     painter.fill_rect(Rect::new(0.0, 0.0, 32.0, 24.0), Color::from_rgb8(0xaa, 0x44, 0x11));
//! }
//!
//! let archive = SceneArchive::capture(&scene, 32, 24)?;
//! let mut bytes = std::io::Cursor::new(Vec::new());
//! archive.write_to(&mut bytes)?;
//! bytes.set_position(0);
//! let decoded = SceneArchive::read_from(bytes)?;
//! let rebuilt = decoded.to_scene()?;
//! assert_eq!(scene, rebuilt);
//! # Ok::<(), imaging_scene_io::SceneArchiveError>(())
//! ```
//!
//! The `imaging replay` command from `imaging_cli` renders an archive to PNG.
//!
//! ```text
//! cargo run -p imaging_cli -- replay scene.imgscene out.png
//! ```

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::fmt;
use std::io::{Read, Seek, Write};

use image::codecs::png::PngEncoder;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, Limits};
use imaging::filter::{FilterEffects, FilterEffectsRef, FilterPrimitiveKind};
use imaging::record;
use imaging::render::ImageDataKey;
use imaging::{
    BlurredRoundedRect, Brush, BrushRef, ClipRef, ContextRef, ExternalImage, FillRef, GlyphRunRef,
    GlyphTextRef, GroupRef, ImageRef, PaintSink, StrokeRef,
};
use peniko::{Blob, FontData, ImageBrush, ImageData, ImageFormat};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

mod budget;
mod font_writer;
mod format;
mod inspect;

pub use inspect::{
    ArchiveSummary, ArchivedBrush, ArchivedContext, ArchivedDraw, ArchivedDrawKind, ArchivedMask,
    ArchivedResource, ArchivedResourceKind,
};

use budget::{ArchiveBudget, MAX_ARCHIVE_BYTES};
use font_writer::FontWriter;
use format::{
    AppliedMaskDto, BlurredRoundedRectDto, CommandDto, ContextDto, DrawDto, FilterDto,
    FilterGraphDto, FiltersDto, FontMetadata, FontResourceId, GeometryDto, GlyphDto, GlyphRunDto,
    GroupDto, ImageMetadata, ResourceEntry, ResourceId, ResourceKind, ResourceManifest,
    SceneDocument, SerializableBrush, SerializableScene, SubsceneId,
};

/// A portable serialized scene archive with externalized font and image resources.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneArchive {
    manifest: ResourceManifest,
    scene: SceneDocument,
    fonts: Vec<Vec<u8>>,
    images: Vec<Vec<u8>>,
}

/// Serialization-time options for scene archives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerializeConfig {
    subset_fonts: bool,
    source_text: bool,
}

impl Default for SerializeConfig {
    fn default() -> Self {
        Self {
            subset_fonts: false,
            source_text: true,
        }
    }
}

impl SerializeConfig {
    /// Create a config with default archive-writing behavior.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep the original strings and cluster mappings provided by glyph runs.
    ///
    /// Defaults to `true`, including for masks, patterns and filter images.
    /// This controls only the source text attachment. Glyphs, images, fonts
    /// and diagnostic labels can still reveal the contents of a drawing.
    #[must_use]
    pub fn with_source_text(mut self, include: bool) -> Self {
        self.source_text = include;
        self
    }

    /// Capture a frame with these serialization options.
    pub fn capture(
        &self,
        scene: &record::Scene,
        width: u32,
        height: u32,
    ) -> Result<SceneArchive, SceneArchiveError> {
        self.capture_with_images(scene, width, height, |_| None)
    }

    /// Capture a frame with these options and a snapshot for each live image.
    /// See [`SceneArchive::capture_with_images`] for snapshot requirements.
    pub fn capture_with_images(
        &self,
        scene: &record::Scene,
        width: u32,
        height: u32,
        mut snapshot: impl FnMut(&ExternalImage) -> Option<ImageData>,
    ) -> Result<SceneArchive, SceneArchiveError> {
        replay_dimensions(width, height)?;
        SceneArchive::encode(scene, Some([width, height]), self.clone(), &mut snapshot)
    }

    /// Set whether to subset fonts to referenced glyph IDs. Defaults to `false`.
    ///
    /// Eligible collection faces become standalone fonts and retain their glyph IDs. The archive
    /// keeps the original font when subsetting is unavailable or does not save space. A backend
    /// may rasterize a subset differently from the original, even for the same glyph ID.
    #[must_use]
    pub fn with_subset_fonts(mut self, subset_fonts: bool) -> Self {
        self.subset_fonts = subset_fonts;
        self
    }
}

/// Check the frame dimensions supported by the capture and CPU replay workflow.
///
/// A frame must have nonzero dimensions that fit in `u16` and at most 128 Mi pixels.
/// The pixel budget bounds the output image and the renderer's backing surface.
pub fn replay_dimensions(width: u32, height: u32) -> Result<(u32, u32), SceneArchiveError> {
    const MAX_PIXELS: u64 = 128 * 1024 * 1024;

    let invalid = || SceneArchiveError::InvalidFrameSize { width, height };
    let pixel_count = u64::from(width) * u64::from(height);
    if pixel_count == 0
        || pixel_count > MAX_PIXELS
        || width > u32::from(u16::MAX)
        || height > u32::from(u16::MAX)
    {
        return Err(invalid());
    }
    Ok((width, height))
}

impl SceneArchive {
    /// Capture a valid drawing for replay at the given pixel dimensions.
    ///
    /// See [`replay_dimensions`] for the supported sizes. For live images, use
    /// [`Self::capture_with_images`]. Glyph source text is preserved when present.
    /// To omit it, use [`SerializeConfig::with_source_text`] before [`SerializeConfig::capture`].
    pub fn capture(
        scene: &record::Scene,
        width: u32,
        height: u32,
    ) -> Result<Self, SceneArchiveError> {
        Self::capture_with_images(scene, width, height, |_| None)
    }

    /// Capture a drawing with immutable snapshots of its live external images.
    ///
    /// The callback runs once per referenced handle, including images in patterns, masks and filters.
    /// Provide the raster pixels that were available to the captured frame. The snapshot must
    /// match the handle's dimensions and alpha encoding. A missing snapshot fails the capture.
    pub fn capture_with_images(
        scene: &record::Scene,
        width: u32,
        height: u32,
        snapshot: impl FnMut(&ExternalImage) -> Option<ImageData>,
    ) -> Result<Self, SceneArchiveError> {
        SerializeConfig::default().capture_with_images(scene, width, height, snapshot)
    }

    /// Return the recorded pixel dimensions, if the archive specifies them.
    #[must_use]
    pub fn frame_size(&self) -> Option<[u32; 2]> {
        self.manifest.frame_size
    }

    /// Archive a scene without specifying a replay size.
    ///
    /// Use [`Self::capture`] for an archive that the player can open with its original dimensions.
    pub fn from_scene(scene: &record::Scene) -> Result<Self, SceneArchiveError> {
        Self::from_scene_with_config(scene, &SerializeConfig::default())
    }

    /// Archive a scene without a replay size, using explicit serialization options.
    pub fn from_scene_with_config(
        scene: &record::Scene,
        config: &SerializeConfig,
    ) -> Result<Self, SceneArchiveError> {
        Self::encode(scene, None, config.clone(), &mut |_| None)
    }

    fn encode(
        scene: &record::Scene,
        frame_size: Option<[u32; 2]>,
        config: SerializeConfig,
        snapshot: &mut SnapshotSource<'_>,
    ) -> Result<Self, SceneArchiveError> {
        check_source_depth(scene, 0)?;
        scene.validate().map_err(SceneArchiveError::InvalidScene)?;
        let mut collector = ResourceCollector::new(config, snapshot);
        let scene = encode_scene(scene, &mut collector)?;
        Ok(collector.finish(scene, frame_size))
    }

    /// Reconstruct a retained [`record::Scene`] from this archive.
    ///
    /// This rebuilds the retained scene through public `imaging::record` APIs and validates the
    /// result before returning it.
    pub fn to_scene(&self) -> Result<record::Scene, SceneArchiveError> {
        let mut decoder = SceneDecoder {
            resources: LoadedResources::from_archive(self)?,
            subscenes: self.scene.subscenes.iter().map(Some).collect(),
        };
        let scene = decode_scene(&self.scene.root, &mut decoder, 0)?;
        scene.validate().map_err(SceneArchiveError::InvalidScene)?;
        Ok(scene)
    }

    /// Write this archive as a zip file to `writer`.
    ///
    /// The zip contains:
    /// - `manifest.json`
    /// - `scene.json`
    /// - externalized `fonts/*` blobs
    /// - externalized PNG images under `images/*`
    pub fn write_to<W>(&self, writer: W) -> Result<(), SceneArchiveError>
    where
        W: Write + Seek,
    {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut zip = ZipWriter::new(writer);
        let mut budget = ArchiveBudget::new(MAX_ARCHIVE_BYTES);

        write_json_file(
            &mut zip,
            options,
            &mut budget,
            "manifest.json",
            &self.manifest,
        )?;
        write_json_file(&mut zip, options, &mut budget, "scene.json", &self.scene)?;

        for metadata in &self.manifest.fonts {
            let index = resource_index(ResourceKind::Font, metadata.entry.id, self.fonts.len())?;
            budget.charge(self.fonts[index].len() as u64)?;
            zip.start_file(&metadata.entry.path, options)?;
            zip.write_all(&self.fonts[index])?;
        }

        for metadata in &self.manifest.images {
            let index = resource_index(ResourceKind::Image, metadata.entry.id, self.images.len())?;
            budget.charge(self.images[index].len() as u64)?;
            let png = encode_png(
                &self.images[index],
                metadata.width,
                metadata.height,
                metadata.format,
            )?;
            zip.start_file(&metadata.entry.path, options)?;
            budget.charge(png.len() as u64)?;
            zip.write_all(&png)?;
        }

        zip.finish()?.flush()?;
        Ok(())
    }

    /// Read an archive from a zip file.
    ///
    /// This verifies the declared size and hash of each resource. Expanded ZIP entries and
    /// decoded raster pixels share a 512 MiB budget.
    pub fn read_from<R>(reader: R) -> Result<Self, SceneArchiveError>
    where
        R: Read + Seek,
    {
        Self::read_with_budget(reader, ArchiveBudget::new(MAX_ARCHIVE_BYTES))
    }

    fn read_with_budget<R: Read + Seek>(
        reader: R,
        mut budget: ArchiveBudget,
    ) -> Result<Self, SceneArchiveError> {
        let mut zip = ZipArchive::new(reader)?;
        let mut manifest: ResourceManifest =
            serde_json::from_slice(&budget.read_entry(&mut zip, "manifest.json", None)?)?;
        if manifest.version != ResourceManifest::VERSION {
            return Err(SceneArchiveError::UnsupportedVersion(manifest.version));
        }
        if let Some([width, height]) = manifest.frame_size {
            replay_dimensions(width, height)?;
        }
        manifest.fonts.sort_unstable_by_key(|font| font.entry.id.0);
        manifest
            .images
            .sort_unstable_by_key(|image| image.entry.id.0);
        check_resource_table(
            ResourceKind::Font,
            manifest.fonts.iter().map(|font| &font.entry),
        )?;
        check_resource_table(
            ResourceKind::Image,
            manifest.images.iter().map(|image| &image.entry),
        )?;
        let scene: SceneDocument =
            serde_json::from_slice(&budget.read_entry(&mut zip, "scene.json", None)?)?;

        let mut fonts = vec![Vec::new(); manifest.fonts.len()];
        for metadata in &manifest.fonts {
            let bytes = budget.read_entry(
                &mut zip,
                &metadata.entry.path,
                Some(metadata.entry.size as u64),
            )?;
            verify_hash(&metadata.entry, &bytes)?;
            let index = resource_index(ResourceKind::Font, metadata.entry.id, fonts.len())?;
            fonts[index] = bytes;
        }

        let mut images = vec![Vec::new(); manifest.images.len()];
        for metadata in &manifest.images {
            let raw = read_image(&mut zip, metadata, &mut budget)?;
            verify_hash(&metadata.entry, &raw)?;
            let index = resource_index(ResourceKind::Image, metadata.entry.id, images.len())?;
            images[index] = raw;
        }

        Ok(Self {
            manifest,
            scene,
            fonts,
            images,
        })
    }
}

/// Errors returned when reading, writing, or reconstructing a [`SceneArchive`].
#[derive(Debug)]
#[non_exhaustive]
pub enum SceneArchiveError {
    /// An I/O operation failed.
    Io(std::io::Error),
    /// Zip archive parsing or writing failed.
    Zip(zip::result::ZipError),
    /// JSON encoding or decoding failed.
    Json(serde_json::Error),
    /// Image encoding or decoding failed.
    Image(image::ImageError),
    /// The archive format version is not supported.
    UnsupportedVersion(u32),
    /// The archive referenced a resource ID outside the available resource table.
    MissingResource {
        /// Resource table name.
        resource: &'static str,
        /// Missing resource ID.
        id: u32,
    },
    /// A resource table has a duplicate or invalid ID or an entry of the wrong kind.
    InvalidResourceTable {
        /// Archive path of the invalid entry.
        path: String,
    },
    /// The archive exceeded its expanded data budget.
    ArchiveTooLarge {
        /// Maximum combined size of expanded entries and decoded raster pixels.
        limit: u64,
    },
    /// An entry's byte length did not match its declared size.
    ResourceSizeMismatch {
        /// Archive path of the mismatched entry.
        path: String,
    },
    /// A resource's raw content did not match its declared hash.
    ResourceHashMismatch {
        /// Archive path of the mismatched resource.
        path: String,
    },
    /// Image pixel data did not match the declared dimensions and format.
    InvalidImageData {
        /// Declared image width.
        width: u32,
        /// Declared image height.
        height: u32,
        /// Declared image format.
        format: ImageFormat,
        /// Actual byte length.
        len: usize,
    },
    /// The captured or reconstructed scene failed validation.
    InvalidScene(record::ValidateError),
    /// A live image could not be archived without caller-supplied raster pixels.
    ExternalImage(ExternalImage),
    /// The supplied snapshot disagrees with the external image handle or its pixel layout.
    InvalidExternalSnapshot(ExternalImage),
    /// A pattern, mask or filter-image scene exceeds the supported nesting depth.
    SubsceneDepthExceeded,
    /// A subscene ID is missing, cyclic, or assigned to incompatible definitions.
    InvalidSubsceneId(u32),
    /// The frame dimensions are outside the supported replay range.
    InvalidFrameSize {
        /// Requested width in pixels.
        width: u32,
        /// Requested height in pixels.
        height: u32,
    },
}

impl fmt::Display for SceneArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Zip(err) => write!(f, "zip archive error: {err}"),
            Self::Json(err) => write!(f, "JSON error: {err}"),
            Self::Image(err) => write!(f, "image error: {err}"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported scene archive version {version}")
            }
            Self::MissingResource { resource, id } => {
                write!(f, "missing {resource} resource with id {id}")
            }
            Self::InvalidResourceTable { path } => {
                write!(f, "invalid resource table entry for {path}")
            }
            Self::ArchiveTooLarge { limit } => {
                write!(f, "archive data exceeds the {limit}-byte budget")
            }
            Self::ResourceSizeMismatch { path } => write!(f, "resource size mismatch for {path}"),
            Self::ResourceHashMismatch { path } => {
                write!(f, "resource hash mismatch for {path}")
            }
            Self::InvalidImageData {
                width,
                height,
                format,
                len,
            } => write!(
                f,
                "invalid image payload for {width}x{height:?} {format:?}: {len} bytes"
            ),
            Self::InvalidScene(err) => write!(f, "invalid scene:\n  {err}"),
            Self::ExternalImage(image) => write!(
                f,
                "cannot archive a {}x{} external image without a pixel snapshot",
                image.width(),
                image.height(),
            ),
            Self::InvalidExternalSnapshot(image) => write!(
                f,
                "snapshot for {}x{} external image has invalid dimensions, alpha, or pixels",
                image.width(),
                image.height(),
            ),
            Self::SubsceneDepthExceeded => {
                f.write_str("scene exceeds the archive's subscene depth limit")
            }
            Self::InvalidSubsceneId(id) => write!(f, "missing or conflicting subscene ID {id}"),
            Self::InvalidFrameSize { width, height } => {
                write!(f, "replay size {width}x{height} is out of range")
            }
        }
    }
}

impl std::error::Error for SceneArchiveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Zip(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Image(error) => Some(error),
            Self::InvalidScene(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for SceneArchiveError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<zip::result::ZipError> for SceneArchiveError {
    fn from(value: zip::result::ZipError) -> Self {
        Self::Zip(value)
    }
}

impl From<serde_json::Error> for SceneArchiveError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl From<image::ImageError> for SceneArchiveError {
    fn from(value: image::ImageError) -> Self {
        Self::Image(value)
    }
}

type SnapshotSource<'a> = dyn FnMut(&ExternalImage) -> Option<ImageData> + 'a;

struct ResourceCollector<'a> {
    fonts: FontWriter,
    source_text: bool,
    snapshot: &'a mut SnapshotSource<'a>,
    subscenes: Vec<SerializableScene>,
    snapshots: HashMap<ExternalImage, ResourceId>,
    image_ids: HashMap<ImageDataKey, ResourceId>,
    images: Vec<Vec<u8>>,
    image_metadata: Vec<ImageMetadata>,
}

impl<'a> ResourceCollector<'a> {
    fn new(config: SerializeConfig, snapshot: &'a mut SnapshotSource<'a>) -> Self {
        Self {
            source_text: config.source_text,
            fonts: FontWriter::new(config.subset_fonts),
            snapshot,
            subscenes: Vec::new(),
            snapshots: HashMap::new(),
            image_ids: HashMap::new(),
            images: Vec::new(),
            image_metadata: Vec::new(),
        }
    }

    fn register_font(&mut self, font: &FontData) -> FontResourceId {
        self.fonts.register(font)
    }

    fn record_font_glyphs(&mut self, resource_id: ResourceId, glyph_ids: &[u32]) {
        self.fonts.record_glyphs(resource_id, glyph_ids);
    }

    fn register_image(&mut self, image: &ImageData) -> ResourceId {
        let key = ImageDataKey::from(image);
        if let Some(id) = self.image_ids.get(&key).copied() {
            return id;
        }

        let id = ResourceId(u32::try_from(self.images.len()).expect("image resource overflow"));
        let bytes = image.data.as_ref().to_vec();
        let hash = sha256_hex(&bytes);
        self.image_ids.insert(key, id);
        self.image_metadata.push(ImageMetadata {
            entry: ResourceEntry {
                id,
                kind: ResourceKind::Image,
                size: bytes.len(),
                sha256_hash: hash.clone(),
                path: format!("images/{}-{hash}.png", id.0),
            },
            format: image.format,
            alpha_type: image.alpha_type,
            width: image.width,
            height: image.height,
        });
        self.images.push(bytes);
        id
    }

    fn register_external_image(
        &mut self,
        handle: &ExternalImage,
    ) -> Result<ResourceId, SceneArchiveError> {
        if let Some(&id) = self.snapshots.get(handle) {
            return Ok(id);
        }
        let image = (self.snapshot)(handle)
            .ok_or_else(|| SceneArchiveError::ExternalImage(handle.clone()))?;
        if image.width != handle.width()
            || image.height != handle.height()
            || image.alpha_type != handle.alpha_type()
            || image.format.size_in_bytes(image.width, image.height)
                != Some(image.data.data().len())
        {
            return Err(SceneArchiveError::InvalidExternalSnapshot(handle.clone()));
        }
        let id = self.register_image(&image);
        self.snapshots.insert(handle.clone(), id);
        Ok(id)
    }

    fn add_subscene(&mut self, source: &record::Scene) -> Result<SubsceneId, SceneArchiveError> {
        let scene = encode_scene(source, self)?;
        let id = SubsceneId(u32::try_from(self.subscenes.len()).expect("subscene table overflow"));
        self.subscenes.push(scene);
        Ok(id)
    }

    fn finish(self, root: SerializableScene, frame_size: Option<[u32; 2]>) -> SceneArchive {
        let mut manifest = ResourceManifest {
            version: ResourceManifest::VERSION,
            frame_size,
            fonts: Vec::new(),
            images: self.image_metadata,
        };

        let mut fonts = Vec::new();
        for (idx, processed) in self.fonts.into_processed().enumerate() {
            let id = ResourceId(u32::try_from(idx).expect("font resource overflow"));
            manifest.fonts.push(FontMetadata {
                entry: ResourceEntry {
                    id,
                    kind: ResourceKind::Font,
                    size: processed.stored_data.len(),
                    sha256_hash: processed.sha256_hash,
                    path: format!("fonts/{}-{}", id.0, processed.filename),
                },
                stored_face: processed.stored_face,
            });
            fonts.push(processed.stored_data);
        }

        SceneArchive {
            manifest,
            scene: SceneDocument {
                root,
                subscenes: self.subscenes,
            },
            fonts,
            images: self.images,
        }
    }
}

struct EncodingSink<'a, 'resources> {
    collector: &'a mut ResourceCollector<'resources>,
    commands: Vec<CommandDto>,
    // Replay borrows definitions from one immutable Scene. Their addresses
    // identify them only during this replay and never enter the archive.
    definitions: HashMap<*const record::Scene, SubsceneId>,
    error: Option<SceneArchiveError>,
}

impl EncodingSink<'_, '_> {
    fn definition(&mut self, scene: &record::Scene) -> Result<SubsceneId, SceneArchiveError> {
        match self.definitions.entry(std::ptr::from_ref(scene)) {
            Entry::Occupied(entry) => Ok(*entry.get()),
            Entry::Vacant(entry) => Ok(*entry.insert(self.collector.add_subscene(scene)?)),
        }
    }

    fn brush(&mut self, brush: BrushRef<'_>) -> Option<SerializableBrush> {
        if self.error.is_some() {
            return None;
        }
        match brush {
            BrushRef::Solid(color) => Some(SerializableBrush::Solid(color)),
            BrushRef::Gradient(gradient) => Some(SerializableBrush::Gradient(gradient.clone())),
            BrushRef::Pattern(pattern) => match self.definition(pattern.scene()) {
                Ok(scene) => Some(SerializableBrush::Pattern {
                    scene,
                    tile: pattern.tile(),
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            BrushRef::Image(brush) => {
                let image = match brush.image {
                    ImageRef::Raster(image) => self.collector.register_image(image),
                    ImageRef::External(image) => {
                        match self.collector.register_external_image(image) {
                            Ok(id) => id,
                            Err(error) => {
                                self.error = Some(error);
                                return None;
                            }
                        }
                    }
                };
                Some(SerializableBrush::Image(ImageBrush {
                    image,
                    sampler: brush.sampler,
                }))
            }
        }
    }
}

impl PaintSink for EncodingSink<'_, '_> {
    fn push_context(&mut self, context: ContextRef<'_>) {
        self.commands
            .push(CommandDto::PushContext(ContextDto::from(context)));
    }

    fn pop_context(&mut self) {
        self.commands.push(CommandDto::PopContext);
    }

    fn push_clip(&mut self, clip: ClipRef<'_>) {
        self.commands
            .push(CommandDto::PushClip(clip_ref_to_dto(clip)));
    }

    fn pop_clip(&mut self) {
        self.commands.push(CommandDto::PopClip);
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        if self.error.is_some() {
            return;
        }
        let capture = |collector: &mut ResourceCollector<'_>| -> Result<_, SceneArchiveError> {
            Ok((
                FiltersDto::capture(group.filters, collector)?,
                FiltersDto::capture(group.backdrop_filters, collector)?,
            ))
        };
        let (filters, backdrop_filters) = match capture(self.collector) {
            Ok(effects) => effects,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let mask = match group.mask {
            Some(mask) => match self.definition(mask.mask.scene) {
                Ok(scene) => Some(AppliedMaskDto {
                    mode: mask.mask.mode.into(),
                    scene,
                    transform: mask.transform,
                }),
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            },
            None => None,
        };

        self.commands.push(CommandDto::PushGroup(GroupDto {
            clip: group.clip.map(clip_ref_to_dto),
            mask,
            filters,
            backdrop_filters,
            filter_transform: group.filter_transform,
            composite: group.composite.into(),
        }));
    }

    fn pop_group(&mut self) {
        self.commands.push(CommandDto::PopGroup);
    }

    fn fill(&mut self, draw: FillRef<'_>) {
        let Some(brush) = self.brush(draw.brush) else {
            return;
        };
        self.commands.push(CommandDto::Draw(DrawDto::Fill {
            transform: draw.transform,
            fill_rule: draw.fill_rule,
            brush,
            brush_transform: draw.brush_transform,
            aliased: !draw.anti_aliasing.is_enabled(),
            shape: geometry_ref_to_dto(draw.shape),
            composite: draw.composite.into(),
        }));
    }

    fn stroke(&mut self, draw: StrokeRef<'_>) {
        let Some(brush) = self.brush(draw.brush) else {
            return;
        };
        self.commands.push(CommandDto::Draw(DrawDto::Stroke {
            transform: draw.transform,
            stroke: draw.stroke.clone(),
            brush,
            brush_transform: draw.brush_transform,
            aliased: !draw.anti_aliasing.is_enabled(),
            shape: geometry_ref_to_dto(draw.shape),
            composite: draw.composite.into(),
        }));
    }

    fn glyph_run(
        &mut self,
        draw: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = record::Glyph>,
    ) {
        let Some(brush) = self.brush(draw.brush) else {
            return;
        };
        let glyphs: Vec<GlyphDto> = glyphs.map(GlyphDto::from).collect();
        let font = self.collector.register_font(draw.font);
        let glyph_ids: Vec<u32> = glyphs.iter().map(|glyph| glyph.id).collect();
        self.collector
            .record_font_glyphs(font.resource_id, &glyph_ids);
        self.commands
            .push(CommandDto::Draw(DrawDto::GlyphRun(GlyphRunDto {
                font,
                source_text: draw
                    .source_text
                    .filter(|_| self.collector.source_text)
                    .map(GlyphTextRef::to_owned)
                    .map(format::StoredGlyphText),
                transform: draw.transform,
                glyph_transform: draw.glyph_transform,
                brush_transform: draw.brush_transform,
                aliased: !draw.anti_aliasing.is_enabled(),
                font_embolden: draw.font_embolden,
                font_size: draw.font_size,
                pixel_snap: draw.pixel_snap.into(),
                normalized_coords: draw.normalized_coords.to_vec(),
                style: draw.style.into(),
                glyphs,
                brush,
                composite: draw.composite.into(),
            })));
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        self.commands
            .push(CommandDto::Draw(DrawDto::BlurredRoundedRect(
                BlurredRoundedRectDto::from(draw),
            )));
    }
}

struct LoadedResources {
    fonts: Vec<(Blob<u8>, Option<u32>)>,
    images: Vec<ImageData>,
}

impl LoadedResources {
    fn from_archive(archive: &SceneArchive) -> Result<Self, SceneArchiveError> {
        let mut fonts: Vec<_> = archive
            .fonts
            .iter()
            .cloned()
            .map(|bytes| (Blob::from(bytes), None))
            .collect();
        for metadata in &archive.manifest.fonts {
            let index = resource_index(ResourceKind::Font, metadata.entry.id, fonts.len())?;
            fonts[index].1 = metadata.stored_face;
        }

        let mut images = Vec::with_capacity(archive.manifest.images.len());
        for metadata in &archive.manifest.images {
            let index =
                resource_index(ResourceKind::Image, metadata.entry.id, archive.images.len())?;
            let bytes = archive.images[index].clone();
            if metadata
                .format
                .size_in_bytes(metadata.width, metadata.height)
                != Some(bytes.len())
            {
                return Err(SceneArchiveError::InvalidImageData {
                    width: metadata.width,
                    height: metadata.height,
                    format: metadata.format,
                    len: bytes.len(),
                });
            }
            images.push(ImageData {
                data: Blob::from(bytes),
                format: metadata.format,
                alpha_type: metadata.alpha_type,
                width: metadata.width,
                height: metadata.height,
            });
        }
        Ok(Self { fonts, images })
    }

    fn font(&self, id: FontResourceId) -> Result<FontData, SceneArchiveError> {
        let index = resource_index(ResourceKind::Font, id.resource_id, self.fonts.len())?;
        let (data, stored_face) = &self.fonts[index];
        Ok(FontData::new(data.clone(), stored_face.unwrap_or(id.index)))
    }

    fn image(&self, id: ResourceId) -> Result<ImageData, SceneArchiveError> {
        let index = resource_index(ResourceKind::Image, id, self.images.len())?;
        Ok(self.images[index].clone())
    }
}

// The on-disk scene table is flat. Cap semantic nesting because validation and replay
// descend into the reconstructed pattern, mask and filter-image scenes.
const MAX_SUBSCENE_DEPTH: usize = 32;

fn check_depth(depth: usize) -> Result<(), SceneArchiveError> {
    if depth > MAX_SUBSCENE_DEPTH {
        return Err(SceneArchiveError::SubsceneDepthExceeded);
    }
    Ok(())
}

fn check_source_depth(scene: &record::Scene, depth: usize) -> Result<(), SceneArchiveError> {
    check_depth(depth)?;
    let mut checked_masks = HashSet::new();
    let mut checked_patterns = HashSet::new();
    for command in scene.commands() {
        if let record::Command::Draw(id) = *command {
            if let Some(Brush::Pattern(pattern)) = scene.draw_op(id).brush()
                && checked_patterns.insert(std::ptr::from_ref(pattern.scene()))
            {
                check_source_depth(pattern.scene(), depth + 1)?;
            }
            continue;
        }
        let record::Command::PushGroup(id) = *command else {
            continue;
        };
        let group = scene.group(id);
        if let Some(mask) = &group.mask
            && checked_masks.insert(mask.mask)
        {
            check_source_depth(&scene.mask(mask.mask).scene, depth + 1)?;
        }
        for effects in [&group.filters, &group.backdrop_filters] {
            let FilterEffects::Graph(graph) = effects else {
                continue;
            };
            for primitive in &graph.primitives {
                if let FilterPrimitiveKind::Image { scene } = &primitive.kind {
                    check_source_depth(scene, depth + 1)?;
                }
            }
        }
    }
    Ok(())
}

fn encode_scene(
    scene: &record::Scene,
    collector: &mut ResourceCollector<'_>,
) -> Result<SerializableScene, SceneArchiveError> {
    let mut sink = EncodingSink {
        collector,
        definitions: HashMap::new(),
        commands: Vec::new(),
        error: None,
    };
    record::replay(scene, &mut sink);
    match sink.error {
        Some(error) => Err(error),
        None => Ok(SerializableScene {
            commands: sink.commands,
        }),
    }
}

struct SceneDecoder<'a> {
    resources: LoadedResources,
    subscenes: Vec<Option<&'a SerializableScene>>,
}

impl SceneDecoder<'_> {
    fn subscene(
        &mut self,
        id: SubsceneId,
        depth: usize,
    ) -> Result<record::Scene, SceneArchiveError> {
        check_depth(depth)?;
        // Each retained subscene has one owner. Claim the node before following its links
        // to reject cycles and repeated references without expanding the same scene twice.
        let scene = usize::try_from(id.0)
            .ok()
            .and_then(|index| self.subscenes.get_mut(index))
            .and_then(Option::take)
            .ok_or(SceneArchiveError::InvalidSubsceneId(id.0))?;
        decode_scene(scene, self, depth)
    }
}

fn decode_scene(
    scene: &SerializableScene,
    decoder: &mut SceneDecoder<'_>,
    depth: usize,
) -> Result<record::Scene, SceneArchiveError> {
    let mut out = record::Scene::new();
    // Pattern and mask IDs belong to this parent only. A different parent must claim
    // its own subscene through SceneDecoder::subscene.
    let mut masks = HashMap::new();
    let mut patterns = HashMap::new();
    for command in &scene.commands {
        match command {
            CommandDto::PushContext(context) => {
                out.push_context_ref(context.as_ref());
            }
            CommandDto::PopContext => out.pop_context(),
            CommandDto::PushClip(clip) => {
                out.push_clip(clip.clone().into_record());
            }
            CommandDto::PopClip => out.pop_clip(),
            CommandDto::PushGroup(group) => {
                let group = decode_group(group, decoder, depth, &mut out, &mut masks)?;
                out.push_group(group);
            }
            CommandDto::PopGroup => out.pop_group(),
            CommandDto::Draw(draw) => {
                out.draw(decode_draw(draw, decoder, depth, &mut patterns)?);
            }
        }
    }
    Ok(out)
}

fn decode_group(
    group: &GroupDto,
    decoder: &mut SceneDecoder<'_>,
    depth: usize,
    scene: &mut record::Scene,
    masks: &mut HashMap<SubsceneId, record::MaskId>,
) -> Result<record::Group, SceneArchiveError> {
    Ok(record::Group {
        clip: group.clip.clone().map(|clip| clip.into_record()),
        mask: group
            .mask
            .as_ref()
            .map(|mask| decode_applied_mask(mask, decoder, depth, scene, masks))
            .transpose()?,
        filters: group.filters.restore(decoder, depth)?,
        backdrop_filters: group.backdrop_filters.restore(decoder, depth)?,
        filter_transform: group.filter_transform,
        composite: group.composite.into(),
    })
}

impl FiltersDto {
    fn capture(
        effects: FilterEffectsRef<'_>,
        collector: &mut ResourceCollector<'_>,
    ) -> Result<Self, SceneArchiveError> {
        Ok(match effects {
            FilterEffectsRef::Chain(chain) => {
                Self::Chain(chain.iter().copied().map(FilterDto::from).collect())
            }
            FilterEffectsRef::Graph(graph) => {
                Self::Graph(Box::new(FilterGraphDto::capture(graph, collector)?))
            }
        })
    }

    fn restore(
        &self,
        decoder: &mut SceneDecoder<'_>,
        depth: usize,
    ) -> Result<FilterEffects, SceneArchiveError> {
        Ok(match self {
            Self::Chain(chain) => {
                FilterEffects::Chain(chain.iter().copied().map(Into::into).collect())
            }
            Self::Graph(graph) => FilterEffects::Graph(Box::new(graph.restore(decoder, depth)?)),
        })
    }
}

fn decode_applied_mask(
    mask: &AppliedMaskDto,
    decoder: &mut SceneDecoder<'_>,
    depth: usize,
    scene: &mut record::Scene,
    masks: &mut HashMap<SubsceneId, record::MaskId>,
) -> Result<record::AppliedMask, SceneArchiveError> {
    let mode = mask.mode.into();
    let mask_id = match masks.entry(mask.scene) {
        Entry::Occupied(entry) => {
            let id = *entry.get();
            if scene.mask(id).mode != mode {
                return Err(SceneArchiveError::InvalidSubsceneId(mask.scene.0));
            }
            id
        }
        Entry::Vacant(entry) => {
            let definition = record::Mask::new(mode, decoder.subscene(mask.scene, depth + 1)?);
            *entry.insert(scene.define_mask(definition))
        }
    };
    Ok(record::AppliedMask {
        mask: mask_id,
        transform: mask.transform,
    })
}

fn decode_anti_aliasing(aliased: bool) -> imaging::AntiAliasing {
    if aliased {
        imaging::AntiAliasing::Disabled
    } else {
        imaging::AntiAliasing::Enabled
    }
}

fn decode_draw(
    draw: &DrawDto,
    decoder: &mut SceneDecoder<'_>,
    depth: usize,
    patterns: &mut HashMap<SubsceneId, imaging::Pattern>,
) -> Result<record::Draw, SceneArchiveError> {
    Ok(match draw {
        DrawDto::Fill {
            transform,
            fill_rule,
            brush,
            brush_transform,
            aliased,
            shape,
            composite,
        } => record::Draw::Fill {
            transform: *transform,
            fill_rule: *fill_rule,
            brush: brush_from_dto(brush, decoder, depth, patterns)?,
            brush_transform: *brush_transform,
            anti_aliasing: decode_anti_aliasing(*aliased),
            shape: shape.clone().into(),
            composite: (*composite).into(),
        },
        DrawDto::Stroke {
            transform,
            stroke,
            brush,
            brush_transform,
            aliased,
            shape,
            composite,
        } => record::Draw::Stroke {
            transform: *transform,
            stroke: stroke.clone(),
            brush: brush_from_dto(brush, decoder, depth, patterns)?,
            brush_transform: *brush_transform,
            anti_aliasing: decode_anti_aliasing(*aliased),
            shape: shape.clone().into(),
            composite: (*composite).into(),
        },
        DrawDto::GlyphRun(run) => record::Draw::GlyphRun(record::GlyphRun {
            font: decoder.resources.font(run.font)?,
            source_text: run.source_text.as_ref().map(|t| t.0.clone()),
            transform: run.transform,
            glyph_transform: run.glyph_transform,
            brush_transform: run.brush_transform,
            anti_aliasing: decode_anti_aliasing(run.aliased),
            font_embolden: run.font_embolden,
            font_size: run.font_size,
            pixel_snap: run.pixel_snap.into(),
            normalized_coords: run.normalized_coords.clone(),
            style: (&run.style).into(),
            glyphs: run.glyphs.iter().copied().map(Into::into).collect(),
            brush: brush_from_dto(&run.brush, decoder, depth, patterns)?,
            composite: run.composite.into(),
        }),
        DrawDto::BlurredRoundedRect(draw) => {
            record::Draw::BlurredRoundedRect(BlurredRoundedRect::from(*draw))
        }
    })
}

fn geometry_ref_to_dto(geometry: imaging::GeometryRef<'_>) -> GeometryDto {
    match geometry {
        imaging::GeometryRef::Rect(rect) => GeometryDto::Rect(rect),
        imaging::GeometryRef::RoundedRect(rect) => GeometryDto::RoundedRect(rect),
        imaging::GeometryRef::Path(path) => GeometryDto::Path(path.clone()),
        imaging::GeometryRef::OwnedPath(path) => GeometryDto::Path(path),
    }
}

fn clip_ref_to_dto(clip: ClipRef<'_>) -> format::ClipDto {
    match clip {
        ClipRef::Fill {
            transform,
            shape,
            fill_rule,
        } => format::ClipDto::Fill {
            transform,
            shape: geometry_ref_to_dto(shape),
            fill_rule,
        },
        ClipRef::Stroke {
            transform,
            shape,
            stroke,
        } => format::ClipDto::Stroke {
            transform,
            shape: geometry_ref_to_dto(shape),
            stroke: stroke.clone(),
        },
    }
}

fn brush_from_dto(
    brush: &SerializableBrush,
    decoder: &mut SceneDecoder<'_>,
    depth: usize,
    patterns: &mut HashMap<SubsceneId, imaging::Pattern>,
) -> Result<Brush, SceneArchiveError> {
    Ok(match brush {
        SerializableBrush::Pattern { scene, tile } => {
            let pattern = match patterns.entry(*scene) {
                Entry::Occupied(entry) => {
                    if entry.get().tile() != *tile {
                        return Err(SceneArchiveError::InvalidSubsceneId(scene.0));
                    }
                    entry.get().clone()
                }
                Entry::Vacant(entry) => entry
                    .insert(imaging::Pattern::new(
                        decoder.subscene(*scene, depth + 1)?,
                        *tile,
                    ))
                    .clone(),
            };
            Brush::Pattern(pattern)
        }
        SerializableBrush::Solid(color) => Brush::Solid(*color),
        SerializableBrush::Gradient(gradient) => Brush::Gradient(gradient.clone()),
        SerializableBrush::Image(image) => Brush::Image(imaging::ImageBrush {
            image: decoder.resources.image(image.image)?.into(),
            sampler: image.sampler,
        }),
    })
}

fn write_json_file<W, T>(
    zip: &mut ZipWriter<W>,
    options: SimpleFileOptions,
    budget: &mut ArchiveBudget,
    path: &str,
    value: &T,
) -> Result<(), SceneArchiveError>
where
    W: Write + Seek,
    T: serde::Serialize,
{
    let bytes = serde_json::to_vec_pretty(value)?;
    budget.charge(bytes.len() as u64)?;
    zip.start_file(path, options)?;
    zip.write_all(&bytes)?;
    Ok(())
}

fn read_image<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    metadata: &ImageMetadata,
    budget: &mut ArchiveBudget,
) -> Result<Vec<u8>, SceneArchiveError> {
    let invalid_data = |len| SceneArchiveError::InvalidImageData {
        width: metadata.width,
        height: metadata.height,
        format: metadata.format,
        len,
    };
    let expected = metadata
        .format
        .size_in_bytes(metadata.width, metadata.height)
        .ok_or_else(|| invalid_data(metadata.entry.size))?;
    if expected != metadata.entry.size {
        return Err(invalid_data(metadata.entry.size));
    }
    budget.charge(expected as u64)?;

    let png = budget.read_entry(zip, &metadata.entry.path, None)?;
    let mut reader = ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(metadata.width);
    limits.max_image_height = Some(metadata.height);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;

    // The format stores both RGBA8 and BGRA8 as RGBA8 PNG images. Check the header before
    // allocating decoded pixels so size accounting always matches the actual image.
    if decoder.dimensions() != (metadata.width, metadata.height)
        || decoder.color_type() != image::ColorType::Rgba8
    {
        return Err(invalid_data(
            usize::try_from(decoder.total_bytes()).unwrap_or(usize::MAX),
        ));
    }

    let pixels = DynamicImage::from_decoder(decoder)?.into_rgba8().into_raw();
    rgba_from_png(pixels, metadata.width, metadata.height, metadata.format)
}

fn resource_index(
    kind: ResourceKind,
    id: ResourceId,
    len: usize,
) -> Result<usize, SceneArchiveError> {
    let index = usize::try_from(id.0).expect("u32 should fit in usize");
    if index >= len {
        let resource = match kind {
            ResourceKind::Font => "font",
            ResourceKind::Image => "image",
        };
        return Err(SceneArchiveError::MissingResource { resource, id: id.0 });
    }
    Ok(index)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn check_resource_table<'a>(
    kind: ResourceKind,
    entries: impl Iterator<Item = &'a ResourceEntry>,
) -> Result<(), SceneArchiveError> {
    for (index, entry) in entries.enumerate() {
        if entry.kind != kind || usize::try_from(entry.id.0).ok() != Some(index) {
            return Err(SceneArchiveError::InvalidResourceTable {
                path: entry.path.clone(),
            });
        }
    }
    Ok(())
}

fn verify_hash(entry: &ResourceEntry, bytes: &[u8]) -> Result<(), SceneArchiveError> {
    if bytes.len() != entry.size {
        return Err(SceneArchiveError::ResourceSizeMismatch {
            path: entry.path.clone(),
        });
    }
    if sha256_hex(bytes) == entry.sha256_hash {
        Ok(())
    } else {
        Err(SceneArchiveError::ResourceHashMismatch {
            path: entry.path.clone(),
        })
    }
}

fn encode_png(
    bytes: &[u8],
    width: u32,
    height: u32,
    format: ImageFormat,
) -> Result<Vec<u8>, SceneArchiveError> {
    let rgba = rgba_to_png(bytes, width, height, format)?;
    let mut encoded = Vec::new();
    PngEncoder::new(&mut encoded).write_image(&rgba, width, height, ExtendedColorType::Rgba8)?;
    Ok(encoded)
}

fn rgba_to_png(
    bytes: &[u8],
    width: u32,
    height: u32,
    format: ImageFormat,
) -> Result<Vec<u8>, SceneArchiveError> {
    if format.size_in_bytes(width, height) != Some(bytes.len()) {
        return Err(SceneArchiveError::InvalidImageData {
            width,
            height,
            format,
            len: bytes.len(),
        });
    }

    Ok(match format {
        ImageFormat::Rgba8 => bytes.to_vec(),
        ImageFormat::Bgra8 => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| [px[2], px[1], px[0], px[3]])
            .collect(),
        _ => {
            return Err(SceneArchiveError::InvalidImageData {
                width,
                height,
                format,
                len: bytes.len(),
            });
        }
    })
}

fn rgba_from_png(
    mut rgba: Vec<u8>,
    width: u32,
    height: u32,
    format: ImageFormat,
) -> Result<Vec<u8>, SceneArchiveError> {
    if ImageFormat::Rgba8.size_in_bytes(width, height) != Some(rgba.len()) {
        return Err(SceneArchiveError::InvalidImageData {
            width,
            height,
            format: ImageFormat::Rgba8,
            len: rgba.len(),
        });
    }

    match format {
        ImageFormat::Rgba8 => {}
        ImageFormat::Bgra8 => {
            for pixel in rgba.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        _ => {
            return Err(SceneArchiveError::InvalidImageData {
                width,
                height,
                format,
                len: rgba.len(),
            });
        }
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::Painter;
    use imaging::record::{Glyph, Scene};
    use kurbo::{Affine, BezPath, Rect, Stroke};
    use peniko::{Color, FontData, Gradient, ImageAlphaType, ImageData, ImageFormat};

    fn sample_font() -> FontData {
        FontData::new(Blob::from(vec![0_u8, 1, 2, 3, 4, 5]), 0)
    }

    fn valid_font() -> FontData {
        FontData::new(
            Blob::from(include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf").to_vec()),
            0,
        )
    }

    fn sample_image() -> ImageData {
        ImageData {
            data: Blob::from(vec![0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff]),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 1,
        }
    }

    fn sample_scene() -> Scene {
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);

        let image = sample_image();
        let image_brush = ImageBrush::new(image.clone());
        let font = sample_font();
        let gradient =
            Gradient::new_linear((0.0, 0.0), (16.0, 16.0)).with_stops([Color::BLACK, Color::WHITE]);

        imaging::with_context!(painter, "card", |p| {
            p.fill_rect(Rect::new(0.0, 0.0, 32.0, 24.0), &gradient);
        });

        let mask = Painter::<Scene>::record_mask(imaging::MaskMode::Alpha, |p| {
            p.fill_rect(Rect::new(2.0, 2.0, 12.0, 12.0), Color::WHITE);
        });

        painter.with_group(
            GroupRef::new()
                .with_mask(mask.as_ref())
                .with_filters(&[imaging::Filter::blur(2.0)]),
            |p| {
                p.fill(Rect::new(0.0, 0.0, 20.0, 20.0), &image_brush)
                    .brush_transform(Some(Affine::translate((1.0, 2.0))))
                    .draw();
            },
        );

        let path = {
            let mut path = BezPath::new();
            path.move_to((0.0, 0.0));
            path.line_to((10.0, 8.0));
            path.line_to((4.0, 14.0));
            path.close_path();
            path
        };
        painter
            .stroke(&path, &Stroke::new(2.0), Color::from_rgb8(0x12, 0x34, 0x56))
            .draw();

        let glyphs = [Glyph {
            id: 7,
            x: 1.0,
            y: 2.0,
        }];
        painter
            .glyphs(&font, Color::BLACK)
            .font_size(14.0)
            .pixel_snap(imaging::GlyphPixelSnap::Hinted)
            .normalized_coords(&[100])
            .fill_glyphs(glyphs);

        scene
    }

    #[test]
    fn scene_round_trips_through_archive() {
        let scene = sample_scene();
        let archive = SceneArchive::from_scene(&scene).unwrap();
        let rebuilt = archive.to_scene().expect("archive should decode");
        let reencoded = SceneArchive::from_scene(&rebuilt).unwrap();
        assert_eq!(archive, reencoded);
    }

    #[test]
    fn archive_round_trips_through_zip() {
        let scene = sample_scene();
        let archive = SceneArchive::from_scene(&scene).unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        archive
            .write_to(&mut bytes)
            .expect("archive should write to zip");
        bytes.set_position(0);
        let decoded = SceneArchive::read_from(bytes).expect("archive should read from zip");
        assert_eq!(archive, decoded);
        decoded.to_scene().expect("decoded archive should rebuild");
    }

    #[test]
    fn invalid_resource_hash_is_rejected() {
        let scene = sample_scene();
        let mut archive = SceneArchive::from_scene(&scene).unwrap();
        archive.manifest.images[0].entry.sha256_hash = "0".repeat(64);
        let mut file = std::io::Cursor::new(Vec::new());
        archive.write_to(&mut file).unwrap();
        file.set_position(0);
        assert!(matches!(
            SceneArchive::read_from(file),
            Err(SceneArchiveError::ResourceHashMismatch { .. })
        ));
    }

    #[test]
    fn archive_budget_counts_all_expanded_entries_and_pixels() {
        let archive = SceneArchive::from_scene(&sample_scene()).unwrap();
        let mut file = std::io::Cursor::new(Vec::new());
        archive.write_to(&mut file).unwrap();
        file.set_position(0);

        let mut zip = ZipArchive::new(file.clone()).unwrap();
        let entry_bytes: u64 = (0..zip.len())
            .map(|index| zip.by_index(index).unwrap().size())
            .sum();
        let pixels: u64 = archive.images.iter().map(|bytes| bytes.len() as u64).sum();
        let exact_budget = entry_bytes + pixels;

        let decoded =
            SceneArchive::read_with_budget(file.clone(), ArchiveBudget::new(exact_budget))
                .expect("an archive within the budget should load");
        assert_eq!(decoded, archive);
        let error =
            SceneArchive::read_with_budget(file, ArchiveBudget::new(exact_budget - 1)).unwrap_err();
        assert!(
            matches!(error, SceneArchiveError::ArchiveTooLarge { limit } if limit == exact_budget - 1)
        );
    }

    #[test]
    fn rejects_png_header_that_disagrees_with_manifest() {
        let mut scene = Scene::new();
        let source = ImageData {
            data: Blob::from(vec![255; 8]),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 1,
        };
        Painter::new(&mut scene).draw_image(&source, Affine::IDENTITY);

        let archive = SceneArchive::capture(&scene, 2, 1).unwrap();
        let mut file = std::io::Cursor::new(Vec::new());
        archive.write_to(&mut file).unwrap();
        file.set_position(0);
        let mut zip = ZipArchive::new(file).unwrap();

        let mut mismatched = archive.manifest.images[0].clone();
        // The claimed and actual pixel counts match, but the PNG width exceeds the claim.
        mismatched.width = 1;
        mismatched.height = 2;
        let error = read_image(&mut zip, &mismatched, &mut ArchiveBudget::new(4096)).unwrap_err();
        assert!(matches!(
            error,
            SceneArchiveError::Image(image::ImageError::Limits(_))
        ));
    }

    #[test]
    fn pattern_tiles_share_one_subscene_and_reject_cycles() {
        let rect = Rect::new(1., 2., 5., 6.);
        let mut tile = Scene::new();
        Painter::new(&mut tile).with_context("stripe", None, |p| p.fill_rect(rect, Color::WHITE));
        let pattern = imaging::Pattern::new(tile, rect);
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        painter.fill_rect(rect, &pattern);
        painter
            .stroke(rect, &Stroke::new(2.), &pattern)
            .brush_transform(Some(Affine::rotate(0.25)))
            .draw();
        let archive = SceneArchive::capture(&scene, 12, 12).unwrap();
        assert_eq!(archive.scene.subscenes.len(), 1);
        let mut bytes = std::io::Cursor::new(Vec::new());
        archive.write_to(&mut bytes).unwrap();
        bytes.set_position(0);
        let mut decoded = SceneArchive::read_from(bytes).unwrap();
        let rebuilt = decoded.to_scene().unwrap();
        assert_eq!(rebuilt, scene);
        assert_eq!(SceneArchive::capture(&rebuilt, 12, 12).unwrap(), archive);
        decoded.scene.subscenes[0] = decoded.scene.root.clone();
        assert!(matches!(
            decoded.to_scene(),
            Err(SceneArchiveError::InvalidSubsceneId(0))
        ));
    }

    #[test]
    fn shared_mask_cannot_change_mode_or_parent() {
        let mut scene = Scene::new();
        let bounds = Rect::new(0.0, 0.0, 2.0, 2.0);
        Painter::new(&mut scene).with_masked_group(
            imaging::MaskMode::Alpha,
            |mask| mask.fill_rect(bounds, Color::WHITE),
            |group| group.fill_rect(bounds, Color::WHITE),
        );
        let mut archive = SceneArchive::capture(&scene, 2, 2).unwrap();

        let first_group = archive
            .scene
            .root
            .commands
            .iter()
            .find(|command| matches!(command, CommandDto::PushGroup(_)))
            .unwrap()
            .clone();
        let rejected = |archive: &SceneArchive| {
            assert!(matches!(
                archive.to_scene(),
                Err(SceneArchiveError::InvalidSubsceneId(0))
            ));
        };

        let mut conflicting = first_group.clone();
        let CommandDto::PushGroup(group) = &mut conflicting else {
            unreachable!()
        };
        group.mask.as_mut().unwrap().mode = format::MaskModeDto::Luminance;
        let mut changed_mode = archive.clone();
        changed_mode
            .scene
            .root
            .commands
            .extend([conflicting, CommandDto::PopGroup]);
        rejected(&changed_mode);

        // The mask cannot claim its own definition while it is being decoded.
        let mut cycle = archive.clone();
        cycle.scene.subscenes[0]
            .commands
            .extend([first_group.clone(), CommandDto::PopGroup]);
        rejected(&cycle);

        // A second mask cannot claim a definition already used by the root.
        let mut second_group = first_group.clone();
        let CommandDto::PushGroup(group) = &mut second_group else {
            unreachable!()
        };
        group.mask.as_mut().unwrap().scene = SubsceneId(1);
        archive.scene.subscenes.push(SerializableScene {
            commands: vec![first_group, CommandDto::PopGroup],
        });
        archive
            .scene
            .root
            .commands
            .extend([second_group, CommandDto::PopGroup]);
        rejected(&archive);
    }

    #[test]
    fn capture_preserves_original_fonts_and_supports_opt_in_subsetting() {
        let mut scene = Scene::new();
        let font = valid_font();
        let glyphs = [
            Glyph {
                id: 3,
                x: 0.0,
                y: 0.0,
            },
            Glyph {
                id: 36,
                x: 16.0,
                y: 0.0,
            },
        ];
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .glyphs(&font, Color::BLACK)
                .font_size(18.0)
                .pixel_snap(imaging::GlyphPixelSnap::Hinted)
                .fill_glyphs(glyphs);
        }

        let original = SceneArchive::capture(&scene, 64, 64).unwrap();
        assert_eq!(original.fonts.len(), 1);
        assert_eq!(original.fonts[0], font.data.data());

        let archive = SceneArchive::from_scene_with_config(
            &scene,
            &SerializeConfig::new().with_subset_fonts(true),
        )
        .unwrap();

        assert_eq!(archive.manifest.fonts.len(), 1);
        assert_eq!(archive.fonts.len(), 1);
        assert!(archive.fonts[0].len() < font.data.data().len());

        let rebuilt = archive
            .to_scene()
            .expect("subsetted archive should rebuild");
        let reencoded = SceneArchive::from_scene_with_config(
            &rebuilt,
            &SerializeConfig::new().with_subset_fonts(true),
        )
        .expect("subsetted rebuilt scene should re-archive");
        assert_eq!(archive, reencoded);
    }

    #[test]
    fn preserves_face_index_without_subsetting() {
        let mut scene = Scene::new();
        let font = FontData::new(Blob::from(vec![0_u8, 1, 2, 3]), 3);
        let glyphs = [Glyph {
            id: 7,
            x: 0.0,
            y: 0.0,
        }];
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .glyphs(&font, Color::BLACK)
                .font_size(16.0)
                .fill_glyphs(glyphs);
        }

        let archive = SceneArchive::from_scene(&scene).unwrap();
        let rebuilt = archive
            .to_scene()
            .expect("non-subset archive should preserve face index");
        let reencoded = SceneArchive::from_scene(&rebuilt).unwrap();
        assert_eq!(archive, reencoded);
    }
}
