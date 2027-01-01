//! Display capture via DXGI Desktop Duplication. A capture thread copies each new desktop
//! image to the CPU (BGRA), converts it to I420 at the stream size and hands it on. Only
//! changed frames are delivered; the frame rate is capped at the session fps.
//!
//! The cursor is not part of duplicated images. With `show_cursor`, a generic arrow is drawn at
//! the pointer position (not the real cursor shape).

use crate::platform::soft::yuv::{bgra_to_i420, draw_arrow, I420};
pub use crate::platform::soft::h264::Frame;
use anyhow::{anyhow, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_FLAG, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_RESOURCE_MISC_FLAG,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1, IDXGIOutputDuplication,
    IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

/// Index into `outputs()` (primary display first).
pub type DisplayId = usize;

pub struct Display {
    pub id: DisplayId,
    /// Size in pixels.
    pub width: u32,
    pub height: u32,
}

struct Output {
    adapter: IDXGIAdapter1,
    output: IDXGIOutput,
    /// Position on the virtual desktop, in physical pixels (the process is DPI aware).
    rect: RECT,
    primary: bool,
}

/// All outputs attached to the desktop, the primary one first.
fn outputs() -> Vec<Output> {
    let mut v = Vec::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return v };
    let mut a = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(a) } {
        let mut o = 0;
        while let Ok(output) = unsafe { adapter.EnumOutputs(o) } {
            if let Ok(desc) = unsafe { output.GetDesc() } {
                if desc.AttachedToDesktop.as_bool() {
                    let r = desc.DesktopCoordinates;
                    v.push(Output { adapter: adapter.clone(), output, rect: r, primary: r.left == 0 && r.top == 0 });
                }
            }
            o += 1;
        }
        a += 1;
    }
    v.sort_by_key(|o| !o.primary);
    v
}

fn size_of(r: &RECT) -> (u32, u32) {
    ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
}

/// Human-readable list of displays (index = setting).
pub fn list_displays() -> Vec<String> {
    outputs()
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let (w, h) = size_of(&o.rect);
            let tag = if o.primary { " (main)" } else { "" };
            format!("Display {} - {w}x{h}{tag}", i + 1)
        })
        .collect()
}

/// Display number `index`, or an error if there is none.
pub fn pick_display_strict(index: usize) -> Result<Display> {
    let all = outputs();
    let o = all.get(index).with_context(|| format!("display {index} not found ({} displays)", all.len()))?;
    let (width, height) = size_of(&o.rect);
    Ok(Display { id: index, width, height })
}

/// Display number `index`, else the primary one. Without any display (headless server, some
/// remote sessions) a placeholder size is returned and capture start reports the error.
pub fn pick_display(index: usize) -> Display {
    pick_display_strict(index)
        .or_else(|_| pick_display_strict(0))
        .unwrap_or(Display { id: 0, width: 1920, height: 1080 })
}

/// Desktop rectangle of a display (for mouse coordinates), physical pixels.
pub fn display_rect(id: DisplayId) -> Option<RECT> {
    let all = outputs();
    all.get(id).or_else(|| all.first()).map(|o| o.rect)
}

/// openh264 encodes at most 3840x2160 (or 2160x3840).
const MAX_LONG: f32 = 3840.0;
const MAX_SHORT: f32 = 2160.0;

/// Stream size for `scale`: even numbers, shrunk further to fit the encoder's limit.
/// Desktop Duplication recovers from mode changes itself (ACCESS_LOST), so an
/// output index stays valid.
pub fn display_online(_id: DisplayId) -> bool {
    true
}

pub fn stream_size(d: &Display, scale: f32) -> (u32, u32) {
    let (w, h) = (d.width as f32 * scale, d.height as f32 * scale);
    let (long, short) = (w.max(h), w.min(h));
    let fit = (MAX_LONG / long).min(MAX_SHORT / short).min(1.0);
    let even = |v: f32| ((v.round() as u32) & !1).max(2);
    (even(w * fit), even(h * fit))
}

pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// `on_frame(frame)` runs on the capture thread for every changed picture, at most `fps`
    /// times per second. Fails if the display cannot be duplicated at all.
    pub fn start<F>(display: DisplayId, width: u32, height: u32, fps: u32, show_cursor: bool, on_frame: F) -> Result<Self>
    where
        F: Fn(Frame) + Send + Sync + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let st = stop.clone();
        let thread = std::thread::Builder::new().name("dxgi-capture".into()).spawn(move || {
            let mut cap = Grabber::new(display, width as usize, height as usize, show_cursor);
            match cap.open() {
                Ok(()) => {
                    let _ = ready_tx.send(Ok(()));
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            }
            cap.run(&st, fps.max(1), &on_frame);
        })?;
        let mut me = Self { stop, thread: Some(thread) };
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(me),
            Ok(Err(e)) => {
                me.stop_now();
                Err(e)
            }
            Err(_) => {
                me.stop_now();
                Err(anyhow!("desktop duplication did not start"))
            }
        }
    }

    /// The capture thread ended by itself and must be started again.
    pub fn stopped(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    fn stop_now(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // Join so the callback (which owns the encoder and its channel) is gone afterwards:
        // server.rs waits for the sender thread, which ends when that channel closes.
        self.stop_now();
    }
}

/// D3D objects for one duplication session; recreated after ACCESS_LOST.
struct Dup {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    staging: Option<ID3D11Texture2D>,
}

struct Grabber {
    display: DisplayId,
    width: usize,
    height: usize,
    show_cursor: bool,
    d: Option<Dup>,
    /// Latest desktop image, BGRA, `src_w * 4` bytes per row.
    desk: Vec<u8>,
    src_w: usize,
    src_h: usize,
    /// Pointer position on the output (pixels) and visibility.
    pointer: Option<(i32, i32)>,
    /// Duplication just (re)opened: no image with a real present arrived yet.
    fresh: bool,
    /// `desk` holds a real picture.
    have: bool,
    opened: Instant,
    /// Reopened because only pointer updates came (still screen).
    retries: u32,
}

impl Grabber {
    fn new(display: DisplayId, width: usize, height: usize, show_cursor: bool) -> Self {
        Self { display, width, height, show_cursor, d: None, desk: Vec::new(), src_w: 0, src_h: 0, pointer: None, fresh: true, have: false, opened: Instant::now(), retries: 0 }
    }

    /// Create the D3D11 device on the adapter that owns the display, and duplicate it.
    fn open(&mut self) -> Result<()> {
        self.d = None;
        let all = outputs();
        let o = all.get(self.display).or_else(|| all.first()).context("no display attached to the desktop")?;
        let mut device = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                &o.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
        }
        .context("D3D11CreateDevice")?;
        let device = device.context("no D3D11 device")?;
        let ctx = ctx.context("no D3D11 context")?;
        let out1: IDXGIOutput1 = o.output.cast().context("IDXGIOutput1")?;
        // Fails while a secure desktop (UAC prompt, lock screen) is shown: retried by run().
        let dup = unsafe { out1.DuplicateOutput(&device) }.context("DuplicateOutput")?;
        self.d = Some(Dup { device, ctx, dup, staging: None });
        self.fresh = true;
        self.opened = Instant::now();
        Ok(())
    }

    fn run(&mut self, stop: &AtomicBool, fps: u32, on_frame: &dyn Fn(Frame)) {
        let interval = Duration::from_secs_f64(1.0 / fps as f64);
        // When the next picture may go out. Advances by whole intervals, so the time spent on
        // converting and encoding one does not lower the frame rate.
        let mut due = Instant::now();
        let mut dirty = false;
        let mut logged = false;
        while !stop.load(Ordering::SeqCst) {
            if self.d.is_none() {
                if let Err(e) = self.open() {
                    if !logged {
                        crate::state::log(format!("capture paused: {e:#}"));
                        logged = true;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                logged = false;
            }
            // Wait for a new frame, but not past the moment a pending one is due (nothing is due
            // before the first image arrived: no busy loop then).
            let pending = dirty && self.have;
            let timeout = if pending { due.saturating_duration_since(Instant::now()) } else { Duration::from_millis(100) };
            match self.acquire(timeout.as_millis() as u32) {
                Ok(changed) => dirty |= changed,
                Err(e) => {
                    // ACCESS_LOST (mode change, secure desktop, fullscreen switch) or a device
                    // error: drop everything and duplicate again.
                    crate::state::log(format!("capture restarting: {e:#}"));
                    self.d = None;
                    dirty = true;
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
            }
            // Only the pointer moved since opening: that image is often still black. Opening
            // again makes Windows hand out the desktop, also when nothing on it changes.
            if self.fresh && self.retries < 3 && self.opened.elapsed() > Duration::from_millis(300) {
                self.retries += 1;
                self.d = None;
                continue;
            }
            if dirty && self.have && Instant::now() >= due {
                let mut pic = I420::new(self.width, self.height);
                bgra_to_i420(&self.desk, self.src_w, self.src_h, self.src_w * 4, &mut pic);
                if let Some((x, y)) = self.pointer.filter(|_| self.show_cursor) {
                    let sx = self.width as f32 / self.src_w as f32;
                    let sy = self.height as f32 / self.src_h as f32;
                    draw_arrow(&mut pic, (x as f32 * sx) as i32, (y as f32 * sy) as i32, sx.max(sy));
                }
                on_frame(Arc::new(pic));
                // Fell behind: start again from now instead of catching up in a burst.
                let now = Instant::now();
                due += interval;
                if due < now {
                    due = now;
                }
                dirty = false;
            }
        }
    }

    /// Wait up to `timeout_ms` for the next duplicated frame. Ok(true) if the picture (or the
    /// drawn pointer) changed.
    fn acquire(&mut self, timeout_ms: u32) -> Result<bool> {
        let d = self.d.as_mut().context("not open")?;
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        if let Err(e) = unsafe { d.dup.AcquireNextFrame(timeout_ms, &mut info, &mut res) } {
            if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                return Ok(false);
            }
            return Err(e.into());
        }
        let mut changed = false;
        let r = (|| -> Result<()> {
            // LastPresentTime == 0: only the pointer moved. Right after opening the image that
            // comes with it can be black (seen on Windows 11), so it only counts if it is not.
            let real = info.LastPresentTime != 0;
            if real || self.fresh {
                let tex: ID3D11Texture2D = res.as_ref().context("no desktop resource")?.cast()?;
                Self::copy_out(d, &tex, &mut self.desk, &mut self.src_w, &mut self.src_h)?;
                if real || self.retries >= 3 || self.desk.iter().step_by(997).any(|&b| b != 0 && b != 255) {
                    self.fresh = false;
                    self.retries = 0;
                    self.have = true;
                    changed = true;
                }
            }
            if self.show_cursor && info.LastMouseUpdateTime != 0 {
                let p = &info.PointerPosition;
                let now = p.Visible.as_bool().then_some((p.Position.x, p.Position.y));
                if now != self.pointer {
                    self.pointer = now;
                    changed = true;
                }
            }
            Ok(())
        })();
        let _ = unsafe { d.dup.ReleaseFrame() };
        r.map(|_| changed)
    }

    /// GPU texture -> staging texture -> `desk` (tightly packed BGRA).
    fn copy_out(d: &mut Dup, tex: &ID3D11Texture2D, desk: &mut Vec<u8>, w: &mut usize, h: &mut usize) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut desc) };
        let (tw, th) = (desc.Width as usize, desc.Height as usize);
        if d.staging.is_none() || (tw, th) != (*w, *h) {
            let sdesc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: D3D11_BIND_FLAG(0).0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: D3D11_RESOURCE_MISC_FLAG(0).0 as u32,
                MipLevels: 1,
                ArraySize: 1,
                ..desc
            };
            let mut st = None;
            unsafe { d.device.CreateTexture2D(&sdesc, None, Some(&mut st)) }.context("staging texture")?;
            d.staging = st;
            *w = tw;
            *h = th;
            desk.resize(tw * th * 4, 0);
        }
        let staging = d.staging.as_ref().context("no staging texture")?;
        unsafe { d.ctx.CopyResource(staging, tex) };
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { d.ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map)) }.context("map")?;
        let pitch = map.RowPitch as usize;
        let row = tw * 4;
        // SAFETY: the mapped staging texture holds `th` rows of `pitch` bytes until Unmap.
        let src = unsafe { std::slice::from_raw_parts(map.pData as *const u8, pitch * (th - 1) + row) };
        for y in 0..th {
            desk[y * row..(y + 1) * row].copy_from_slice(&src[y * pitch..y * pitch + row]);
        }
        unsafe { d.ctx.Unmap(staging, 0) };
        Ok(())
    }
}
