// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

pub(super) fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let policy = std::env::var("IMAGING_CI_GPU_SUPPORT");
    if policy.as_deref() == Ok("no") {
        return None;
    }
    match pollster::block_on(imaging_wgpu::request_headless_device()) {
        Ok(gpu) => Some((gpu.device, gpu.queue)),
        Err(err) if policy.as_deref() == Ok("yes") => panic!("required GPU unavailable: {err}"),
        Err(err) => {
            eprintln!("Skipping GPU test: {err}");
            None
        }
    }
}
