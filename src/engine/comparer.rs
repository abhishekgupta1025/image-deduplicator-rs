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

impl ImageComparator for YiqPixelComparator {
    fn are_identical(&self, a: &RgbaImage, b: &RgbaImage, width: u32, height: u32) -> bool {
        let a_bytes = a.as_raw();
        let b_bytes = b.as_raw();

        if a_bytes.len() != b_bytes.len() || a_bytes.len() != (width * height * 4) as usize {
            return false;
        }

        // Fast path: exact raw memory match
        if a_bytes == b_bytes {
            return true;
        }

        let max_delta = 35215.0 * self.threshold * self.threshold;

        for i in (0..a_bytes.len()).step_by(4) {
            let r1 = a_bytes[i];
            let g1 = a_bytes[i + 1];
            let b1 = a_bytes[i + 2];
            let a1 = a_bytes[i + 3];

            let r2 = b_bytes[i];
            let g2 = b_bytes[i + 1];
            let b2 = b_bytes[i + 2];
            let a2 = b_bytes[i + 3];

            if r1 == r2 && g1 == g2 && b1 == b2 && a1 == a2 {
                continue;
            }

            // Alpha-composite onto neutral white canvas
            let alpha1 = a1 as f64 / 255.0;
            let alpha2 = a2 as f64 / 255.0;

            let pr1 = r1 as f64 * alpha1 + 255.0 * (1.0 - alpha1);
            let pg1 = g1 as f64 * alpha1 + 255.0 * (1.0 - alpha1);
            let pb1 = b1 as f64 * alpha1 + 255.0 * (1.0 - alpha1);

            let pr2 = r2 as f64 * alpha2 + 255.0 * (1.0 - alpha2);
            let pg2 = g2 as f64 * alpha2 + 255.0 * (1.0 - alpha2);
            let pb2 = b2 as f64 * alpha2 + 255.0 * (1.0 - alpha2);

            // sRGB -> YIQ transformation
            let y1 = pr1 * 0.29889531 + pg1 * 0.58662247 + pb1 * 0.11448223;
            let i1 = pr1 * 0.59597799 - pg1 * 0.27417610 - pb1 * 0.32180189;
            let q1 = pr1 * 0.21147017 - pg1 * 0.52261711 + pb1 * 0.31114694;

            let y2 = pr2 * 0.29889531 + pg2 * 0.58662247 + pb2 * 0.11448223;
            let i2 = pr2 * 0.59597799 - pg2 * 0.27417610 - pb2 * 0.32180189;
            let q2 = pr2 * 0.21147017 - pg2 * 0.52261711 + pb2 * 0.31114694;

            let dy = y1 - y2;
            let di = i1 - i2;
            let dq = q1 - q2;

            let delta = 0.5053 * dy * dy + 0.299 * di * di + 0.1957 * dq * dq;

            // Early exit on first differing pixel
            if delta > max_delta {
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
        let mut img1 = RgbaImage::new(4, 4);
        let mut img2 = RgbaImage::new(4, 4);
        for p in img1.pixels_mut() {
            *p = image::Rgba([120, 130, 140, 255]);
        }
        for p in img2.pixels_mut() {
            *p = image::Rgba([121, 130, 139, 255]);
        }
        assert!(cmp.are_identical(&img1, &img2, 4, 4));
    }

    #[test]
    fn test_different_images() {
        let cmp = YiqPixelComparator::default();
        let mut img1 = RgbaImage::new(4, 4);
        let mut img2 = RgbaImage::new(4, 4);
        for p in img1.pixels_mut() {
            *p = image::Rgba([0, 0, 0, 255]);
        }
        for p in img2.pixels_mut() {
            *p = image::Rgba([255, 255, 255, 255]);
        }
        assert!(!cmp.are_identical(&img1, &img2, 4, 4));
    }
}
