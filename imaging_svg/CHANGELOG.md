<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_svg` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Export recorded scenes as self-contained SVG with embedded raster images,
  outlined glyphs, masks and supported filters.
  ([#177][] by [@waywardmonkeys][])
- Label glyph outlines when the recording includes source text. Report
  unsupported operations with their authored context.
  ([#180][] by [@waywardmonkeys][])

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#177]: https://github.com/forest-rs/imaging/pull/177
[#180]: https://github.com/forest-rs/imaging/pull/180

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_svg-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/releases/tag/imaging_svg-v0.0.3

[MSRV]: README.md#minimum-supported-rust-version
