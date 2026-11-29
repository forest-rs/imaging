// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! GPU renderer fixtures for snapshots and rendering contract tests.

#[cfg(feature = "vello")]
use imaging_vello::VelloRenderer;
#[cfg(feature = "vello_hybrid")]
use imaging_vello_hybrid::VelloHybridRenderer;
use imaging_wgpu::{HeadlessDevice, request_headless_device};

fn device() -> Option<HeadlessDevice> {
    let policy = std::env::var("IMAGING_CI_GPU_SUPPORT");
    if policy.as_deref() == Ok("no") {
        return None;
    }
    match pollster::block_on(request_headless_device()) {
        Ok(gpu) => Some(gpu),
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
    let gpu = device()?;
    Some(VelloRenderer::new(gpu.device, gpu.queue).expect("initialize Vello renderer"))
}

/// Create a Vello Hybrid renderer when GPU tests are enabled and a device is available.
#[cfg(feature = "vello_hybrid")]
pub fn vello_hybrid() -> Option<VelloHybridRenderer> {
    let gpu = device()?;
    Some(VelloHybridRenderer::new(gpu.device, gpu.queue))
}
