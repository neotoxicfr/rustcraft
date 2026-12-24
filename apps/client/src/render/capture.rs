//! Frame captures: the copy of the displayed frame into a readback buffer, then the PNG or BMP file
//! written from it. The frame waits for the GPU for the captures of the test scripts only; a
//! screenshot (F2) is collected by a later frame, like in the game ([`ScreenshotsInFlight`]).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::Renderer;
use crate::present_watch::Stage;

/// Maximum wait for the readback of a capture, in the game (the tests wait without a limit).
const READBACK_TIMEOUT: Option<Duration> = Some(Duration::from_secs(5));

/// What the next frame is captured for.
pub(super) enum CaptureTo {
    /// Capture of a test script, written in this file before the frame ends (the client may quit on
    /// the next one): PNG by its extension, 32-bit BMP otherwise.
    File(PathBuf),
    /// Screenshot of the player, written in this folder by another thread.
    Screenshot(PathBuf),
}

/// Copy of a frame in a readback buffer: `row` bytes per row, BGRA when `bgra`.
pub(super) struct FrameCopy {
    buffer: wgpu::Buffer,
    row: u32,
    width: u32,
    height: u32,
    bgra: bool,
}

impl FrameCopy {
    /// Records in `enc` the copy of the whole `frame`.
    fn record(device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, frame: &wgpu::Texture) -> FrameCopy {
        let (width, height) = (frame.width(), frame.height());
        let row = (width * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture"),
            size: u64::from(row) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            frame.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let bgra = matches!(frame.format(), wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        FrameCopy { buffer, row, width, height, bgra }
    }

    /// Records one copy for each capture asked for since the last frame: like in the game, two F2
    /// presses before the same frame give two files.
    fn record_all(
        asked: &mut Vec<CaptureTo>,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        frame: &wgpu::Texture,
    ) -> Vec<(CaptureTo, FrameCopy)> {
        asked.drain(..).map(|to| (to, FrameCopy::record(device, enc, frame))).collect()
    }

    /// The pixels, once the buffer is mapped; the buffer is given back.
    fn into_pixels(self) -> Result<Vec<u8>, String> {
        self.buffer.slice(..).get_mapped_range().map(|view| view.to_vec()).map_err(|e| e.to_string())
    }
}

/// Waits, `limit` at most, until the GPU has finished the copies submitted so far and their buffers
/// are mapped; `false` if it did not (a GPU that does not finish must not freeze the loop).
fn wait_for_copies(device: &wgpu::Device, limit: Option<Duration>) -> bool {
    let waited = crate::present_watch::during(Stage::Readback, || {
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: limit })
    });
    if let Err(e) = &waited {
        let secs = limit.unwrap_or_default().as_secs();
        eprintln!("presentation blocked: capture abandoned, the GPU did not finish in {secs} s ({e})");
    }
    waited.is_ok()
}

/// Screenshots whose copy is submitted and not read yet, in the order of the key presses. Like the
/// game, no frame waits for the GPU: the first one drawn after the copy is done hands the buffer to
/// the thread that writes the file, and the file takes its name then, so two screenshots of the same
/// second never take the same one.
#[derive(Default)]
pub(super) struct ScreenshotsInFlight(VecDeque<InFlight>);

struct InFlight {
    folder: PathBuf,
    copy: FrameCopy,
    /// Raised once the mapping of the buffer settled (mapped or failed).
    settled: Arc<AtomicBool>,
}

impl ScreenshotsInFlight {
    /// Takes the submitted `copy` of a screenshot: left to a later frame with `no_wait`
    /// (`RUSTCRAFT_OPT_SCREENSHOT_NO_WAIT`), otherwise this frame waits for the GPU, `limit` at most.
    fn deliver(
        &mut self,
        folder: PathBuf,
        copy: FrameCopy,
        device: &wgpu::Device,
        no_wait: bool,
        limit: Option<Duration>,
    ) {
        self.push(folder, copy);
        if !no_wait {
            self.finish(device, limit);
        }
    }

    /// Asks for the pixels of `copy`, whose commands are submitted, without waiting for them.
    fn push(&mut self, folder: PathBuf, copy: FrameCopy) {
        let settled = Arc::new(AtomicBool::new(false));
        let raise = settled.clone();
        copy.buffer.slice(..).map_async(wgpu::MapMode::Read, move |_| raise.store(true, Ordering::Release));
        self.0.push_back(InFlight { folder, copy, settled });
    }

    /// Hands the screenshots whose pixels are there to their writer threads.
    pub(super) fn collect(&mut self, device: &wgpu::Device) {
        if self.0.is_empty() {
            return;
        }
        // A window that shows nothing submits nothing, and only a poll settles the mappings then.
        let _ = device.poll(wgpu::PollType::Poll);
        while self.0.front().is_some_and(|s| s.settled.load(Ordering::Acquire)) {
            let Some(InFlight { folder, copy, .. }) = self.0.pop_front() else { return };
            let (row, w, h, bgra) = (copy.row as usize, copy.width, copy.height, copy.bgra);
            crate::screenshot::save_in(&folder, move || copy.into_pixels(), row, w, h, bgra);
        }
    }

    /// Waits for the GPU, `limit` at most, and hands every screenshot to its writer thread.
    fn finish(&mut self, device: &wgpu::Device, limit: Option<Duration>) {
        if self.0.is_empty() {
            return;
        }
        if wait_for_copies(device, limit) {
            self.collect(device);
        } else {
            self.0.clear();
        }
    }
}

/// A world icon waiting for its readback, mapped without blocking the frame: the flag rises once
/// the mapping settled (mapped or failed), a later frame then hands the pixels to
/// `world_icon::save`.
pub(super) struct PendingWorldIcon {
    file: PathBuf,
    buffer: wgpu::Buffer,
    settled: Arc<AtomicBool>,
    row: u32,
    side: u32,
}

/// Reason why the surface provided no frame (log, once per episode).
pub(super) fn surface_state(s: &wgpu::CurrentSurfaceTexture) -> &'static str {
    match s {
        wgpu::CurrentSurfaceTexture::Timeout => "timeout",
        wgpu::CurrentSurfaceTexture::Occluded => "window hidden",
        wgpu::CurrentSurfaceTexture::Validation => "validation error",
        _ => "other",
    }
}

/// 32-bit BMP, rows from top to bottom (negative height), channels B, G, R, A.
fn write_bmp(path: &Path, data: &[u8], row: usize, w: u32, h: u32, bgra: bool) -> std::io::Result<()> {
    let size = 54 + w as usize * h as usize * 4;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in 0..h as usize {
        for px in data[y * row..y * row + w as usize * 4].as_chunks::<4>().0 {
            if bgra {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            } else {
                out.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
    }
    std::fs::write(path, out)
}

impl Renderer {
    /// Records the next frame in `path` (32-bit BMP), for the test scripts: that frame waits for it.
    pub fn request_capture(&mut self, path: PathBuf) {
        self.capture_next_frame(CaptureTo::File(path));
    }

    /// Records the next frame as a screenshot in `folder`, named and written once its pixels are
    /// there (`screenshot.rs`).
    pub fn request_screenshot(&mut self, folder: PathBuf) {
        self.capture_next_frame(CaptureTo::Screenshot(folder));
    }

    fn capture_next_frame(&mut self, to: CaptureTo) {
        if self.can_capture {
            self.capture.push(to);
        } else {
            eprintln!("capture impossible: the surface does not allow the copy");
        }
    }

    /// A requested capture not yet copied: the frames since the request were not drawn (surface
    /// lost, outdated or timed out).
    pub fn capture_pending(&self) -> bool {
        !self.capture.is_empty()
    }

    /// Records a copy of the frame into a readback buffer for each requested capture;
    /// `deliver_capture` takes them once the frame is submitted.
    pub(super) fn encode_capture_copy(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        frame_texture: &wgpu::Texture,
    ) -> Vec<(CaptureTo, FrameCopy)> {
        FrameCopy::record_all(&mut self.capture, &self.device, enc, frame_texture)
    }

    /// Takes the world image of the next frame (before the interface) as the singleplayer world's
    /// icon `file` (`world_icon.rs`).
    pub fn request_world_icon(&mut self, file: PathBuf) {
        if self.can_capture && self.world_icon.is_none() {
            self.world_icon_request = Some(file);
        }
    }

    /// Records the copy of the centred square of the frame drawn so far (the world before the
    /// interface) into a readback buffer; only that square crosses to the CPU.
    pub(super) fn encode_world_icon_copy(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        frame_texture: &wgpu::Texture,
        file: PathBuf,
    ) {
        let (w, h) = (self.config.width, self.config.height);
        let side = w.min(h);
        let row = (side * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world icon"),
            size: u64::from(row * side),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: frame_texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: (w - side) / 2, y: (h - side) / 2, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(side) },
            },
            wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        );
        let settled = Arc::new(AtomicBool::new(false));
        self.world_icon = Some(PendingWorldIcon { file, buffer, settled, row, side });
    }

    /// Asks for the mapping of the icon copied by this frame (once it is submitted); the frame
    /// does not wait for it.
    pub(super) fn map_world_icon(&self) {
        if let Some(p) = &self.world_icon {
            let settled = p.settled.clone();
            p.buffer.slice(..).map_async(wgpu::MapMode::Read, move |_| {
                settled.store(true, Ordering::Release);
            });
        }
    }

    /// Hands a mapped icon to its writer thread (`world_icon::save`) and frees its buffer; a
    /// failed mapping is dropped (the next attempt, a second later, takes another).
    pub(super) fn collect_world_icon(&mut self) {
        let settled = self.world_icon.as_ref().is_some_and(|p| p.settled.load(Ordering::Acquire));
        let Some(p) = self.world_icon.take_if(|_| settled) else { return };
        let bgra = matches!(self.config.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        let data = p.buffer.slice(..).get_mapped_range().map(|view| view.to_vec());
        match data {
            Ok(data) => crate::world_icon::save(p.file, data, p.row as usize, p.side, p.side, bgra),
            Err(e) => eprintln!("world icon {}: readback failed ({e})", p.file.display()),
        }
    }

    /// Sends a submitted copy where it was asked for: a screenshot is read by a later frame
    /// (`RUSTCRAFT_OPT_SCREENSHOT_NO_WAIT`, `=0`: this frame waits for the GPU).
    pub(super) fn deliver_capture(&mut self, to: CaptureTo, copy: FrameCopy) {
        match to {
            CaptureTo::File(path) => write_capture_file(&self.device, path, copy, READBACK_TIMEOUT),
            CaptureTo::Screenshot(folder) => {
                let no_wait = rc_data::opt_switch!("RUSTCRAFT_OPT_SCREENSHOT_NO_WAIT");
                self.screenshots.deliver(folder, copy, &self.device, no_wait, READBACK_TIMEOUT);
            }
        }
    }

    /// Waits for the screenshots still in flight and starts writing them: the device is about to go
    /// (resource reload, closing).
    pub fn finish_screenshots(&mut self) {
        self.screenshots.finish(&self.device, READBACK_TIMEOUT);
    }
}

/// Waits for the copy, `limit` at most, and writes the whole file before returning (the client may
/// quit right after): PNG by its extension, BMP otherwise.
fn write_capture_file(device: &wgpu::Device, path: PathBuf, copy: FrameCopy, limit: Option<Duration>) {
    copy.buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    if !wait_for_copies(device, limit) {
        return;
    }
    let (row, w, h, bgra) = (copy.row as usize, copy.width, copy.height, copy.bgra);
    if path.extension().is_some_and(|e| e == "png") {
        // The writer reports its own errors; only its end matters here.
        let _ = crate::screenshot::save(path, move || copy.into_pixels(), row, w, h, bgra).join();
        return;
    }
    let written =
        copy.into_pixels().and_then(|data| write_bmp(&path, &data, row, w, h, bgra).map_err(|e| e.to_string()));
    match written {
        Ok(()) => eprintln!("capture: {}", path.display()),
        Err(e) => eprintln!("capture {}: {e}", path.display()),
    }
}

#[cfg(test)]
#[path = "capture_test.rs"]
mod tests;
