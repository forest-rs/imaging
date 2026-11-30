<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published `imaging_vello_hybrid` release is [0.0.2](#002-2026-05-30), which was
released on 2026-05-30. You can find its changes [documented below](#002-2026-05-30).

## [Unreleased]

### Added

- `VelloHybridRenderer::new_with_settings` accepts native Vello GPU render settings.
  Existing callers can continue using `new`. Use `default_memory_settings` as the starting
  point when adjusting Imaging's layer or glyph-atlas budget.

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes.

- Renamed `Error::InvalidScene` to `Error::InvalidSource`. Update pattern matches to the new name.

- Applications select graphics backends through their `wgpu` 30 dependency. Add `wgpu = "30.0.2"`
  to keep using the default backends.

### Fixed

- Groups and filters can now use intermediate textures wider or taller than 4096 pixels when the GPU device supports them.

## [0.0.2][] (2026-05-30)

This release has an [MSRV][] of 1.92.

### Changed

- Updated the backend to `vello_hybrid` 0.0.9 and `wgpu` 29.
  ([#64][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys

[#64]: https://github.com/forest-rs/imaging/pull/64

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_vello_hybrid-v0.0.2...HEAD
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_vello_hybrid-v0.0.1...imaging_vello_hybrid-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_vello_hybrid-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
