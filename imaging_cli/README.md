# imaging_cli

The `imaging` command-line tool works with Imaging scene captures. Start with `imaging --help`.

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

## Replay

Replay a capture to PNG using its recorded frame size. Use `.imgscene` for capture filenames.
The command also accepts `.zip` captures. The preview command
`imaging_scene_player <archive> <output>` is now `imaging replay <archive> <output>`.

```sh
cargo run -p imaging_cli -- replay test_assets/archives/overstory-dashboard.imgscene out.png
```

Replay uses Skia CPU. Use `--backend vello-cpu` to reproduce Vello CPU behavior. The
command prints validation errors, advisory diagnostics, and backend errors to stderr.

To override the recorded dimensions or open a drawing-only archive, supply the size before the output path.

```sh
cargo run -p imaging_cli -- replay test_assets/archives/showcase.imgscene 512 512 out.png
```
