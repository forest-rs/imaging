# imaging_cli

[![Crates.io](https://img.shields.io/crates/v/imaging_cli.svg)](https://crates.io/crates/imaging_cli)

The `imaging` command-line tool works with Imaging scene captures and SVG documents. Install it
with `cargo install imaging_cli --locked`, then run `imaging --help`. To try it without a
checkout, create your first capture from an SVG.

```sh
imaging render-svg --capture frame.imgscene illustration.svg preview.png
imaging inspect --draws --bounds frame.imgscene
imaging validate frame.imgscene
```

Examples using `test_assets/` run from the [workspace](https://github.com/forest-rs/imaging).

## Inspect and validate

```sh
cargo run -p imaging_cli -- inspect test_assets/archives/overstory-dashboard.imgscene
cargo run -p imaging_cli -- validate test_assets/archives/overstory-dashboard.imgscene
```

Use `inspect` to see the archive's format version, frame size, resource counts, and authored
context. Command and draw counts include the root drawing and all stored subscenes. Contexts
show their containing scene, zero-based command index, and source location when available.
The inventory describes the stored drawing, including commands in a semantically invalid scene.

Use `--draws` to see what each draw paints and `--resources` to list font and image
metadata. The flags work independently, in text or JSON, without rebuilding the scene.

```sh
imaging inspect --draws --resources test_assets/archives/overstory-dashboard.imgscene
```

Use `imaging inspect --text frame.imgscene` to print the original strings and
cluster counts for annotated glyph runs. The bundled captures
have no source strings. The CLI never infers text from glyph IDs. Both text
and JSON reports omit these strings unless you request `--text`.

In this capture, root command 93 is draw 89. It paints image 0 at (694, 32) under
context command 88, “capture check viewport”. The resource table identifies image 0
as a 240 × 160 premultiplied RGBA image. Font 0 has its own independent ID.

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
- `draws` appears with `--draws`. Every draw has a `subscene`, `command_index` and
  zero-based `draw_index` counting only draws in that scene. Follow
  `context_command_index` to the innermost context and its `parent_command_index`
  links within that scene. Null ends the chain. Shared scenes appear once, with
  their own contexts. Indices identify stored commands within one archive.
  - `kind` is `fill`, `stroke`, `glyph_run` or `blurred_rounded_rect`. Shape summaries
    include rectangles, corner radii clockwise from top left, or path element counts.
    Glyph runs identify `font_id`, original `face_index`, size, glyph count and alignment.
  - `transform`, `brush_transform` and `glyph_transform` use `[a, b, c, d, e, f]` affine
    coefficients. Optional transforms are null when absent. `blend`, `alpha` and
    `anti_aliasing` describe the draw before any enclosing groups.
  - `brush.kind` is `solid` (sRGB `rgba`), `gradient` (type and stop count), `image`
    (`image_id` and `sampler`) or `pattern` (`pattern_subscene` and `tile`).
- `text` appears with `--text`. Each annotated run has the same `subscene`,
  `command_index`, `draw_index` and `context_command_index` as its draw.
  `text` holds the source string, `direction` is `ltr` or `rtl`, and `clusters`
  lists `[UTF-8 byte count, glyph count]` pairs in logical order. An empty
  array means no source text was recorded. Run order follows stored commands.
- `resources` appears with `--resources`. Look up each resource by `kind` (`font` or
  `image`) and `id`. Each entry has an archive `path`, `bytes` and `sha256` of the
  font or decoded pixels. For fonts, a non-null `stored_face` overrides the authored
  face for replay. Images include `width`, `height`, `format` and `alpha_type`.
  Image format, alpha type, sampling and blend enums use Peniko's serialized names.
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
behavior on another CPU backend. For GPU rendering, use `--backend vello-gpu` with
either `replay` or `render-svg`. This requests a headless wgpu device using Metal,
Vulkan or Direct3D 12. If device creation or rendering fails, the command reports
the error on stderr and exits without falling back to a CPU renderer.

```sh
imaging replay --backend vello-gpu test_assets/archives/overstory-dashboard.imgscene gpu.png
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

## Export an archive as SVG

```sh
imaging export-svg test_assets/archives/showcase.imgscene card.svg
imaging export-svg drawing.imgscene 800 600 drawing.svg
```

The first form uses the captured frame size. Supply width and height to set a
different viewport or export a drawing-only archive. The drawing stays at its
authored scale. No display, GPU or installed fonts are required.

The document embeds images in PNG format and draws glyphs as paths. When the
capture includes source text, each outlined run carries its original string in
an `aria-label` attribute and its direction in `direction`. These labels are readable
in the SVG source. To omit them, capture with `SerializeConfig::with_source_text(false)`.
The outlines still cannot be selected as text.

Unsupported effects, including backdrop filters and filter graphs, fail the
export before the output is written. See
[imaging_svg](https://docs.rs/imaging_svg) for viewer and fidelity limits.

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either [Apache License 2.0](https://github.com/forest-rs/imaging/blob/main/LICENSE-APACHE)
or [MIT](https://github.com/forest-rs/imaging/blob/main/LICENSE-MIT), at your option.
