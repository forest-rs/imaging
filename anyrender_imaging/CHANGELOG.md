<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `anyrender_imaging` are for [0.0.3](#003-2026-12-14).

## [Unreleased]

## [0.0.3][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Record AnyRender 0.16 painters and scenes as validated Imaging scenes.
  ([#178][] by [@waywardmonkeys][])
- Translate patterns, masks, foreground filters and backdrop filters.
  Report unsupported operations when finishing a drawing.
  ([#178][], [#181][], [#182][], and [#185][] by [@waywardmonkeys][])

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#178]: https://github.com/forest-rs/imaging/pull/178
[#181]: https://github.com/forest-rs/imaging/pull/181
[#182]: https://github.com/forest-rs/imaging/pull/182
[#185]: https://github.com/forest-rs/imaging/pull/185

[Unreleased]: https://github.com/forest-rs/imaging/compare/anyrender_imaging-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/releases/tag/anyrender_imaging-v0.0.3

[MSRV]: README.md#minimum-supported-rust-version
