//! Screen capture: primary display, downscaled, JPEG.
use image::{codecs::jpeg::JpegEncoder, DynamicImage};

/// Maps a pixel in the screenshot to a point on the screen.
#[derive(Clone, Copy, Debug)]
pub struct Map {
    pub ox: f64,
    pub oy: f64,
    pub sx: f64,
    pub sy: f64,
}

impl Map {
    pub fn to_screen(&self, x: f64, y: f64) -> (i32, i32) {
        ((self.ox + x * self.sx).round() as i32, (self.oy + y * self.sy).round() as i32)
    }
}

pub struct Shot {
    pub jpeg: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub map: Map,
    /// Brightness on a coarse grid, for `changed`.
    pub sig: Vec<u8>,
}

const SIG_W: u32 = 48;
const SIG_H: u32 = 30;

fn signature(rgb: &image::RgbImage) -> Vec<u8> {
    let (w, h) = rgb.dimensions();
    let mut sig = Vec::with_capacity((SIG_W * SIG_H) as usize);
    for gy in 0..SIG_H {
        for gx in 0..SIG_W {
            let p = rgb.get_pixel((gx * w / SIG_W + w / (SIG_W * 2)).min(w - 1), (gy * h / SIG_H + h / (SIG_H * 2)).min(h - 1));
            sig.push(((p[0] as u32 + p[1] as u32 * 2 + p[2] as u32) / 4) as u8);
        }
    }
    sig
}

/// Whether two screenshots differ by more than a ticking clock or a blinking cursor.
pub fn changed(a: &[u8], b: &[u8]) -> bool {
    a.len() != b.len() || a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 12).count() >= 4
}

/// The size to send: at most `max_w` wide and small enough that vision models
/// use it as is (28 px patches, 1568 patches, 1568 px on the long edge), so
/// the coordinates a model returns are pixels of the image we sent.
pub fn fit(w: u32, h: u32, max_w: u32) -> (u32, u32) {
    let mut tw = w.min(max_w).max(1);
    loop {
        let th = ((h as f64) * (tw as f64) / (w as f64)).round().max(1.0) as u32;
        let patches = tw.div_ceil(28) * th.div_ceil(28);
        if (patches <= 1568 && th <= 1568 && tw <= 1568) || tw <= 280 {
            return (tw, th);
        }
        tw -= 28;
    }
}

pub fn capture(max_w: u32, quality: u8) -> Result<Shot, String> {
    let fail = |e: xcap::XCapError| format!("Screen capture failed: {e}");
    let monitors = xcap::Monitor::all().map_err(fail)?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or(monitors.first())
        .ok_or("No display found.")?;
    let img = monitor
        .capture_image()
        .map_err(|e| format!("Screen capture failed ({e}). Check the Screen Recording permission."))?;
    let (w, h) = fit(img.width(), img.height(), max_w);
    let small = if (w, h) == (img.width(), img.height()) {
        img
    } else {
        // Box sampling: several times faster than a filtered resize, and sharp enough for text.
        image::imageops::thumbnail(&img, w, h)
    };
    let rgb = DynamicImage::ImageRgba8(small).to_rgb8();
    let sig = signature(&rgb);
    let mut jpeg = Vec::with_capacity(160 * 1024);
    JpegEncoder::new_with_quality(&mut jpeg, quality)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    let map = Map {
        ox: monitor.x().map_err(fail)? as f64,
        oy: monitor.y().map_err(fail)? as f64,
        sx: monitor.width().map_err(fail)? as f64 / w as f64,
        sy: monitor.height().map_err(fail)? as f64 / h as f64,
    };
    Ok(Shot { jpeg, w, h, map, sig })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_small_screens() {
        assert_eq!(fit(1280, 720, 1280), (1280, 720));
    }

    #[test]
    fn fit_downscales_retina() {
        assert_eq!(fit(2880, 1800, 1280), (1280, 800));
    }

    #[test]
    fn fit_respects_patch_budget() {
        let (w, h) = fit(1600, 1200, 1280);
        assert!(w.div_ceil(28) * h.div_ceil(28) <= 1568, "{w}x{h}");
        assert!(w < 1280);
    }

    #[test]
    fn change_detection_ignores_small_differences() {
        let a = vec![100u8; 1440];
        let mut b = a.clone();
        b[7] = 200;
        assert!(!changed(&a, &b));
        for cell in b.iter_mut().take(40) {
            *cell = 200;
        }
        assert!(changed(&a, &b));
    }

    #[test]
    fn map_scales_and_offsets() {
        let m = Map { ox: 100.0, oy: 0.0, sx: 1.5, sy: 1.5 };
        assert_eq!(m.to_screen(100.0, 200.0), (250, 300));
    }
}

#[cfg(test)]
mod timing {
    /// Run with: cargo test timing -- --ignored --nocapture
    #[test]
    #[ignore]
    fn capture_speed() {
        use std::time::Instant;
        let t = Instant::now();
        let monitors = xcap::Monitor::all().unwrap();
        println!("list monitors: {:?}", t.elapsed());
        let m = monitors.iter().find(|m| m.is_primary().unwrap_or(false)).unwrap();
        let t = Instant::now();
        let img = m.capture_image().unwrap();
        println!("capture {}x{}: {:?}", img.width(), img.height(), t.elapsed());
        println!("monitor reports {:?}x{:?} at {:?},{:?} scale {:?}", m.width(), m.height(), m.x(), m.y(), m.scale_factor());
        for _ in 0..3 {
            let t = Instant::now();
            let shot = super::capture(1280, 60).unwrap();
            println!("full capture -> {}x{} {} KB: {:?}", shot.w, shot.h, shot.jpeg.len() / 1024, t.elapsed());
        }
    }
}
