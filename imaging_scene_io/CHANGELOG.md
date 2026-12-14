<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_scene_io` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Capture, inspect and replay v1 `.imgscene` archives with typed context,
  embedded fonts and images, and shared subscenes.
  ([#130][], [#152][], [#159][], and [#188][] by [@waywardmonkeys][])
- Freeze external images at capture time. Preserve supplied source text and
  original fonts by default, with options to omit text or subset fonts.
  ([#130][] and [#176][] by [@waywardmonkeys][])

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#130]: https://github.com/forest-rs/imaging/pull/130
[#152]: https://github.com/forest-rs/imaging/pull/152
[#159]: https://github.com/forest-rs/imaging/pull/159
[#176]: https://github.com/forest-rs/imaging/pull/176
[#188]: https://github.com/forest-rs/imaging/pull/188

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_scene_io-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/releases/tag/imaging_scene_io-v0.0.3

[MSRV]: README.md#minimum-supported-rust-version
