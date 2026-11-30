<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published `imaging_vello_cpu` release is [0.0.2](#002-2026-05-30), which was released
on 2026-05-30. You can find its changes [documented below](#002-2026-05-30).

## [Unreleased]

### Added

- Groups support ordered filter chains. Gaussian blurs accept independent horizontal and vertical
  standard deviations in destination coordinates. Drop shadows require equal deviations. Filters
  that need a non-axis-aligned blur kernel return `Error::UnsupportedFilter`. ([#75][], [#77][])
- Glyph runs support synthetic emboldening along each glyph-local axis in font-size pixels.
  ([#79][])

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes.

- Updated to `vello_cpu` 0.4, `vello_common` 0.4, and Glifo 0.5. ([#83][])
- Use `imaging::Image::Raster` for image brushes on this backend. Renderer-bound images return
  `Error::UnsupportedExternalImage`. ([#74][])
- Renamed `Error::InvalidScene` to `Error::InvalidSource`. Update pattern matches to the new name.
- Groups containing a filter graph return `Error::UnsupportedFilter`. Use an ordered filter chain on this backend. ([#94][])

### Fixed

- Return errors for unrenderable glyphs and unsupported group filter parameters.
  ([#73][] and [#75][] by [@waywardmonkeys][])

## [0.0.2][] (2026-05-30)

This release has an [MSRV][] of 1.92.

### Changed

- Updated the backend to `vello_cpu` 0.0.9 and `vello_common` 0.0.9.
  ([#64][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys

[#64]: https://github.com/forest-rs/imaging/pull/64
[#74]: https://github.com/forest-rs/imaging/pull/74
[#75]: https://github.com/forest-rs/imaging/pull/75
[#77]: https://github.com/forest-rs/imaging/pull/77
[#79]: https://github.com/forest-rs/imaging/pull/79
[#83]: https://github.com/forest-rs/imaging/pull/83

[#73]: https://github.com/forest-rs/imaging/pull/73
[#94]: https://github.com/forest-rs/imaging/pull/94

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_vello_cpu-v0.0.2...HEAD
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_vello_cpu-v0.0.1...imaging_vello_cpu-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_vello_cpu-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
