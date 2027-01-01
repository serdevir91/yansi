//! Display capture via ScreenCaptureKit, delivering NV12 (420v, BT.709) pixel
//! buffers that go straight into the VideoToolbox encoder (no copies).

use anyhow::{anyhow, Context, Result};
use screencapturekit::prelude::*;
use screencapturekit::stream::configuration::colors::color_matrix;
use screencapturekit::stream::delegate_trait::ErrorHandler;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct Capture {
    stream: SCStream,
    /// Set when ScreenCaptureKit stops the stream on its own (display removed or
    /// reconfigured, replayd restarted). The stream never resumes by itself.
    stopped: Arc<AtomicBool>,
}

/// True while `id` is an active display. Virtual-display tools (and plugging a
/// monitor into a headless Mac) give the screens new ids.
pub fn display_online(id: DisplayId) -> bool {
    core_graphics::display::CGDisplay::active_displays().is_ok_and(|ids| ids.contains(&id))
}

/// CGDirectDisplayID.
pub type DisplayId = u32;

pub struct Display {
    pub id: DisplayId,
    /// Size in pixels.
    pub width: u32,
    pub height: u32,
}

fn display_of(id: DisplayId) -> Display {
    let disp = core_graphics::display::CGDisplay::new(id);
    Display { id, width: disp.pixels_wide() as u32, height: disp.pixels_high() as u32 }
}

/// Display number `index` (ScreenCaptureKit order), or an error if there is none.
pub fn pick_display_strict(index: usize) -> Result<Display> {
    let content = SCShareableContent::get().map_err(|e| anyhow!("ScreenCaptureKit: {e:?} (Screen Recording permission?)"))?;
    let displays = content.displays();
    let d = displays.get(index).with_context(|| format!("display {index} not found ({} displays)", displays.len()))?;
    Ok(display_of(d.display_id()))
}

/// Display number `index`, else the first one, else the main display.
pub fn pick_display(index: usize) -> Display {
    pick_display_strict(index)
        .or_else(|_| pick_display_strict(0))
        .unwrap_or_else(|_| display_of(core_graphics::display::CGDisplay::main().id))
}

/// Stream size for `scale` (even numbers; ScreenCaptureKit scales for us).
pub fn stream_size(d: &Display, scale: f32) -> (u32, u32) {
    let even = |v: f32| ((v.round() as u32) & !1).max(2);
    (even(d.width as f32 * scale), even(d.height as f32 * scale))
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(p: *const c_void) -> *const c_void;
    fn CFRelease(p: *const c_void);
}

/// One captured picture: a retained CVPixelBuffer (NV12). Dropping it releases the buffer.
pub struct Frame(*mut c_void);
unsafe impl Send for Frame {}
impl Frame {
    fn retain(p: *mut c_void) -> Self {
        unsafe { CFRetain(p) };
        Self(p)
    }
    /// The CVPixelBufferRef, valid while this Frame lives.
    pub fn pixel_buffer(&self) -> *mut c_void {
        self.0
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

/// Human-readable list of displays, in ScreenCaptureKit order (index = setting).
pub fn list_displays() -> Vec<String> {
    let Ok(content) = SCShareableContent::get() else { return Vec::new() };
    let main = core_graphics::display::CGDisplay::main().id;
    content
        .displays()
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let cg = core_graphics::display::CGDisplay::new(d.display_id());
            let tag = if d.display_id() == main { " (main)" } else { "" };
            format!("Display {} - {}x{}{tag}", i + 1, cg.pixels_wide(), cg.pixels_high())
        })
        .collect()
}

impl Capture {
    /// `on_frame(frame)` runs on a ScreenCaptureKit dispatch queue for
    /// every frame whose content changed.
    pub fn start<F>(display_id: DisplayId, width: u32, height: u32, fps: u32, show_cursor: bool, on_frame: F) -> Result<Self>
    where
        F: Fn(Frame) + Send + Sync + 'static,
    {
        let content = SCShareableContent::get().map_err(|e| anyhow!("ScreenCaptureKit: {e:?}"))?;
        let display = content
            .displays()
            .into_iter()
            .find(|d| d.display_id() == display_id)
            .context("display disappeared")?;
        let filter = SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&[])
            .build()
            .map_err(|e| anyhow!("content filter: {e:?}"))?;
        let config = SCStreamConfiguration::new()
            .with_width(width)
            .with_height(height)
            .with_pixel_format(PixelFormat::YCbCr_420v)
            .with_minimum_frame_interval(&CMTime::new(1, fps as i32))
            .with_queue_depth(5)
            .with_shows_cursor(show_cursor)
            .with_color_matrix(color_matrix::ITU_R_709_2)
            .map_err(|e| anyhow!("{e:?}"))?;
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let on_error = ErrorHandler::new(move |e| {
            crate::state::log(format!("screen capture stopped: {e}"));
            flag.store(true, Ordering::SeqCst);
        });
        let mut stream = SCStream::new_with_delegate(&filter, &config, on_error).map_err(|e| anyhow!("SCStream: {e:?}"))?;
        stream
            .add_output_handler(
                move |sample: CMSampleBuffer, ty: SCStreamOutputType| {
                    if !matches!(ty, SCStreamOutputType::Screen) {
                        return;
                    }
                    if !matches!(sample.frame_status(), Some(screencapturekit::cm::SCFrameStatus::Complete)) {
                        return;
                    }
                    let pb = sample.image_buffer_ptr_borrowed();
                    if !pb.is_null() {
                        on_frame(Frame::retain(pb));
                    }
                },
                SCStreamOutputType::Screen,
            )
            .map_err(|e| anyhow!("output handler: {e:?}"))?;
        stream.start_capture().map_err(|e| anyhow!("start capture: {e:?} (Screen Recording permission?)"))?;
        Ok(Self { stream, stopped })
    }

    /// The stream ended by itself and must be started again.
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.stream.stop_capture();
    }
}
