// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Compatibility imports for [`imaging_vello_gpu`].
//!
//! New code should depend on `imaging_vello_gpu` directly. To migrate, change the
//! dependency and import paths, then rename `VelloHybridRenderer`, `VelloHybridScene`
//! and `VelloHybridSceneSink` to `VelloGpuRenderer`, `VelloGpuScene` and
//! `VelloGpuSceneSink`. Both spellings refer to the same types.
//!
//! ```
//! use imaging_vello_hybrid::{VelloHybridRenderer, VelloHybridScene, VelloHybridSceneSink};
//!
//! fn renderer(r: &VelloHybridRenderer) -> &imaging_vello_hybrid::VelloGpuRenderer {
//!     r
//! }
//!
//! let mut scene: imaging_vello_hybrid::VelloGpuScene = VelloHybridScene::new(8, 8).unwrap();
//! let sink: imaging_vello_hybrid::VelloGpuSceneSink<'_> = VelloHybridSceneSink::new(&mut scene);
//! sink.finish().unwrap();
//! ```

#![deny(unsafe_code)]

pub use imaging_vello_gpu::*;
pub use imaging_vello_gpu::{
    VelloGpuRenderer as VelloHybridRenderer, VelloGpuScene as VelloHybridScene,
    VelloGpuSceneSink as VelloHybridSceneSink,
};
