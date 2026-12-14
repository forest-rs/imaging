<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `velato_imaging` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Translate animated Gaussian blur, drop shadow, fill, and tint to Imaging group filters.
  Fill and tint use color matrices, which are supported by the Skia backend.
  ([#126][] by [@waywardmonkeys][])

### Changed

- Updated the re-exported Velato to 0.13. Use `Layer::matte` and `Layer::is_matte_source`
  in place of `Layer::mask_layer` and `Layer::is_mask`. Parent and matte references
  now use `LayerReference`.
  ([#126][] by [@waywardmonkeys][])

### Fixed

- `RendererExt` returns Velato frame evaluation failures as `Error::Evaluation`.
  ([#126][] by [@waywardmonkeys][])

## [0.0.2][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. ([#113][] by [@waywardmonkeys][])

- Updated the re-exported Velato to 0.12. Custom implementations of `velato::RenderSink` must implement `draw_image`.
  Use `ImagingSink::with_images` to render raster layers from decoded images keyed by Lottie asset ID.

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#113]: https://github.com/forest-rs/imaging/pull/113

[#126]: https://github.com/forest-rs/imaging/pull/126

[Unreleased]: https://github.com/forest-rs/imaging/compare/velato_imaging-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/compare/velato_imaging-v0.0.2...velato_imaging-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/compare/velato_imaging-v0.0.1...velato_imaging-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/velato_imaging-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
