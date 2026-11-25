use image::RgbaImage;

/// Strategy trait for image comparison. Enables pluggable comparison algorithms.
pub trait ImageComparator: Send + Sync {
    fn are_identical(&self, a: &RgbaImage, b: &RgbaImage, width: u32, height: u32) -> bool;
}

/// Compares RGBA images in YIQ color space using the pixelmatch perceptual distance formula.
#[derive(Debug, Clone)]
pub struct YiqPixelComparator {
    pub threshold: f64,
}

impl Default for YiqPixelComparator {
    fn default() -> Self {
        Self { threshold: 0.1 }
    }
}

impl YiqPixelComparator {
    pub fn new(threshold: f64) -> Self {
        Self { threshold }
    }
}

#[inline(always)]
fn pixel_yiq_delta(p1: &[u8], p2: &[u8]) -> f32 {
    if p1 == p2 {
        return 0.0;
    }

    const INV_255: f32 = 1.0 / 255.0;
    let alpha1 = p1[3] as f32 * INV_255;
    let alpha2 = p2[3] as f32 * INV_255;

    // Alpha-composite onto white canvas and compute channel deltas directly (cuts YIQ mults in half)
    let pr1 = p1[0] as f32 * alpha1 + 255.0 * (1.0 - alpha1);
    let pg1 = p1[1] as f32 * alpha1 + 255.0 * (1.0 - alpha1);
    let pb1 = p1[2] as f32 * alpha1 + 255.0 * (1.0 - alpha1);

    let pr2 = p2[0] as f32 * alpha2 + 255.0 * (1.0 - alpha2);
    let pg2 = p2[1] as f32 * alpha2 + 255.0 * (1.0 - alpha2);
    let pb2 = p2[2] as f32 * alpha2 + 255.0 * (1.0 - alpha2);

    let dr = pr1 - pr2;
    let dg = pg1 - pg2;
    let db = pb1 - pb2;

    let dy = dr * 0.298_895_3 + dg * 0.586_622_5 + db * 0.11448223;
    let di = dr * 0.59597799 - dg * 0.274_176_1 - db * 0.321_801_9;
    let dq = dr * 0.21147017 - dg * 0.522_617_1 + db * 0.31114694;

    0.5053 * dy * dy + 0.299 * di * di + 0.1957 * dq * dq
}

impl ImageComparator for YiqPixelComparator {
    fn are_identical(&self, a: &RgbaImage, b: &RgbaImage, width: u32, height: u32) -> bool {
        let a_bytes = a.as_raw();
        let b_bytes = b.as_raw();

        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4));

        if expected_len != Some(a_bytes.len()) || a_bytes.len() != b_bytes.len() {
            return false;
        }

        // Fast path: exact raw memory match
        if a_bytes == b_bytes {
            return true;
        }

        let max_delta = (35215.0 * self.threshold * self.threshold) as f32;

        // Process in fixed-size 4-pixel (16-byte) blocks for SIMD auto-vectorization
        let a_blocks = a_bytes.chunks_exact(16);
        let b_blocks = b_bytes.chunks_exact(16);
        let a_rem = a_blocks.remainder();
        let b_rem = b_blocks.remainder();

        for (ba, bb) in a_blocks.zip(b_blocks) {
            if ba == bb {
                continue;
            }
            let deltas = [
                pixel_yiq_delta(&ba[0..4], &bb[0..4]),
                pixel_yiq_delta(&ba[4..8], &bb[4..8]),
                pixel_yiq_delta(&ba[8..12], &bb[8..12]),
                pixel_yiq_delta(&ba[12..16], &bb[12..16]),
            ];
            if deltas[0] > max_delta
                || deltas[1] > max_delta
                || deltas[2] > max_delta
                || deltas[3] > max_delta
            {
                return false;
            }
        }

        for (pa, pb) in a_rem.chunks_exact(4).zip(b_rem.chunks_exact(4)) {
            if pixel_yiq_delta(pa, pb) > max_delta {
                return false;
            }
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_identical_images() {
        let cmp = YiqPixelComparator::default();
        let mut img1 = RgbaImage::new(4, 4);
        let mut img2 = RgbaImage::new(4, 4);
        for p in img1.pixels_mut() {
            *p = image::Rgba([120, 130, 140, 255]);
        }
        for p in img2.pixels_mut() {
            *p = image::Rgba([120, 130, 140, 255]);
        }
        assert!(cmp.are_identical(&img1, &img2, 4, 4));
    }

    #[test]
    fn test_perceptual_delta_within_threshold() {
        let cmp = YiqPixelComparator::default();
        let mut img1 = RgbaImage::new(5, 5); // tests both 4-pixel SIMD blocks and remainder
        let mut img2 = RgbaImage::new(5, 5);
        for p in img1.pixels_mut() {
            *p = image::Rgba([120, 130, 140, 255]);
        }
        for p in img2.pixels_mut() {
            *p = image::Rgba([121, 130, 139, 255]);
        }
        assert!(cmp.are_identical(&img1, &img2, 5, 5));
    }

    #[test]
    fn test_different_images_and_tail_pixel() {
        let cmp = YiqPixelComparator::default();
        let mut img1 = RgbaImage::new(5, 1);
        let mut img2 = RgbaImage::new(5, 1);
        for p in img1.pixels_mut() {
            *p = image::Rgba([0, 0, 0, 255]);
        }
        for p in img2.pixels_mut() {
            *p = image::Rgba([0, 0, 0, 255]);
        }
        // Difference specifically in the 5th (remainder) pixel
        img2.put_pixel(4, 0, image::Rgba([255, 255, 255, 255]));
        assert!(!cmp.are_identical(&img1, &img2, 5, 1));
    }

    #[test]
    fn test_dimension_overflow_guard() {
        let cmp = YiqPixelComparator::default();
        let img1 = RgbaImage::new(1, 1);
        let img2 = RgbaImage::new(1, 1);
        assert!(!cmp.are_identical(&img1, &img2, u32::MAX, u32::MAX));
    }
}
