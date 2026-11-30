<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published `imaging_tiny_skia` release is [0.0.1](#001-2026-xx-xx), which was released
on 2026-XX-XX. You can find its changes [documented below](#001-2026-xx-xx).

## [Unreleased]

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes.

- Renamed `Error::InvalidScene` to `Error::InvalidSource`. Update pattern matches to the new name.

### Fixed

- Empty clip paths and zero-area clip intersections suppress drawing until popped. Isolated groups
  preserve inherited clips when popping their own clips.

## [0.0.1][] (2026-XX-XX)

This release has an [MSRV][] of 1.92.

This is the initial release.

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_tiny_skia-v0.0.1...HEAD
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_tiny_skia-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
