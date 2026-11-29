// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! GPU renderer fixtures for snapshots and rendering contract tests.

#[cfg(feature = "vello")]
use imaging_vello::VelloRenderer;
#[cfg(feature = "vello_hybrid")]
use imaging_vello_hybrid::VelloHybridRenderer;
use imaging_wgpu::{TextureRenderer, request_headless_device};

/// Create a texture renderer when GPU tests are enabled and a device is available.
pub fn renderer<R: TextureRenderer>() -> Option<R> {
    let policy = std::env::var("IMAGING_CI_GPU_SUPPORT");
    if policy.as_deref() == Ok("no") {
        return None;
    }
    match pollster::block_on(request_headless_device()) {
        Ok(gpu) => {
            Some(R::create(gpu.adapter, gpu.device, gpu.queue).expect("initialize renderer"))
        }
        Err(err) if policy.as_deref() == Ok("yes") => panic!("required GPU unavailable: {err}"),
        Err(err) => {
            eprintln!("Skipping GPU test: {err}");
            None
        }
    }
}

/// Create a Vello renderer when GPU tests are enabled and a device is available.
#[cfg(feature = "vello")]
pub fn vello() -> Option<VelloRenderer> {
    renderer()
}

/// Create a Vello Hybrid renderer when GPU tests are enabled and a device is available.
#[cfg(feature = "vello_hybrid")]
pub fn vello_hybrid() -> Option<VelloHybridRenderer> {
    renderer()
}
