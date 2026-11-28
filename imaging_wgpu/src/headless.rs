// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

/// Errors that can occur while creating a headless WGPU device.
#[derive(Debug)]
pub enum HeadlessInitError {
    /// Failed to request a wgpu Adapter.
    RequestAdapterError(wgpu::RequestAdapterError),
    /// Failed to request a wgpu Device.
    RequestDeviceError(wgpu::RequestDeviceError),
}

impl core::fmt::Display for HeadlessInitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::RequestAdapterError(err) => write!(f, "requesting WGPU adapter failed: {err}"),
            Self::RequestDeviceError(err) => write!(f, "requesting WGPU device failed: {err}"),
        }
    }
}

impl std::error::Error for HeadlessInitError {}

// TODO - Replace other versions of similar functions in tests with
// this one.

/// Initialize a wgpu device and queue for headless contexts.
///
/// Will block until device and queue are initialized.
pub fn try_init_device_and_queue() -> Result<(wgpu::Device, wgpu::Queue), HeadlessInitError> {
    block_on(async {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .map_err(HeadlessInitError::RequestAdapterError)?;

        adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("masonry_imaging headless device"),
                required_features: wgpu::Features::empty(),
                ..Default::default()
            })
            .await
            .map_err(HeadlessInitError::RequestDeviceError)
    })
}

fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWaker(std::thread::Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);

    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}
