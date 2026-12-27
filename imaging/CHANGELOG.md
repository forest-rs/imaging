<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

### Changed

- Document that `glyph_transform` acts in y-down coordinates relative to each glyph origin.
  ([#194][] by [@waywardmonkeys][])

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

For the most common migrations, replace `.hint(true)` with
`.pixel_snap(GlyphPixelSnap::Hinted)` and use `.fill_glyphs(glyphs)` for filled text.
See the migration notes below for new fields in group and filter primitive literals.

### Added

- Use `render::validate_rgba8_size` to check dimensions before allocating an RGBA8 target.
  The default `ImageRenderer::render_source` now rejects empty frames.
  ([#189][] by [@waywardmonkeys][])
- Use `LinearFilterChain::from_graphs` to recognize sequential effects and their
  input and output clips. Existing graph callers need no changes.
  ([#187][] by [@waywardmonkeys][])
- Attach optional logical text and cluster mappings with `GlyphRunBuilder::source_text`.
  Pass `GlyphTextRef::new(text, direction, clusters)` to borrow slices during painting
  or `&GlyphText` to reuse a prepared mapping. Captures preserve supplied text by default.
  Add `source_text: None` to existing `GlyphRun` and `GlyphRunRef` literals.
  Builder calls and constructor calls need no changes.
  ([#176][] by [@waywardmonkeys][])
- Use `Painter::replay_transformed` to place recorded content within a painter scope
  and `GroupRef::opacity` to fade a group as a whole. Existing calls need no changes.
  ([#171][] by [@waywardmonkeys][])
- Inspect draws in paint order with `record::Scene::draws`. Existing calls need no changes.
  ([#171][] by [@waywardmonkeys][])
- Backend authors can replace local raster cache keys with
  `render::ImageDataKey::from(&image_data)`. This key does not keep pixels alive.
  Existing callers need no changes.
  ([#163][] by [@waywardmonkeys][])
- Pass `&Pattern::new(scene, tile)` as a repeating scene brush. Handle the new
  `Brush::Pattern` and `BrushRef::Pattern` variants in brush matches. Like an external
  image, a pattern returns `None` from `as_raster()` until the renderer resolves it.
  Validation reports `InvalidPatternTile` or `InvalidPattern` for invalid inputs.
  ([#159][] by [@waywardmonkeys][])
- `record::Scene::paint_bounds` reports conservative geometric output bounds on demand.
  Filter chains account for offsets, sharp shadows and alpha-preserving color transforms.
  Handle `record::PaintBounds::Unknown` by retaining the scene for further analysis.
  For inspection, `Scene::estimate_paint_bounds` returns a separate
  `record::PaintBoundsEstimate` with approximate blur and shadow extents.
  Enable the optional `glyph-bounds` feature to include positioned glyphs using Skrifa.
  Existing calls to `paint_bounds` remain independent of this feature.
  ([#156][] and [#157][] by [@waywardmonkeys][])
- Use `.anti_aliasing(AntiAliasing::Disabled)` on a fill, stroke or glyph builder for binary
  edge coverage. When constructing draw payloads directly, add
  `anti_aliasing: AntiAliasing::Enabled` to retain the default. Handle the new
  `RenderUnsupportedError::AntiAliasing` in exhaustive matches.
  ([#154][] by [@waywardmonkeys][])
- `render::SceneRenderError` wraps a backend's typed error and authored drawing scopes.
  ([#135][] by [@waywardmonkeys][])
- Isolated groups can filter pixels already drawn in their parent layer with
  `GroupRef::with_backdrop_filters`. Skia and TinySkia support backdrop chains.
  Use `GroupRef::with_backdrop_filter_graph` for a graph over the parent layer on Skia or TinySkia with `std`.
  Unsupported effects return `RenderUnsupportedError::BackdropFilter` through the renderer traits.
  ([#137][], [#158][], [#183][], and [#184][] by [@waywardmonkeys][])
- Use `Painter::draw_image_in(&image, bounds)` for a centered, aspect-preserving fit.
  Pass an `ImagePlacement` for cropping, alignment or other fit modes. Existing
  `draw_image` calls keep their explicit transforms.
  ([#173][] by [@waywardmonkeys][])

### Changed

- Graph blurs carry an edge mode, and blends can omit source-over compositing.
  Add `edge_mode: EdgeMode::None` to `FilterPrimitiveKind::GaussianBlur` literals and
  `composite: true` to `FilterPrimitiveKind::Blend` literals for previous behavior.
  Handle `EdgeMode::Mirror` in exhaustive matches.
  ([#185][] by [@waywardmonkeys][])
- On `FilterPrimitive`, use `working_region` to limit both input sampling and
  output, and `output_region` to set only the result bounds. Rename `subregion`
  to `output_region` and add `working_region: None` to inherit `FilterGraph::region`.
  Update `FilterGraphError` matches from `InvalidSubregion` to `InvalidOutputRegion`.
  Invalid working regions produce `InvalidWorkingRegion`.
  ([#182][] and [#188][] by [@waywardmonkeys][])
- Recording a group reuses an equal mask definition without first copying the mask scene.
  ([#163][] by [@waywardmonkeys][])
- Glyph runs now use `GlyphPixelSnap`. Replace `.hint(true)` with
  `.pixel_snap(GlyphPixelSnap::Hinted)`, and `.hint(false)` with the default
  `GlyphPixelSnap::None`. Use `GlyphPixelSnap::Baseline` for pixel-aligned text
  without outline hinting. Direct run literals use `pixel_snap` in place of `hint`.
  ([#155][] by [@waywardmonkeys][])
- Validation now rejects crossed clips and groups. Close them in reverse order of opening
  or use `Painter::with_clip` and `Painter::with_group`. Handle the new
  `ValidationErrorKind::PopClipInsideGroup` and `PopGroupInsideClip` variants in exhaustive
  matches. Diagnostic contexts still nest independently.
  ([#150][] by [@waywardmonkeys][])
- Glyph runs now use `GlyphStyle`. Replace `peniko::Style::Fill(Fill::NonZero)` with
  `GlyphStyle::Fill` and `peniko::Style::Stroke(stroke)` with `GlyphStyle::Stroke(stroke)`.
  Use `GlyphRunBuilder::fill_glyphs(glyphs)` for filled text and
  `stroke_glyphs(&stroke, glyphs)` for outlines. For callers that already store a
  `GlyphStyle`, use `draw(style.as_ref(), glyphs)`. Draw glyph outlines as paths
  to apply an even-odd fill.
  ([#144][] by [@waywardmonkeys][])
- `MaskMode::Luminance` now takes a `color_space`. Use
  `MaskMode::Luminance { color_space: MaskColorSpace::Srgb }` for the previous behavior or
  choose `MaskColorSpace::LinearSrgb` for linear-light coverage. Use
  `MaskMode::Luminance { .. }` in matches that accept either encoding.
  ([#140][] by [@waywardmonkeys][])
- Add `backdrop_filters: FilterEffectsRef::Chain(&[])` to `GroupRef` literals and
  `backdrop_filters: FilterEffects::default()` to `record::Group` literals for a
  transparent backdrop. `with_backdrop_filters` still accepts a slice.
  ([#137][] and [#183][] by [@waywardmonkeys][])
- `Filter::Blur` now carries an `edge_mode`. Use `Filter::blur` or `Filter::blur_xy`
  for the previous transparent-edge behavior, or set `edge_mode: EdgeMode::None`
  in struct literals. Add `..` to patterns that only read the standard deviations.
  Add a `Filter::ColorMatrix` arm to exhaustive filter matches.
  ([#126][] by [@waywardmonkeys][])
- Gradient stop validation reports the zero-based index and supplied offsets. Callers matching
  `InvalidBrush::what` strings for `stops`, `stop_offset`, `stop_range`, or `stop_order`
  should match `EmptyGradientStops`, `InvalidGradientStopOffset`, or `GradientStopsOutOfOrder`.
  Use `offset.get()` to inspect the original `f32`.
  ([#124][] by [@waywardmonkeys][])
- `ValidationErrorKind::InvalidAlpha` now carries the rejected composite alpha. Update matches
  to `InvalidAlpha { value }` and call `value.get()` for the original `f32`, or use
  `InvalidAlpha { .. }` when only the category matters.
  ([#121][] by [@waywardmonkeys][])
- Validation errors and advisory diagnostics preserve each context's original kind, value, and
  source location. Replace reads of `ContextNote::label` with `note.to_string()` for display.
  Match `note.as_ref().kind` and `note.as_ref().value` for structured inspection. Replace
  `ContextNote` struct literals with `ContextNote::from(ContextRef::label(text, source))` or
  pass the appropriate typed `ContextRef` to preserve its identity.
  ([#119][] by [@waywardmonkeys][])

### Fixed

- Keep snapped glyph baselines aligned when scrolling through negative half-pixel positions.
  ([#167][] by [@waywardmonkeys][])
- Clarified that image buffer formats without an `Srgb` suffix preserve the renderer's
  output encoding. Callers that require sRGB bytes can request an explicit `Srgb`
  format where supported. Default readback bytes are unchanged.
  ([#151][] by [@waywardmonkeys][])
- Image brush validation requires nonzero width and height for both raster and external
  images. Match `InvalidImageDimensions { width, height }` to inspect the pixel dimensions.
  This replaces `InvalidBrush { what: "Brush::Image::dimensions" }` for external images.
  ([#123][] by [@waywardmonkeys][])
- Validation rejects NaN and infinite color components in solid brushes, gradient stops,
  blurred rounded rectangles, and flood and drop-shadow filters in a chain. Gradient errors
  identify the stop and component. Use finite channel values in the color's own color space
  and represent CSS missing components with the color's missing flags.
  ([#122][] by [@waywardmonkeys][])
- Validation reports the context of the outermost unmatched clip or group when a paint stream
  ends with that scope open, including after widget and paint-phase annotations have closed.
  ([#118][] by [@waywardmonkeys][])

## [0.0.2][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Added

- Diagnostics report zero-area filled rectangles, zero-opacity unfiltered source-over groups,
  and empty glyph runs. Use `Diagnostic::summary` or `DiagnosticKind::summary` to display a
  short message. ([#114][] by [@waywardmonkeys][])

- Isolated groups can retain a filter graph with `GroupRef::with_filter_graph`. Filter graphs
  describe filter regions, primitive inputs, color interpolation, and a selected output.
- Added `Image`, `ImageRef`, and `ExternalImage` so fills, strokes, glyph runs, and
  `Painter::draw_image` can sample either shared raster pixels or a resource bound by a
  renderer. Use `Scene::has_external_images` when deciding whether to cache rendered output.
  ([#74][] by [@waywardmonkeys][])
- Added a learning path, a guide to recording and rendering, and runnable examples. ([#51][])

### Changed

- `DiagnosticKind` is now non-exhaustive. Add a wildcard arm such as
  `_ => report(diagnostic.summary())` to handle new diagnostic kinds in downstream matches. ([#114][] by [@waywardmonkeys][])

- The validation, filter graph, and renderer error enums are now non-exhaustive. Add a fallback
  arm to downstream matches on these enums. ([#113][] by [@waywardmonkeys][])

- `Composite::new` preserves its alpha argument. Validation reports `InvalidAlpha` for values
  outside `0..=1` and for NaN. Callers that rely on saturation can pass `alpha.clamp(0.0, 1.0)`.
- Renamed `RenderContentError::InvalidScene` to `RenderContentError::InvalidSource`. Update pattern matches to the new name.
- Renderer implementations should call `RenderSource::paint_after_validation` after
  `RenderSource::validate` succeeds. Closure and custom sources now receive the shared
  validation checks while drawing. A recorded scene is checked once before drawing.
- `Scene::validate` and `ValidatingSink::finish` now return the same `validation::ValidationError`.
  Match on `error.kind` using `ValidationErrorKind` and read the active context from `error.contexts`.
  The existing `record::ValidateError` name also refers to this type.
  Retained scenes now check draw payloads and applied masks with the streaming rules.
  An undefined group mask ID returns `UndefinedMask`.
- For struct literals and direct assignment, wrap `GroupRef::filters` in
  `FilterEffectsRef::Chain` and `record::Group::filters` in `FilterEffects::Chain`.
  `GroupRef::with_filters` accepts a simple filter slice.
- Paint commands and retained scenes now use `imaging::Brush`, `BrushRef`, `ImageBrush`,
  and `ImageBrushRef`. Update explicit types and pattern matches in command sinks and
  retained-scene code. The `Painter` builders and `draw_image` still accept Peniko inputs
  through conversions. ([#74][] by [@waywardmonkeys][])
- Filter offsets and standard deviations now use `f64`. Convert existing `f32` inputs
  and set `filter_transform` to `Affine::IDENTITY` in group struct literals when filters
  already use destination coordinates. Use `GroupRef::with_filter_transform` for filters
  authored in local coordinates. Scene replay carries that transform with the group, and
  validation checks filter parameters and transforms. ([#77][] by [@waywardmonkeys][])
- Defined synthetic glyph emboldening as finite, nonnegative outline expansion along each
  glyph-local axis in font-size pixels. Adjust values previously supplied in device units.
  ([#79][] by [@waywardmonkeys][])
- Clarified how to configure the fill, stroke, and glyph-run builders.
  ([#70][] by [@ratmice][])

### Fixed

- A quarter turn correctly swaps the axes of a one-dimensional Gaussian blur.

- `TransparentDraw` now requires normal source-over blending. For glyph runs, it checks
  composite opacity, since color glyphs can paint with a transparent foreground brush. ([#114][] by [@waywardmonkeys][])
- Diagnostics for empty clips, empty groups, and identity groups report the context active at
  the opening command when context and drawing scopes cross.
- Clips attached to groups report the same geometry diagnostics as standalone clips.
  ([#115][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@ratmice]: https://github.com/ratmice
[@waywardmonkeys]: https://github.com/waywardmonkeys
[#51]: https://github.com/forest-rs/imaging/pull/51
[#70]: https://github.com/forest-rs/imaging/pull/70
[#74]: https://github.com/forest-rs/imaging/pull/74
[#77]: https://github.com/forest-rs/imaging/pull/77
[#79]: https://github.com/forest-rs/imaging/pull/79

[#113]: https://github.com/forest-rs/imaging/pull/113
[#114]: https://github.com/forest-rs/imaging/pull/114
[#115]: https://github.com/forest-rs/imaging/pull/115

[#118]: https://github.com/forest-rs/imaging/pull/118
[#119]: https://github.com/forest-rs/imaging/pull/119
[#121]: https://github.com/forest-rs/imaging/pull/121
[#122]: https://github.com/forest-rs/imaging/pull/122
[#123]: https://github.com/forest-rs/imaging/pull/123
[#124]: https://github.com/forest-rs/imaging/pull/124
[#126]: https://github.com/forest-rs/imaging/pull/126
[#135]: https://github.com/forest-rs/imaging/pull/135
[#137]: https://github.com/forest-rs/imaging/pull/137
[#140]: https://github.com/forest-rs/imaging/pull/140
[#144]: https://github.com/forest-rs/imaging/pull/144
[#150]: https://github.com/forest-rs/imaging/pull/150
[#151]: https://github.com/forest-rs/imaging/pull/151
[#154]: https://github.com/forest-rs/imaging/pull/154
[#155]: https://github.com/forest-rs/imaging/pull/155
[#156]: https://github.com/forest-rs/imaging/pull/156
[#157]: https://github.com/forest-rs/imaging/pull/157
[#158]: https://github.com/forest-rs/imaging/pull/158
[#159]: https://github.com/forest-rs/imaging/pull/159
[#163]: https://github.com/forest-rs/imaging/pull/163
[#167]: https://github.com/forest-rs/imaging/pull/167
[#171]: https://github.com/forest-rs/imaging/pull/171
[#173]: https://github.com/forest-rs/imaging/pull/173
[#176]: https://github.com/forest-rs/imaging/pull/176
[#182]: https://github.com/forest-rs/imaging/pull/182
[#183]: https://github.com/forest-rs/imaging/pull/183
[#184]: https://github.com/forest-rs/imaging/pull/184
[#185]: https://github.com/forest-rs/imaging/pull/185
[#187]: https://github.com/forest-rs/imaging/pull/187
[#188]: https://github.com/forest-rs/imaging/pull/188
[#189]: https://github.com/forest-rs/imaging/pull/189
[#194]: https://github.com/forest-rs/imaging/pull/194

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/compare/imaging-v0.0.2...imaging-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging-v0.0.1...imaging-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
