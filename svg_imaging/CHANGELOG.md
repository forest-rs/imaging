<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `svg_imaging` are for [0.0.2](#002-2026-12-01).

## [Unreleased]

### Added

- Preserve SVG pattern fills and strokes as shared scene tiles, including their transforms and opacity.
- Preserve `color-interpolation="linearRGB"` on SVG gradients.

### Changed

- Updated to `usvg` 0.51. `ParseOptions` now holds parser settings in `options` and
  resource resolvers in `resolvers`. Move font loading to a `usvg::FontdbResolver` and
  assign it to `options.resolvers.font`. Assign custom image callbacks to
  `options.resolvers.image_href`. Image callbacks now receive the active resolvers as
  their third argument. Default parsing calls stay the same. Use `svg_imaging::usvg`
  or update your direct `usvg` dependency to 0.51 when passing a parsed tree.

### Fixed

- Interpolate SVG gradient opacity separately from color.
- Preserve linear-light coverage in SVG luminance masks on backends that support it.
- Use the resolved SVG filter primitive subregions for both linear chains and graphs,
  including cropping the result of `feOffset`.

## [0.0.2][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Added

- Lower SVG filter graphs with named inputs, per-primitive color spaces and regions, and
  retained `feImage` scenes.
- Lower ordered SVG filter chains of `feFlood`, `feOffset`, and sRGB `feGaussianBlur` and
  `feDropShadow`, preserving filter regions and applying group clips, masks, and opacity
  after filtering.

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. SVG parse errors
  expose the underlying `usvg` error through `Error::source`. ([#113][] by [@waywardmonkeys][])

- `svg_imaging` now explicitly requires `std`. Remove `std` and `libm` from the
  features listed on `svg_imaging` dependencies, and remove any forwarding entries
  for `svg_imaging/std` or `svg_imaging/libm` from your crate features.
- Updated the SVG parser to `usvg` 0.50, which preserves the SVG `lighter` composite operator in parsed filter trees. Applications that pass their own `usvg::Tree` or `usvg::Options` to `SvgDocument` should update their `usvg` dependency to 0.50.
- Consumers inspecting recorded SVG scenes should match on `imaging::Brush` and read image dimensions with `width()` and `height()`. ([#74][])

### Fixed

- Corrected placement of transformed clip paths and reusable masks. Compound clipping
  now unions independently filled children, preserving their fill rules and nested clips.
  ([#78][] by [@waywardmonkeys][])
- Preserved nested SVG masks and mask references, and applied group opacity and blending
  once to the isolated result. ([#78][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#74]: https://github.com/forest-rs/imaging/pull/74
[#78]: https://github.com/forest-rs/imaging/pull/78

[#113]: https://github.com/forest-rs/imaging/pull/113

[Unreleased]: https://github.com/forest-rs/imaging/compare/svg_imaging-v0.0.2...HEAD
[0.0.2]: https://github.com/forest-rs/imaging/compare/svg_imaging-v0.0.1...svg_imaging-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/svg_imaging-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
