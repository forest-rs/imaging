<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_tiny_skia` are for [0.0.2](#002-2026-12-01).

## [Unreleased]

### Added

- Empty and oversized render targets return `Error::Target`. Scene rendering returns straight RGBA8 with the rendered alpha preserved.
- Render scene patterns as repeating images with up to 4096 pixels per tile axis.
- Support isolated group backdrop chains on both `std` and `libm` targets.
  Offsets, floods, transparent-edge blurs and drop shadows sample the immediate
  parent before group masking, clipping and compositing.

- Evaluate group filter graphs with Filtra on standard-library targets, including branching,
  per-primitive crops and color spaces, and recorded filter images. The linear filter-chain
  path remains available on alloc-only targets.

### Fixed

- Rasterize subpixel glyphs consistently across the origin, regardless of cache history.
- Support straight-alpha gradient interpolation and improve linear-light sRGB stop sampling.
- Preserve the requested premultiplied interpolation for gradient stops with different opacities.

## [0.0.2][] (2026-12-01)

This release has an [MSRV][] of 1.92.

This is the first crates.io release of the tiny-skia CPU backend.

- Render recorded scenes and streaming commands into RGBA8 buffers with `TinySkiaRenderer`.
  The default configuration uses `std`. For alloc-only targets, disable default features and
  enable `libm`.
- Supports alpha and luminance masks, ordered group filter chains, and synthetic glyph
  emboldening. Group filter graphs return `Error::UnsupportedFilter`. ([#94][])
- For users of the Git version, update pattern matches from `Error::InvalidScene` to
  `Error::InvalidSource`.

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes. ([#113][] by [@waywardmonkeys][])

### Fixed

- Empty clip paths and zero-area clip intersections suppress drawing until popped. Isolated groups
  preserve inherited clips when popping their own clips. ([#116][] by [@waywardmonkeys][])

[#94]: https://github.com/forest-rs/imaging/pull/94

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#113]: https://github.com/forest-rs/imaging/pull/113
[#116]: https://github.com/forest-rs/imaging/pull/116

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_tiny_skia-v0.0.2...HEAD
[0.0.2]: https://github.com/forest-rs/imaging/releases/tag/imaging_tiny_skia-v0.0.2

[MSRV]: README.md#minimum-supported-rust-version-msrv
