//! Hardware H.264 encoder on VideoToolbox, tuned for real-time streaming:
#![allow(unsafe_op_in_unsafe_fn)]
//! low-latency rate control, no B-frames, keyframes only on request.

#![allow(non_upper_case_globals, non_snake_case)]

use anyhow::{bail, Result};
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use std::ffi::c_void;
use std::ptr;
use std::sync::mpsc::Sender;
use std::sync::Mutex;

pub type OSStatus = i32;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFArrayRef = *const c_void;
type CMSampleBufferRef = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

impl CMTime {
    fn micros(us: u64) -> Self {
        Self { value: us as i64, timescale: 1_000_000, flags: 1, epoch: 0 }
    }
    fn invalid() -> Self {
        Self { value: 0, timescale: 0, flags: 0, epoch: 0 }
    }
}

const kCMVideoCodecType_H264: u32 = u32::from_be_bytes(*b"avc1");
const kVTEncodeInfo_FrameDropped: u32 = 1 << 1;

type OutputCallback = extern "C" fn(*mut c_void, *mut c_void, OSStatus, u32, CMSampleBufferRef);

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    static kVTCompressionPropertyKey_RealTime: CFStringRef;
    static kVTCompressionPropertyKey_ProfileLevel: CFStringRef;
    static kVTProfileLevel_H264_ConstrainedHigh_AutoLevel: CFStringRef;
    static kVTProfileLevel_H264_High_AutoLevel: CFStringRef;
    static kVTProfileLevel_H264_Main_AutoLevel: CFStringRef;
    static kVTCompressionPropertyKey_AllowFrameReordering: CFStringRef;
    static kVTCompressionPropertyKey_AverageBitRate: CFStringRef;
    static kVTCompressionPropertyKey_MaxKeyFrameInterval: CFStringRef;
    static kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration: CFStringRef;
    static kVTCompressionPropertyKey_ExpectedFrameRate: CFStringRef;
    static kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality: CFStringRef;
    static kVTVideoEncoderSpecification_EnableLowLatencyRateControl: CFStringRef;
    static kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: CFStringRef;
    static kVTEncodeFrameOptionKey_ForceKeyFrame: CFStringRef;
    static kVTCompressionPropertyKey_MaxAllowedFrameQP: CFStringRef;

    fn VTCompressionSessionCreate(
        allocator: *const c_void,
        width: i32,
        height: i32,
        codec: u32,
        encoder_spec: CFDictionaryRef,
        source_attrs: CFDictionaryRef,
        compressed_allocator: *const c_void,
        callback: OutputCallback,
        refcon: *mut c_void,
        out: *mut *mut c_void,
    ) -> OSStatus;
    fn VTSessionSetProperty(session: *mut c_void, key: CFStringRef, value: *const c_void) -> OSStatus;
    fn VTCompressionSessionPrepareToEncodeFrames(session: *mut c_void) -> OSStatus;
    fn VTCompressionSessionEncodeFrame(
        session: *mut c_void,
        image: *mut c_void,
        pts: CMTime,
        duration: CMTime,
        props: CFDictionaryRef,
        src_refcon: *mut c_void,
        info_out: *mut u32,
    ) -> OSStatus;
    fn VTCompressionSessionCompleteFrames(session: *mut c_void, until: CMTime) -> OSStatus;
    fn VTCompressionSessionInvalidate(session: *mut c_void);
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    static kCMSampleAttachmentKey_NotSync: CFStringRef;
    fn CMSampleBufferGetDataBuffer(sb: CMSampleBufferRef) -> *mut c_void;
    fn CMBlockBufferGetDataLength(bb: *mut c_void) -> usize;
    fn CMBlockBufferCopyDataBytes(bb: *mut c_void, offset: usize, len: usize, dest: *mut c_void) -> OSStatus;
    fn CMSampleBufferGetFormatDescription(sb: CMSampleBufferRef) -> *mut c_void;
    fn CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
        desc: *mut c_void,
        index: usize,
        ptr_out: *mut *const u8,
        size_out: *mut usize,
        count_out: *mut usize,
        nal_header_len_out: *mut i32,
    ) -> OSStatus;
    fn CMSampleBufferGetSampleAttachmentsArray(sb: CMSampleBufferRef, create: u8) -> CFArrayRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(a: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(a: CFArrayRef, i: isize) -> *const c_void;
    fn CFDictionaryGetValue(d: CFDictionaryRef, key: *const c_void) -> *const c_void;
    fn CFBooleanGetValue(b: *const c_void) -> u8;
    fn CFRelease(p: *const c_void);
}

pub struct EncodedFrame {
    /// Annex-B byte stream (SPS/PPS prepended on keyframes).
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub capture_us: u64,
}

struct Shared {
    tx: Mutex<Sender<EncodedFrame>>,
}

pub struct Encoder {
    session: *mut c_void,
    shared: *mut Shared,
    force_kf: CFDictionary<CFString, CFType>,
    lock: Mutex<()>,
}

unsafe impl Send for Encoder {}
unsafe impl Sync for Encoder {}

fn cfs(s: CFStringRef) -> CFString {
    unsafe { CFString::wrap_under_get_rule(s as _) }
}

fn set_prop(session: *mut c_void, name: &str, key: CFStringRef, val: &CFType) -> bool {
    let st = unsafe { VTSessionSetProperty(session, key, val.as_CFTypeRef()) };
    if st != 0 {
        eprintln!("[vt] property {name} rejected ({st})");
    }
    st == 0
}

impl Encoder {
    /// `max_qp`: upper bound for the frame QP (lower = sharper, more bits). Used on the local
    /// network so parts of the screen never stay blurry after fast motion; `None` over the internet.
    pub fn new(width: u32, height: u32, fps: u32, bitrate_bps: u32, max_qp: Option<i32>, tx: Sender<EncodedFrame>) -> Result<Self> {
        let shared = Box::into_raw(Box::new(Shared { tx: Mutex::new(tx) }));
        let mut session: *mut c_void = ptr::null_mut();
        let make_spec = |low_latency: bool| {
            let mut pairs: Vec<(CFString, CFType)> = vec![(
                cfs(unsafe { kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder }),
                CFBoolean::true_value().as_CFType(),
            )];
            if low_latency {
                pairs.push((
                    cfs(unsafe { kVTVideoEncoderSpecification_EnableLowLatencyRateControl }),
                    CFBoolean::true_value().as_CFType(),
                ));
            }
            CFDictionary::from_CFType_pairs(&pairs)
        };
        let mut low_latency = true;
        let mut st = -1;
        for ll in [true, false] {
            let spec = make_spec(ll);
            st = unsafe {
                VTCompressionSessionCreate(
                    ptr::null(),
                    width as i32,
                    height as i32,
                    kCMVideoCodecType_H264,
                    spec.as_concrete_TypeRef() as _,
                    ptr::null(),
                    ptr::null(),
                    output_callback,
                    shared as *mut c_void,
                    &mut session,
                )
            };
            if st == 0 {
                low_latency = ll;
                break;
            }
            eprintln!("[vt] create (low_latency={ll}) failed: {st}");
        }
        if st != 0 || session.is_null() {
            unsafe { drop(Box::from_raw(shared)) };
            bail!("VTCompressionSessionCreate failed: {st}");
        }
        let t = CFBoolean::true_value().as_CFType();
        let f = CFBoolean::false_value().as_CFType();
        unsafe {
            set_prop(session, "RealTime", kVTCompressionPropertyKey_RealTime, &t);
            set_prop(session, "AllowFrameReordering", kVTCompressionPropertyKey_AllowFrameReordering, &f);
            let mut ok = false;
            for (n, p) in [
                ("ConstrainedHigh", kVTProfileLevel_H264_ConstrainedHigh_AutoLevel),
                ("High", kVTProfileLevel_H264_High_AutoLevel),
                ("Main", kVTProfileLevel_H264_Main_AutoLevel),
            ] {
                if set_prop(session, "ProfileLevel", kVTCompressionPropertyKey_ProfileLevel, &cfs(p).as_CFType()) {
                    eprintln!("[vt] profile {n}, low-latency rate control {low_latency}");
                    ok = true;
                    break;
                }
            }
            if !ok {
                eprintln!("[vt] using default profile");
            }
            set_prop(session, "AverageBitRate", kVTCompressionPropertyKey_AverageBitRate,
                &CFNumber::from(bitrate_bps as i64).as_CFType());
            set_prop(session, "ExpectedFrameRate", kVTCompressionPropertyKey_ExpectedFrameRate,
                &CFNumber::from(fps as i32).as_CFType());
            // Effectively no periodic keyframes: IDR only when the client asks.
            set_prop(session, "MaxKeyFrameInterval", kVTCompressionPropertyKey_MaxKeyFrameInterval,
                &CFNumber::from(i32::MAX).as_CFType());
            set_prop(session, "MaxKeyFrameIntervalDuration", kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration,
                &CFNumber::from(0i32).as_CFType());
            if let Some(qp) = max_qp {
                set_prop(session, "MaxAllowedFrameQP", kVTCompressionPropertyKey_MaxAllowedFrameQP,
                    &CFNumber::from(qp).as_CFType());
            }
            set_prop(session, "PrioritizeEncodingSpeedOverQuality",
                kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality, &t);
            // Low-latency rate control otherwise chains every P-frame through long-term
            // references (MMCO 4/6 + list reordering). openh264 (Windows/Mac clients) decodes
            // that wrongly without reporting an error: drifting, smearing picture.
            // Key by name: kVTCompressionPropertyKey_EnableLTR is missing before macOS 14.
            let ltr = CFString::from_static_string("EnableLTR");
            set_prop(session, "EnableLTR", ltr.as_concrete_TypeRef() as _, &f);
            VTCompressionSessionPrepareToEncodeFrames(session);
        }
        let force_kf = CFDictionary::from_CFType_pairs(&[(
            cfs(unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }),
            CFBoolean::true_value().as_CFType(),
        )]);
        Ok(Self { session, shared, force_kf, lock: Mutex::new(()) })
    }

    pub fn set_bitrate(&self, bps: u32) {
        let _g = self.lock.lock().unwrap();
        unsafe {
            set_prop(self.session, "AverageBitRate", kVTCompressionPropertyKey_AverageBitRate,
                &CFNumber::from(bps as i64).as_CFType());
        }
    }

    /// VideoToolbox retains the frame's pixel buffer for as long as it needs it.
    pub fn encode(&self, frame: &super::capture::Frame, capture_us: u64, keyframe: bool) {
        let pixel_buffer = frame.pixel_buffer();
        let _g = self.lock.lock().unwrap();
        let props = if keyframe { self.force_kf.as_concrete_TypeRef() as CFDictionaryRef } else { ptr::null() };
        let st = unsafe {
            VTCompressionSessionEncodeFrame(
                self.session,
                pixel_buffer,
                CMTime::micros(capture_us),
                CMTime::invalid(),
                props,
                capture_us as usize as *mut c_void,
                ptr::null_mut(),
            )
        };
        if st != 0 {
            eprintln!("[vt] encode failed: {st}");
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            VTCompressionSessionCompleteFrames(self.session, CMTime::invalid());
            VTCompressionSessionInvalidate(self.session);
            CFRelease(self.session);
            drop(Box::from_raw(self.shared));
        }
    }
}

extern "C" fn output_callback(refcon: *mut c_void, src_refcon: *mut c_void, status: OSStatus, flags: u32, sb: CMSampleBufferRef) {
    if status != 0 || sb.is_null() || flags & kVTEncodeInfo_FrameDropped != 0 {
        return;
    }
    let shared = unsafe { &*(refcon as *const Shared) };
    let capture_us = src_refcon as usize as u64;
    unsafe {
        let keyframe = is_keyframe(sb);
        let mut out = Vec::new();
        if keyframe {
            append_parameter_sets(sb, &mut out);
        }
        let bb = CMSampleBufferGetDataBuffer(sb);
        if bb.is_null() {
            return;
        }
        let len = CMBlockBufferGetDataLength(bb);
        let mut avcc = vec![0u8; len];
        if CMBlockBufferCopyDataBytes(bb, 0, len, avcc.as_mut_ptr() as _) != 0 {
            return;
        }
        // AVCC (4-byte big-endian lengths) -> Annex-B start codes.
        let mut i = 0;
        while i + 4 <= avcc.len() {
            let n = u32::from_be_bytes(avcc[i..i + 4].try_into().unwrap()) as usize;
            i += 4;
            if i + n > avcc.len() {
                break;
            }
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(&avcc[i..i + n]);
            i += n;
        }
        let _ = shared.tx.lock().unwrap().send(EncodedFrame { data: out, keyframe, capture_us });
    }
}

unsafe fn is_keyframe(sb: CMSampleBufferRef) -> bool {
    let arr = CMSampleBufferGetSampleAttachmentsArray(sb, 0);
    if arr.is_null() || CFArrayGetCount(arr) == 0 {
        return true;
    }
    let dict = CFArrayGetValueAtIndex(arr, 0);
    let v = CFDictionaryGetValue(dict, kCMSampleAttachmentKey_NotSync);
    v.is_null() || CFBooleanGetValue(v) == 0
}

unsafe fn append_parameter_sets(sb: CMSampleBufferRef, out: &mut Vec<u8>) {
    let desc = CMSampleBufferGetFormatDescription(sb);
    if desc.is_null() {
        return;
    }
    let mut count = 0usize;
    let mut p: *const u8 = ptr::null();
    let mut sz = 0usize;
    if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(desc, 0, &mut p, &mut sz, &mut count, ptr::null_mut()) != 0 {
        return;
    }
    for idx in 0..count {
        if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(desc, idx, &mut p, &mut sz, ptr::null_mut(), ptr::null_mut()) == 0 {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(std::slice::from_raw_parts(p, sz));
        }
    }
}
