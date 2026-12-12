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
