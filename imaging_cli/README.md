# imaging_cli

The `imaging` command-line tool works with Imaging scene captures. Start with `imaging --help`.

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
