# Imaging wind tunnel

Run Criterion on the bundled showcase and Overstory dashboard captures.

```sh
cargo bench -p imaging_wind_tunnel --bench captures
```

Use an absolute path for a different capture. Cargo runs the benchmark from the
package directory. Append a Criterion filter to select one measurement.

```sh
IMAGING_CAPTURE="$PWD/frame.imgscene" cargo bench -p imaging_wind_tunnel --bench captures -- vello-cpu
```

- `decode` reads the archive from memory, reconstructs the drawing and validates it.
- `tiny-skia` and `vello-cpu` render the retained drawing at the captured frame size.
  Each renderer reuses its state and a caller-owned RGBA8 buffer. Timings include
  the renderer’s normal validation and output conversion.

File I/O and PNG export are outside the timed loops. Use a capture with recorded
dimensions. If a backend rejects the drawing, its benchmark fails with the backend
error. Filter to a supported backend to measure that path separately.

## Repeated resources

Run `cargo bench -p imaging_wind_tunnel --bench reuse` to isolate three workloads.
The recording case replays 250 groups sharing a 32-path mask into a cleared scene.
The Vello CPU cases fill 1,024 rectangles with either a repeating 64 × 64 raster
image or a scene pattern of the same size. Each iteration renders a complete
512 × 512 frame into a reused buffer.
