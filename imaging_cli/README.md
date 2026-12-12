# imaging_cli

The `imaging` command-line tool works with Imaging scene captures and SVG documents. Start with
`imaging --help`.

## Inspect and validate

```sh
cargo run -p imaging_cli -- inspect test_assets/archives/overstory-dashboard.imgscene
cargo run -p imaging_cli -- validate test_assets/archives/overstory-dashboard.imgscene
```

Use `inspect` to see the archive's format version, frame size, resource counts, and authored
context. Command and draw counts include the root drawing and all stored subscenes. Contexts
show their containing scene, zero-based command index, and source location when available.
The inventory describes the stored drawing, including commands in a semantically invalid scene.

Use `validate` to check archive integrity and the drawing's semantics. Validation exits with
status 0 on success and 1 on failure. Errors include authored context when available. Use
`replay` to check how a particular backend renders the drawing.

### Inspect captures from scripts

```sh
imaging inspect --json --bounds frame.imgscene
```

`--json` writes one JSON object to stdout. Schema version 1 has these fields.

- `schema_version` versions the report independently of the archive.
- `archive` contains the file format `version`, a `frame` with pixel `width` and `height`
  (or null), and counts for `subscenes`, `commands`, `draws`, `fonts` and `images`.
- `contexts` lists annotations in stored order. Each has a zero-based `subscene`
  (null for the root), a zero-based `command_index` within it, `kind`, `name` for
  named kinds, `value_type`, `value` and optional `source` (file, line and column).
  Integer values (`u64`, `i64`, `usize`) use decimal strings to keep every digit.
  Strings (`str`) and booleans (`bool`) use the corresponding JSON types.
- `masks` identifies each group's `subscene` and `command_index`, its source
  `mask_subscene`, affine `transform` and `mode`. Modes are `alpha`, `luminance`
  (sRGB) and `linear_luminance` (linear sRGB).
- `bounds` appears with `--bounds`. Both `conservative` and `estimate` have a
  `kind` of `empty` or `unknown` when no rectangle is available. Otherwise the
  kinds are `bounded` and `estimated`, respectively, with a `rect` of
  `[x0, y0, x1, y1]` in scene coordinates.

`--bounds` also works in text mode. It rebuilds and validates the drawing, so an
invalid scene fails before any output. Omit it to inspect a broken recording.
Geometric bounds exclude rasterization effects and can extend outside the frame.
Never use the preview estimate for culling.

## Replay

Replay a capture to PNG using its recorded frame size. Use `.imgscene` for capture filenames.
The command also accepts `.zip` captures. The preview command
`imaging_scene_player <archive> <output>` is now `imaging replay <archive> <output>`.

```sh
cargo run -p imaging_cli -- replay test_assets/archives/overstory-dashboard.imgscene out.png
```

Replay defaults to Skia CPU. Use `--backend tiny-skia` or `--backend vello-cpu` to reproduce
behavior on another CPU backend. For GPU rendering, use `--backend vello-hybrid` with
either `replay` or `render-svg`. This requests a headless wgpu device using Metal,
Vulkan or Direct3D 12. If device creation or rendering fails, the command reports
the error on stderr and exits without falling back to a CPU renderer.

```sh
imaging replay --backend vello-hybrid test_assets/archives/overstory-dashboard.imgscene gpu.png
```

To override the recorded dimensions or open a drawing-only archive, supply the size before the output path.

```sh
cargo run -p imaging_cli -- replay test_assets/archives/showcase.imgscene 512 512 out.png
```

## Render and capture an SVG

Render a trusted SVG or SVGZ at its intrinsic size with Skia CPU. The importer can
read local images referenced by the document. Relative paths resolve beside the SVG.

```sh
imaging render-svg illustration.svg preview.png
imaging render-svg --backend tiny-skia --capture illustration.imgscene illustration.svg tiny.png
imaging replay --backend vello-cpu illustration.imgscene vello.png
```

Use `--capture` to save the drawing before rendering. If the chosen backend rejects
an effect, you can still inspect the capture or try another renderer. The capture
contains the drawing produced by the SVG adapter, including resolved images and
text outlines. SVG features the adapter approximated or skipped are reported on
stderr. Those warnings are separate from the captured drawing.

Text uses installed fonts by default. For reproducible outlines, use
`--font path/to/font.ttf` to restrict font lookup to one font file. Text without a
matching font or glyph may be missing. Replay needs neither the SVG nor its fonts.
