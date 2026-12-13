<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_skia` are for [0.0.2](#002-2026-12-01).

## [Unreleased]

### Added

- Pass `u32` dimensions to CPU scene and picture methods. Convert existing `u16` arguments with `u32::from`. The renderer resizes reusable output images and returns `Error::Target` for invalid dimensions.
- Render scene patterns with a native repeating picture shader.
- Isolated groups can filter pixels already drawn in their immediate parent. The filtered
  backdrop combines with the isolated foreground before masking, clipping and compositing.

### Changed

- `SkiaCpuRenderer::render_scene` and `render_scene_into` return `SceneRenderError` with
  authored scopes, including those in masked groups and filter image scenes. Match
  `failure.error` to handle a specific Skia error.

### Fixed

- Apply variable-font coordinates to nonzero collection faces on Windows.
  ([#130][] by [@waywardmonkeys][])

## [0.0.2][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Added

- Isolated groups can evaluate branching filter graphs through native Skia image filters.
  The group transform positions the filter region and its primitives. Skia applies the graph
  output before the group mask and isolated clip. Unsupported configurations return
  `Error::UnsupportedFilter`. ([#95][])
- Added synthetic glyph emboldening with independent horizontal and vertical outline
  expansion. ([#79][] by [@waywardmonkeys][])
- `SkiaRenderer` implements `TextureRenderer::create(adapter, device, queue)` for GPU resources owned by the caller. With the `gpu` feature enabled, Skia uses the adapter to select its Ganesh backend. ([#99][])

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes. ([#113][] by [@waywardmonkeys][])

- Renamed `Error::InvalidScene` to `Error::InvalidSource`. Update pattern matches to the new name.
- Updated `skia-safe` to 0.158.0. GPU rendering now reports Ganesh flush and submission failures
  before returning a texture or reading back pixels. Callers that exhaustively match
  `imaging_skia::Error` with the `gpu` feature enabled should handle `FlushGpuSurface`.
- Native Skia layers now render alpha and luminance masks on raster and GPU canvases
  and in recorded pictures. Remove calls to `clear_cached_masks` and configuration of
  `mask_cache_total_bytes_limit` or `with_mask_cache_total_bytes_limit`.
  ([#75][] by [@waywardmonkeys][] and [@jrmoulton][])
- Renderer-bound image handles return `UnsupportedExternalImage`. Use
  `imaging::Image::Raster` with Skia. ([#74][] by [@waywardmonkeys][])
- The Apple font collection reader now uses oaty 0.3. ([#104][])

### Fixed

- GPU readback now returns unpremultiplied pixels, respects the target stride, and rejects
  undersized buffers. ([#74][] by [@waywardmonkeys][])
- Group filters run before masks and isolated clips, and transformed replay preserves
  filter offsets and blur kernels. ([#75][] and [#77][] by [@waywardmonkeys][] and
  [@jrmoulton][])
- Apply affine transforms to individual glyphs before placement, preserving run-space
  brushes and outline strokes.

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[#95]: https://github.com/forest-rs/imaging/pull/95

[@jrmoulton]: https://github.com/jrmoulton
[@waywardmonkeys]: https://github.com/waywardmonkeys
[#74]: https://github.com/forest-rs/imaging/pull/74
[#75]: https://github.com/forest-rs/imaging/pull/75
[#77]: https://github.com/forest-rs/imaging/pull/77
[#79]: https://github.com/forest-rs/imaging/pull/79
[#99]: https://github.com/forest-rs/imaging/pull/99
[#104]: https://github.com/forest-rs/imaging/pull/104

[#113]: https://github.com/forest-rs/imaging/pull/113
[#130]: https://github.com/forest-rs/imaging/pull/130

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_skia-v0.0.2...HEAD
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_skia-v0.0.1...imaging_skia-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_skia-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
