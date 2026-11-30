<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published `imaging_skia` release is [0.0.1](#001-2026-05-21), which was released on
2026-05-21. You can find its changes [documented below](#001-2026-05-21).

## [Unreleased]

### Added

- Isolated groups can evaluate branching filter graphs through native Skia image filters.
  The group transform positions the filter region and its primitives. Skia applies the graph
  output before the group mask and isolated clip. Unsupported configurations return
  `Error::UnsupportedFilter`. ([#95][])

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes.

- Renamed `Error::InvalidScene` to `Error::InvalidSource`. Update pattern matches to the new name.

- Updated `skia-safe` to 0.158.0. GPU rendering now reports Ganesh flush and submission failures
  before returning a texture or reading back pixels. Callers that exhaustively match
  `imaging_skia::Error` with the `gpu` feature enabled should handle `FlushGpuSurface`.

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[#95]: https://github.com/forest-rs/imaging/pull/95

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_skia-v0.0.1...HEAD
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_skia-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
