<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_vello_cpu` are for [0.0.4](#004-2026-12-14).

## [Unreleased]

## [0.0.4][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Render sequential foreground filter graphs with native layers and per-step clips.
  `filter_layers` prepares the layers for both Vello backends. Existing calls need no changes.
  ([#187][] by [@waywardmonkeys][])
- Render scene patterns as repeating images with up to 4096 pixels per tile axis.
  ([#159][] by [@waywardmonkeys][])
- `VelloCpuRenderer::reset_and_shrink` clears render state and releases cached resources.
  ([#133][] by [@waywardmonkeys][])
- `VelloCpuRenderer::new_with_hint_cache_config` controls the number of cached glyph hinting instances.
  ([#133][] by [@waywardmonkeys][])

### Changed

- Pass `u32` dimensions to the renderer. Use `VelloCpuRenderer::default()` for
  automatic sizing, or propagate `new(width, height)?` and `new_with_hint_cache_config(...)?`
  when streaming to a fixed initial target. Oversized targets return `Error::DimensionsTooLarge`.
  ([#172][] by [@waywardmonkeys][])
- `VelloCpuRenderer::render_scene` and `render_scene_into` return `SceneRenderError` with
  authored scopes, including those in applied masks. Match `failure.error` to handle
  a specific Vello CPU error.
  ([#135][] by [@waywardmonkeys][])
- Updated Vello CPU and Vello Common to 0.5 and Glifo to 0.6.
  ([#126][] by [@waywardmonkeys][])
- Resizing reuses the render context and glyph resources while clearing cached masks.
  ([#133][] by [@waywardmonkeys][])
- Repeated image and pattern draws can share the last converted pixmap within a frame.
  ([#163][] by [@waywardmonkeys][])

### Fixed

- Keep filter layers working when another dependency enables `vello_cpu/multithreading`.
  ([#187][] by [@waywardmonkeys][])
- Animated masks now retain at most 16 recently used masks and 16 MiB of coverage per renderer.
  ([#147][] by [@waywardmonkeys][])

## [0.0.3][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Added

- Groups support ordered filter chains. Gaussian blurs accept independent horizontal and vertical
  standard deviations in destination coordinates. Drop shadows require equal deviations. Filters
  that need a non-axis-aligned blur kernel return `Error::UnsupportedFilter`. ([#75][], [#77][])
- Glyph runs support synthetic emboldening along each glyph-local axis in font-size pixels.
  ([#79][])

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes. ([#113][] by [@waywardmonkeys][])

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

[#113]: https://github.com/forest-rs/imaging/pull/113

[#126]: https://github.com/forest-rs/imaging/pull/126
[#133]: https://github.com/forest-rs/imaging/pull/133
[#135]: https://github.com/forest-rs/imaging/pull/135
[#147]: https://github.com/forest-rs/imaging/pull/147
[#159]: https://github.com/forest-rs/imaging/pull/159
[#163]: https://github.com/forest-rs/imaging/pull/163
[#172]: https://github.com/forest-rs/imaging/pull/172
[#187]: https://github.com/forest-rs/imaging/pull/187

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_vello_cpu-v0.0.4...HEAD
[0.0.4]: https://github.com/forest-rs/imaging/compare/imaging_vello_cpu-v0.0.3...imaging_vello_cpu-v0.0.4
[0.0.3]: https://github.com/forest-rs/imaging/compare/imaging_vello_cpu-v0.0.2...imaging_vello_cpu-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_vello_cpu-v0.0.1...imaging_vello_cpu-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_vello_cpu-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
