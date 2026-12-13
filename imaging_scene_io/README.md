# imaging_scene_io

[![Crates.io](https://img.shields.io/crates/v/imaging_scene_io.svg)](https://crates.io/crates/imaging_scene_io)
[![Documentation](https://img.shields.io/docsrs/imaging_scene_io.svg)](https://docs.rs/imaging_scene_io)

Capture a drawing, its frame dimensions, and the resources needed to replay it. Archives
preserve typed context annotations, scene patterns, masks, clip and brush transforms,
and filter graphs including the drawings embedded in image primitives.

```rust
use imaging::{Painter, kurbo::Rect, peniko::Color, record::Scene};
use imaging_scene_io::SceneArchive;

fn main() -> Result<(), imaging_scene_io::SceneArchiveError> {
    let mut scene = Scene::new();
    Painter::new(&mut scene).fill_rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::WHITE);
    let archive = SceneArchive::capture(&scene, 64, 64)?;
    archive.write_to(std::fs::File::create("scene.imgscene")?)?;
    Ok(())
}
```

Replay the archive with the `imaging` command-line tool.

```sh
cargo install imaging_cli --locked
imaging replay scene.imgscene out.png
```

Use `SceneArchive::summary()`, `contexts()`, `masks()`, `draws()` and `resources()` to inspect
a loaded archive before replay. Each stored scene is visited once. A draw links to the
innermost context in that scene by command index. Follow `parent_command_index` through
the context table for its ancestors. Resource IDs are local to the archive and resource
kind.
Use `SceneArchive::to_scene()` to reconstruct and validate the drawing.

Capture validates the scene and keeps the original font bytes and collection face indices for
faithful replay on the same backend. For a smaller drawing-only archive, use
`from_scene_with_config` with `SerializeConfig::with_subset_fonts(true)`. Subsets retain glyph
IDs and may change how a renderer rasterizes those glyphs.

Archives preserve glyph source strings and cluster maps when the producer supplies them.
To omit them, use `SerializeConfig::new().with_source_text(false).capture(&scene, width, height)`.
The same options work with `capture_with_images` and `SceneArchive::from_scene_with_config`.
Only runs annotated by the producer carry this information. Other resources and
diagnostic labels may still disclose text.

The optional v1 glyph-run field `source_text` contains `text`, `direction`
(`ltr` or `rtl`) and `clusters`, a list of `[byte_count, glyph_count]` pairs in
logical order. When matching
`ArchivedDrawKind::GlyphRun`, bind `source_text` or use `..` to ignore it.

For a live viewport, use `capture_with_images` and supply its pixels from the frame being
captured. Capture resolves each referenced external image once, including references inside a
pattern, mask or filter graph. Replay uses the frozen raster resources.

A v1 `.imgscene` file is a ZIP archive containing JSON commands and shared resources.
Groups store foreground and backdrop effects independently. Each can be a chain or a graph.
Graph primitives can limit their working region and crop their output separately.
Pattern, mask and filter-image drawings use integer IDs in a flat subscene table.
Within one parent scene, uses of the same pattern or mask share a subscene ID and
the same tile rectangle or mask mode.
Each application keeps its own transform. Other parents and filter images require separate IDs.
Capture and replay accept up to 32 levels of subscene references. Replayable frames have nonzero
dimensions that fit in 16 bits and no more than 128 Mi pixels. The expanded archive entries and
decoded raster pixels share a 512 MiB budget.

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either [Apache License 2.0](https://github.com/forest-rs/imaging/blob/main/LICENSE-APACHE)
or [MIT](https://github.com/forest-rs/imaging/blob/main/LICENSE-MIT), at your option.
