//! BGRA (desktop capture) -> I420 (encoder input), BT.709 limited range like the macOS path
//! (the clients render with BT.709 limited), with optional nearest-neighbour downscaling and a
//! simple drawn arrow cursor.

/// Planar 4:2:0 picture with even width and height.
pub struct I420 {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl I420 {
    pub fn new(width: usize, height: usize) -> Self {
        assert!(width % 2 == 0 && height % 2 == 0 && width > 0 && height > 0);
        let c = (width / 2) * (height / 2);
        Self { width, height, y: vec![16; width * height], u: vec![128; c], v: vec![128; c] }
    }
}

impl openh264::formats::YUVSource for I420 {
    fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }
    fn strides(&self) -> (usize, usize, usize) {
        (self.width, self.width / 2, self.width / 2)
    }
    fn y(&self) -> &[u8] {
        &self.y
    }
    fn u(&self) -> &[u8] {
        &self.u
    }
    fn v(&self) -> &[u8] {
        &self.v
    }
}

#[inline]
fn luma(b: i32, g: i32, r: i32) -> u8 {
    // BT.709, limited range (16..235), 8-bit fixed point.
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8
}

/// Convert a BGRA picture (`pitch` bytes per row) into `dst`, scaling to `dst`'s size by
/// nearest-neighbour sampling when the sizes differ. `src` must hold `pitch * sh` bytes.
pub fn bgra_to_i420(src: &[u8], sw: usize, sh: usize, pitch: usize, dst: &mut I420) {
    let (dw, dh) = (dst.width, dst.height);
    assert!(pitch >= sw * 4 && src.len() >= pitch * (sh - 1) + sw * 4);
    // Source column (byte offset) and row for each destination column/row.
    let xs: Vec<usize> = (0..dw).map(|x| (x * sw / dw).min(sw - 1) * 4).collect();
    let ys: Vec<usize> = (0..dh).map(|y| (y * sh / dh).min(sh - 1) * pitch).collect();
    let cw = dw / 2;
    for cy in 0..dh / 2 {
        let (r0, r1) = (ys[cy * 2], ys[cy * 2 + 1]);
        let (y0, y1) = dst.y.split_at_mut((cy * 2 + 1) * dw);
        let y0 = &mut y0[cy * 2 * dw..];
        let y1 = &mut y1[..dw];
        let urow = &mut dst.u[cy * cw..(cy + 1) * cw];
        let vrow = &mut dst.v[cy * cw..(cy + 1) * cw];
        for cx in 0..cw {
            let (c0, c1) = (xs[cx * 2], xs[cx * 2 + 1]);
            let (mut sb, mut sg, mut sr) = (0i32, 0i32, 0i32);
            for (row, out, i) in [(r0, &mut *y0, cx * 2), (r1, &mut *y1, cx * 2)] {
                for (k, c) in [c0, c1].into_iter().enumerate() {
                    let p = &src[row + c..row + c + 3];
                    let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
                    out[i + k] = luma(b, g, r);
                    sb += b;
                    sg += g;
                    sr += r;
                }
            }
            // Average of the 2x2 block for chroma.
            let (b, g, r) = ((sb + 2) >> 2, (sg + 2) >> 2, (sr + 2) >> 2);
            urow[cx] = (((-26 * r - 87 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            vrow[cx] = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
        }
    }
}

/// Classic arrow pointer, 12x19: '#' = black outline, '.' = white fill.
const ARROW: [&str; 19] = [
    "#           ",
    "##          ",
    "#.#         ",
    "#..#        ",
    "#...#       ",
    "#....#      ",
    "#.....#     ",
    "#......#    ",
    "#.......#   ",
    "#........#  ",
    "#.........# ",
    "#......#####",
    "#...#..#    ",
    "#..# #..#   ",
    "#.#  #..#   ",
    "##    #..#  ",
    "#     #..#  ",
    "       #..# ",
    "        ##  ",
];

/// Draw a generic arrow cursor with its tip at (x, y) in `dst` pixels. Only luma is changed
/// (chroma stays from the picture underneath), which keeps it cheap and reads fine on screens.
pub fn draw_arrow(dst: &mut I420, x: i32, y: i32, scale: f32) {
    let s = scale.max(0.5);
    let (h, w) = ((ARROW.len() as f32 * s) as i32, (12.0 * s) as i32);
    for py in 0..h {
        let row = ARROW[((py as f32 / s) as usize).min(ARROW.len() - 1)].as_bytes();
        let ty = y + py;
        if ty < 0 || ty >= dst.height as i32 {
            continue;
        }
        for px in 0..w {
            let c = row[((px as f32 / s) as usize).min(row.len() - 1)];
            let tx = x + px;
            if tx < 0 || tx >= dst.width as i32 {
                continue;
            }
            let v = match c {
                b'#' => 16,
                b'.' => 235,
                _ => continue,
            };
            dst.y[ty as usize * dst.width + tx as usize] = v;
            // Neutral chroma under the white fill so it is not tinted by the content.
            if c == b'.' {
                let ci = (ty as usize / 2) * (dst.width / 2) + tx as usize / 2;
                dst.u[ci] = 128;
                dst.v[ci] = 128;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, pitch: usize, bgr: [u8; 3]) -> Vec<u8> {
        let mut v = vec![0u8; pitch * h];
        for y in 0..h {
            for x in 0..w {
                v[y * pitch + x * 4..y * pitch + x * 4 + 4].copy_from_slice(&[bgr[0], bgr[1], bgr[2], 255]);
            }
        }
        v
    }

    #[test]
    fn bt709_limited_levels() {
        let mut d = I420::new(4, 4);
        bgra_to_i420(&solid(4, 4, 16, [255, 255, 255]), 4, 4, 16, &mut d);
        assert!(d.y.iter().all(|&v| v == 235), "white {:?}", &d.y[..4]);
        assert!(d.u.iter().chain(&d.v).all(|&v| (127..=129).contains(&v)));
        bgra_to_i420(&solid(4, 4, 16, [0, 0, 0]), 4, 4, 16, &mut d);
        assert!(d.y.iter().all(|&v| v == 16));
        // Pure red in BT.709 limited: Y ~63, Cb ~102, Cr ~240.
        bgra_to_i420(&solid(4, 4, 16, [0, 0, 255]), 4, 4, 16, &mut d);
        assert!((62..=64).contains(&d.y[0]), "Y {}", d.y[0]);
        assert!((100..=104).contains(&d.u[0]), "U {}", d.u[0]);
        assert!((238..=240).contains(&d.v[0]), "V {}", d.v[0]);
    }

    #[test]
    fn row_pitch_and_downscale() {
        // 8x6 source with padded rows (pitch 40), left half black, right half white -> 4x2.
        let (w, h, pitch) = (8, 6, 40);
        let mut src = solid(w, h, pitch, [0, 0, 0]);
        for y in 0..h {
            for x in 4..8 {
                src[y * pitch + x * 4..y * pitch + x * 4 + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        let mut d = I420::new(4, 2);
        bgra_to_i420(&src, w, h, pitch, &mut d);
        assert_eq!(&d.y[..4], &[16, 16, 235, 235]);
    }

    #[test]
    fn arrow_stays_inside() {
        let mut d = I420::new(16, 16);
        draw_arrow(&mut d, 10, 10, 1.0);
        draw_arrow(&mut d, -5, -5, 2.0);
        assert_eq!(d.y[10 * 16 + 10], 16);
    }
}
