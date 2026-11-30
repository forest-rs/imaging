<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published `velato_imaging` release is [0.0.1](#001-2026-05-21), which was released on
2026-05-21. You can find its changes [documented below](#001-2026-05-21).

## [Unreleased]

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches.

- Updated the re-exported Velato to 0.12. Custom implementations of `velato::RenderSink` must implement `draw_image`.
  Use `ImagingSink::with_images` to render raster layers from decoded images keyed by Lottie asset ID.

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[Unreleased]: https://github.com/forest-rs/imaging/compare/velato_imaging-v0.0.1...HEAD
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/velato_imaging-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
