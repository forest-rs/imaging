# Capture and replay a drawing

A `.imgscene` capture packages a recorded drawing, its frame size, and the resources needed
to render it again. Use one to reproduce a rendering problem in a workspace checkout without
running the application that produced the drawing.

## Save a capture

In an application that uses `imaging` and `imaging_scene_io`, paint into an owned
[`crate::record::Scene`]. Pass the original frame dimensions in pixels to
`SceneArchive::capture`. Use [`crate::with_context!`] to attach a label and the source location
to commands from a widget or drawing routine.

```rust,ignore
use imaging::{Painter, kurbo::Rect, peniko::Color, record::Scene};
use imaging_scene_io::{SceneArchive, SceneArchiveError};
use std::fs::File;

fn main() -> Result<(), SceneArchiveError> {
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);
    imaging::with_context!(painter, "toolbar/button", |painter| {
        painter.fill_rect(Rect::new(16.0, 16.0, 112.0, 48.0), Color::WHITE);
    });

    SceneArchive::capture(&scene, 320, 180)?
        .write_to(File::create("frame.imgscene")?)?;
    Ok(())
}
```

Capture validates the drawing and includes its authored context, original font bytes and
collection face indices, and raster images. Check those resources and any source paths
before sharing an archive.

## Preserve the source of shaped glyphs

A layout engine can pass borrowed slices to [`crate::GlyphRunBuilder::source_text`]
using [`crate::GlyphTextRef`]. A producer that caches a shaped run can pass a
reference to a shared [`crate::GlyphText`] instead. Keep the original
UTF-8 string and one cluster per shaping correspondence, in logical order.
For a font that shapes `ffi` into one glyph, that cluster spans three bytes
and one glyph. A right-to-left run counts glyph ranges from the end of the
glyph slice. Split mixed directions into separate runs. Layout, reading order
across runs and the association of glyphs with characters belong to the producer.

A normal capture keeps any attached source strings and cluster maps. If you
plan to share the archive, you can omit those attachments when saving it.

```rust,ignore
let archive = imaging_scene_io::SerializeConfig::new()
    .with_source_text(false)
    .capture(&scene, 320, 180)?;
```

Use `imaging inspect --text frame.imgscene` to display the recorded strings.
A capture without these attachments still contains visible glyphs and can
include sensitive information in images, labels and other resources.

## Inspect, validate, and replay

Install the CLI with `cargo install imaging_cli --locked`. Try it on the capture
above, or use `test_assets/archives/overstory-dashboard.imgscene` from a checkout
to inspect a drawing with a frozen viewport.

```sh
imaging inspect --draws --resources --bounds --json frame.imgscene
imaging validate frame.imgscene
imaging replay frame.imgscene out.png
imaging export-svg frame.imgscene out.svg
```

- `inspect` reads the archive and reports its frame size, counts of stored commands and
  resources, and authored context. It can inspect a readable archive even when its drawing is
  invalid. Adding `--bounds` requires a valid scene. Omit `--json` for a text report.
- `export-svg` outlines glyphs and embeds raster images. Supplied source text appears
  in outline labels. A drawing with unsupported effects fails export.
- `validate` checks archive integrity and reconstructs and validates the drawing without
  running a renderer. Advisory diagnostics do not fail this check.
- `replay` renders to PNG with Skia CPU by default. It prints advisory diagnostics and reports
  backend failures. Select `--backend tiny-skia`, `--backend vello-cpu` or
  `--backend vello-gpu` to reproduce a particular renderer's behavior. Vello GPU requires
  a wgpu device. Both Vello paths include authored context when rejecting a command.

To reproduce a backend-specific problem, share the capture and name the backend used for the
failing frame. Captures written with `SceneArchive::from_scene` have no frame size. Supply the
width and height between the archive and output paths to replay one.

## Freeze a live image

An [`crate::ExternalImage`] in a recorded scene identifies a live image supplied by the
application. To capture a video frame or a texture-backed viewport, use
`SceneArchive::capture_with_images` and return the pixels for each handle as
[`crate::peniko::ImageData`]. The snapshot must match the handle's dimensions and alpha encoding.
Capture calls the callback once per referenced handle, including handles used inside patterns,
masks and filter graphs. On replay the snapshot is an ordinary raster image, so the application does not
need to recreate the live texture binding.
