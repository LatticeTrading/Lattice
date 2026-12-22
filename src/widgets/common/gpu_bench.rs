//! What the tests that check a shader's pixels share: a layer drawn by
//! NSH's renderer ([`drawn`]), and its pixels ([`pixel`]).

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use nsh_core::{prelude::*, shader::ShaderLayer};
use nsh_engine::shader::{Frame, PixelFormat, Renderer, ShaderView};

/// Held while a device is open, so that tests draw one at a time. A Windows
/// machine without a GPU (CI's) draws with WARP, which crashes the process
/// (`STATUS_ACCESS_VIOLATION`) when several devices draw at once:
/// <https://github.com/gfx-rs/wgpu/issues/11159>.
static DEVICE: Mutex<()> = Mutex::new(());

/// `layer` drawn by NSH's renderer (wgpu) on `width` by `height` points
/// at `scale` pixels a point; none on a machine without a GPU.
pub(crate) fn drawn(layer: ShaderLayer, width: f32, height: f32, scale: f32) -> Option<Frame> {
    // Before the renderer, so released after it. A test that failed holding
    // it leaves nothing broken for the next.
    let _device = DEVICE.lock().unwrap_or_else(PoisonError::into_inner);
    let renderer = Renderer::new(PixelFormat::Rgba)?;
    let mut view = ShaderView::default();
    view.set_layer(Some(Arc::new(layer)));
    view.set_size(Size::new(px(width), px(height)), scale);
    let started = Instant::now();
    while !view.render(&renderer, Instant::now()) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the GPU returned no frame"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    Some(view.frame().clone())
}

/// The pixel at (`x`, `y`) of `frame`: premultiplied red, green, blue and
/// alpha.
pub(crate) fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let at = (y * frame.width + x) as usize * 4;
    frame.tight()[at..at + 4]
        .try_into()
        .expect("a pixel is four bytes")
}

pub(crate) const CLEAR: [u8; 4] = [0, 0, 0, 0];
pub(crate) const GREEN: [u8; 4] = [0, 255, 0, 255];
pub(crate) const RED: [u8; 4] = [255, 0, 0, 255];
