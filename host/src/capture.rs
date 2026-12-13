//! Display capture via ScreenCaptureKit, delivering NV12 (420v, BT.709) pixel
//! buffers that go straight into the VideoToolbox encoder (no copies).

use anyhow::{anyhow, Context, Result};
use screencapturekit::prelude::*;
use screencapturekit::stream::configuration::colors::color_matrix;
use std::ffi::c_void;

pub struct Capture {
    stream: SCStream,
}

pub struct DisplayInfo {
    pub display_id: u32,
}

pub fn pick_display(index: usize) -> Result<DisplayInfo> {
    let content = SCShareableContent::get().map_err(|e| anyhow!("ScreenCaptureKit: {e:?} (Screen Recording permission?)"))?;
    let displays = content.displays();
    let d = displays.get(index).with_context(|| format!("display {index} not found ({} displays)", displays.len()))?;
    Ok(DisplayInfo { display_id: d.display_id() })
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
    /// `on_frame(pixel_buffer)` runs on a ScreenCaptureKit dispatch queue for
    /// every frame whose content changed. The pointer is borrowed for the call.
    pub fn start<F>(display_id: u32, width: u32, height: u32, fps: u32, show_cursor: bool, on_frame: F) -> Result<Self>
    where
        F: Fn(*mut c_void) + Send + Sync + 'static,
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
        let mut stream = SCStream::new(&filter, &config).map_err(|e| anyhow!("SCStream: {e:?}"))?;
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
                        on_frame(pb);
                    }
                },
                SCStreamOutputType::Screen,
            )
            .map_err(|e| anyhow!("output handler: {e:?}"))?;
        stream.start_capture().map_err(|e| anyhow!("start capture: {e:?} (Screen Recording permission?)"))?;
        Ok(Self { stream })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.stream.stop_capture();
    }
}
