<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_tiny_skia` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

### Fixed

- Zero-width strokes paint nothing instead of a hairline.
  ([#196][] by [@waywardmonkeys][])

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Empty and oversized render targets return `Error::Target`. Scene rendering returns
  straight RGBA8 with the rendered alpha preserved.
  ([#189][] by [@waywardmonkeys][])
- Render scene patterns as repeating images with up to 4096 pixels per tile axis.
  ([#159][] by [@waywardmonkeys][])
- Support isolated group backdrop chains on both `std` and `libm` targets.
  Offsets, floods, transparent-edge blurs and drop shadows sample the immediate
  parent before group masking, clipping and compositing.
  ([#158][] by [@waywardmonkeys][])
- Evaluate foreground and backdrop graphs with Filtra on standard-library targets,
  including branching, independent sampling and output regions, mirrored edge
  sampling, color spaces and recorded filter images.
  ([#141][], [#184][], [#185][], and [#188][] by [@waywardmonkeys][])

### Fixed

- Rasterize subpixel glyphs consistently across the origin, regardless of cache history.
  ([#167][] by [@waywardmonkeys][])
- Support straight-alpha gradient interpolation and improve linear-light sRGB stop sampling.
  ([#139][] by [@waywardmonkeys][])
- Preserve the requested premultiplied interpolation for gradient stops with different opacities.
  ([#143][] by [@waywardmonkeys][])
- Keep cached outlines separate for different variable-font coordinates.
  ([#146][] by [@waywardmonkeys][])
- Stroke glyph outlines after applying their local transform.
  ([#149][] by [@waywardmonkeys][])
- Apply opacity once to solid glyphs and cached images.
  ([#153][] by [@waywardmonkeys][])
- Preserve odd-length dash patterns and distinct start and end caps.
  ([#148][] by [@waywardmonkeys][])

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

[#139]: https://github.com/forest-rs/imaging/pull/139
[#141]: https://github.com/forest-rs/imaging/pull/141
[#143]: https://github.com/forest-rs/imaging/pull/143
[#146]: https://github.com/forest-rs/imaging/pull/146
[#148]: https://github.com/forest-rs/imaging/pull/148
[#149]: https://github.com/forest-rs/imaging/pull/149
[#153]: https://github.com/forest-rs/imaging/pull/153
[#158]: https://github.com/forest-rs/imaging/pull/158
[#159]: https://github.com/forest-rs/imaging/pull/159
[#167]: https://github.com/forest-rs/imaging/pull/167
[#184]: https://github.com/forest-rs/imaging/pull/184
[#185]: https://github.com/forest-rs/imaging/pull/185
[#188]: https://github.com/forest-rs/imaging/pull/188
[#189]: https://github.com/forest-rs/imaging/pull/189
[#196]: https://github.com/forest-rs/imaging/pull/196

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_tiny_skia-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/compare/imaging_tiny_skia-v0.0.2...imaging_tiny_skia-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/releases/tag/imaging_tiny_skia-v0.0.2

[MSRV]: README.md#minimum-supported-rust-version-msrv
