<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_skia` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

### Fixed

- Zero-width strokes, including stroked glyphs, paint nothing instead of a hairline.
  ([#196][] by [@waywardmonkeys][])

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Render scene patterns with a native repeating picture shader.
  ([#159][] by [@waywardmonkeys][])
- Isolated groups can apply a filter chain or graph to their parent layer. The filtered
  backdrop combines with the isolated foreground before masking, clipping and compositing.
  ([#137][] and [#183][] by [@waywardmonkeys][])

### Changed

- Pass `u32` dimensions to CPU scene and picture methods. Convert existing `u16` arguments
  with `u32::from`. The renderer resizes reusable output images and returns `Error::Target`
  for invalid dimensions.
  ([#189][] by [@waywardmonkeys][])
- `SkiaCpuRenderer::render_scene` and `render_scene_into` return `SceneRenderError` with
  authored scopes, including those in masked groups and filter image scenes. Match
  `failure.error` to handle a specific Skia error.
  ([#135][] by [@waywardmonkeys][])

### Fixed

- Apply variable-font coordinates to nonzero collection faces on Windows.
  ([#130][] by [@waywardmonkeys][])
- Keep RGBA and BGRA readback consistent on sRGB targets by applying the transfer function once.
  ([#151][] by [@waywardmonkeys][])
- Preserve odd-length dash patterns and distinct start and end caps.
  ([#148][] by [@waywardmonkeys][])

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

[#135]: https://github.com/forest-rs/imaging/pull/135
[#137]: https://github.com/forest-rs/imaging/pull/137
[#148]: https://github.com/forest-rs/imaging/pull/148
[#151]: https://github.com/forest-rs/imaging/pull/151
[#159]: https://github.com/forest-rs/imaging/pull/159
[#183]: https://github.com/forest-rs/imaging/pull/183
[#189]: https://github.com/forest-rs/imaging/pull/189
[#196]: https://github.com/forest-rs/imaging/pull/196

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_skia-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/compare/imaging_skia-v0.0.2...imaging_skia-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_skia-v0.0.1...imaging_skia-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_skia-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
