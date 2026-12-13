<div align="center">

# `imaging_vello_hybrid`

**Compatibility imports for Imaging Vello GPU.**

[![Latest published version.](https://img.shields.io/crates/v/imaging_vello_hybrid.svg)](https://crates.io/crates/imaging_vello_hybrid)
[![Documentation build status.](https://img.shields.io/docsrs/imaging_vello_hybrid.svg)](https://docs.rs/imaging_vello_hybrid)
[![Apache 2.0 or MIT license.](https://img.shields.io/badge/license-Apache--2.0_OR_MIT-blue.svg)](#license)
\
[![GitHub Actions CI status.](https://img.shields.io/github/actions/workflow/status/forest-rs/imaging/ci.yml?logo=github&label=CI)](https://github.com/forest-rs/imaging/actions)

</div>

<!-- We use cargo-rdme to update the README with the contents of lib.rs.
To edit the following section, update it in lib.rs, then run:
cargo rdme --workspace-project=imaging_vello_hybrid --heading-base-level=0
Full documentation at https://github.com/orium/cargo-rdme -->

<!-- Intra-doc links used in lib.rs may be evaluated here. -->

<!-- cargo-rdme start -->

Compatibility imports for [`imaging_vello_gpu`].

New code should depend on `imaging_vello_gpu` directly. To migrate, change the
dependency and import paths, then rename `VelloHybridRenderer`, `VelloHybridScene`
and `VelloHybridSceneSink` to `VelloGpuRenderer`, `VelloGpuScene` and
`VelloGpuSceneSink`. Both spellings refer to the same types.

```rust
use imaging_vello_hybrid::{VelloHybridRenderer, VelloHybridScene, VelloHybridSceneSink};

fn renderer(r: &VelloHybridRenderer) -> &imaging_vello_hybrid::VelloGpuRenderer {
    r
}

let mut scene: imaging_vello_hybrid::VelloGpuScene = VelloHybridScene::new(8, 8).unwrap();
let sink: imaging_vello_hybrid::VelloGpuSceneSink<'_> = VelloHybridSceneSink::new(&mut scene);
sink.finish().unwrap();
```

<!-- cargo-rdme end -->

[`imaging_vello_gpu`]: https://docs.rs/imaging_vello_gpu

## Minimum supported Rust Version (MSRV)

This crate has been verified to compile with **Rust 1.92** and later.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE] or <http://www.apache.org/licenses/LICENSE-2.0>), or
- MIT license ([LICENSE-MIT] or <http://opensource.org/licenses/MIT>),

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

## Contribution

Contributions are welcome by pull request. The [Rust code of conduct] applies.
Please feel free to add your name to the [AUTHORS] file in any substantive pull request.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

[LICENSE-APACHE]: https://github.com/forest-rs/imaging/blob/main/LICENSE-APACHE
[LICENSE-MIT]: https://github.com/forest-rs/imaging/blob/main/LICENSE-MIT
[Rust code of conduct]: https://www.rust-lang.org/policies/code-of-conduct
[AUTHORS]: https://github.com/forest-rs/imaging/blob/main/AUTHORS
