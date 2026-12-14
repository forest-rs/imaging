<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_wgpu` are for [0.0.4](#004-2026-12-14).

## [Unreleased]

## [0.0.4][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Changed

- Use Imaging 0.0.3 for render targets and renderer traits. Update `imaging` and
  `imaging_wgpu` together so both sides of a renderer use the same types.
  ([#190][] by [@waywardmonkeys][])

## [0.0.3][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Added

- Added `request_headless_device` to request an adapter, device, and queue for offscreen rendering.
- Added `TextureImageRenderer` and `TextureImageError` for binding caller-owned textures
  to `imaging::ExternalImage` handles. Encoded scenes retain their bindings after unbinding.
  ([#74][] by [@waywardmonkeys][])

### Changed

- Texture image, target, renderer, and headless initialization errors are now non-exhaustive. Add a
  fallback arm to downstream matches. ([#113][] by [@waywardmonkeys][])

- `TextureRenderer` implementations must now implement `create(adapter, device, queue)`.
  Delegate to the backend constructor and map initialization failures to `TextureRendererError`.
  Existing callers can continue to use the concrete constructors.
- Updated to `wgpu` 30.0.2 and removed the `wgpu-27`, `wgpu-28`, and `wgpu-29` features.
  Replace imports from `v27`, `v28`, or `v29` with the crate-root `wgpu`, `TextureRenderer`,
  and `TextureViewTarget` exports. Upgrade the device, queue, and targets to `wgpu` 30.

- `TextureRenderer::render_source_texture` now returns `wgpu::Texture` directly. Remove
  `type Texture` from trait implementations, replace `R::Texture` with `wgpu::Texture`,
  and simplify bounds such as `R: TextureRenderer<Texture = wgpu::Texture>` to `R: TextureRenderer`. ([#112][] by [@waywardmonkeys][])

## [0.0.2][] (2026-05-30)

This release has an [MSRV][] of 1.92.

### Changed

- Bumped the default renderer lane to `wgpu` 29 while keeping `wgpu` 27 and 28 available through
  explicit version features and modules. ([#64][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys

[#64]: https://github.com/forest-rs/imaging/pull/64

[#74]: https://github.com/forest-rs/imaging/pull/74

[#112]: https://github.com/forest-rs/imaging/pull/112
[#113]: https://github.com/forest-rs/imaging/pull/113

[#190]: https://github.com/forest-rs/imaging/pull/190

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_wgpu-v0.0.4...HEAD
[0.0.4]: https://github.com/forest-rs/imaging/compare/imaging_wgpu-v0.0.3...imaging_wgpu-v0.0.4
[0.0.3]: https://github.com/forest-rs/imaging/compare/imaging_wgpu-v0.0.2...imaging_wgpu-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_wgpu-v0.0.1...imaging_wgpu-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_wgpu-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
