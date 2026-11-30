// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use core::error::Error;
use core::fmt;

/// A device and queue for offscreen rendering, together with their adapter.
#[derive(Debug)]
pub struct HeadlessDevice {
    /// Adapter from which the device was requested.
    pub adapter: wgpu::Adapter,
    /// Device used to allocate textures and other rendering resources.
    pub device: wgpu::Device,
    /// Queue used to submit work to the device.
    pub queue: wgpu::Queue,
}

/// Failure to acquire the handles for headless rendering.
#[derive(Debug)]
#[non_exhaustive]
pub enum HeadlessInitError {
    /// The application enabled no wgpu backend for this target.
    NoBackend,
    /// wgpu could not provide an adapter.
    RequestAdapter(wgpu::RequestAdapterError),
    /// The adapter could not provide a device.
    RequestDevice(wgpu::RequestDeviceError),
}

impl fmt::Display for HeadlessInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoBackend => f.write_str("no wgpu backend enabled for this target"),
            Self::RequestAdapter(error) => write!(f, "failed to request a wgpu adapter: {error}"),
            Self::RequestDevice(error) => write!(f, "failed to request a wgpu device: {error}"),
        }
    }
}

impl Error for HeadlessInitError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::NoBackend => None,
            Self::RequestAdapter(error) => Some(error),
            Self::RequestDevice(error) => Some(error),
        }
    }
}

/// Request a default adapter and device for rendering without a surface.
///
/// Enable a wgpu backend for the application target (for example, `wgpu/metal` on macOS).
/// Each call requests a fresh device with wgpu's default limits and features.
pub async fn request_headless_device() -> Result<HeadlessDevice, HeadlessInitError> {
    if wgpu::Instance::enabled_backend_features().is_empty() {
        return Err(HeadlessInitError::NoBackend);
    }
    let instance = wgpu::Instance::default();
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await
        .map_err(HeadlessInitError::RequestAdapter)?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default())
        .await
        .map_err(HeadlessInitError::RequestDevice)?;
    Ok(HeadlessDevice {
        adapter,
        device,
        queue,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::future::Future;
    use core::pin::pin;
    use core::task::{Context, Poll, Waker};

    #[test]
    fn no_backend_returns_an_error_before_requesting_an_adapter() {
        if wgpu::Instance::enabled_backend_features().is_empty() {
            let mut request = pin!(request_headless_device());
            assert!(matches!(
                request
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop())),
                Poll::Ready(Err(HeadlessInitError::NoBackend))
            ));
        }
    }
}
