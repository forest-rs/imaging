<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_cli` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Install the `imaging` binary to inspect, validate and replay scene captures.
  ([#130][] and [#131][] by [@waywardmonkeys][])
- Render SVGs, save captures, and export recordings as self-contained SVG.
  ([#162][] and [#177][] by [@waywardmonkeys][])
- Inspect draws, bounds and resources in text or JSON. Replay to PNG with
  Skia CPU, tiny-skia, Vello CPU or Vello GPU.
  ([#164][], [#165][], [#175][], and [#189][] by [@waywardmonkeys][])

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#130]: https://github.com/forest-rs/imaging/pull/130
[#131]: https://github.com/forest-rs/imaging/pull/131
[#162]: https://github.com/forest-rs/imaging/pull/162
[#164]: https://github.com/forest-rs/imaging/pull/164
[#165]: https://github.com/forest-rs/imaging/pull/165
[#175]: https://github.com/forest-rs/imaging/pull/175
[#177]: https://github.com/forest-rs/imaging/pull/177
[#189]: https://github.com/forest-rs/imaging/pull/189

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_cli-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/releases/tag/imaging_cli-v0.0.3

[MSRV]: README.md#minimum-supported-rust-version
