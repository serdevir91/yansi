//! Debug: decode an Annex-B .h264 file with openh264 and write raw I420 frames.
//! `cargo run --release -p client --example deccmp -- in.h264 out.yuv`
use openh264::formats::YUVSource;
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).unwrap();
    let mut out = std::fs::File::create(&a[2]).unwrap();
    let mut dec = openh264::decoder::Decoder::new().unwrap();
    let (mut n, mut errs) = (0, 0);
    for nal in openh264::nal_units(&data) {
        match dec.decode(nal) {
            Ok(Some(yuv)) => {
                let (w, h) = yuv.dimensions();
                let (ys, us, vs) = yuv.strides();
                for r in 0..h { out.write_all(&yuv.y()[r * ys..r * ys + w]).unwrap(); }
                for r in 0..h.div_ceil(2) { out.write_all(&yuv.u()[r * us..r * us + w.div_ceil(2)]).unwrap(); }
                for r in 0..h.div_ceil(2) { out.write_all(&yuv.v()[r * vs..r * vs + w.div_ceil(2)]).unwrap(); }
                n += 1;
            }
            Ok(None) => {}
            Err(e) => { errs += 1; eprintln!("err: {e}"); }
        }
    }
    eprintln!("frames {n} errors {errs}");
}
