//! The coverage curve: what a glyph's raw coverage becomes before blending.
//!
//! Raw coverage blended as-is makes light text on a dark background lose ink,
//! because the blend is done on gamma-encoded values. Windows corrects for it
//! in the pixel shader; the correction below follows the contrast half of
//! `microsoft/terminal`'s `src/renderer/atlas/dwrite.hlsl`
//! (`DWrite_EnhanceContrast`, `DWrite_ApplyLightOnDarkContrastAdjustment`),
//! which is MIT licensed, Copyright (c) Microsoft Corporation:
//!
//! ```text
//! contrast = enhanced_contrast * saturate(4 * (0.75 - rec601_luminance(fg)))
//! enhance(a, k) = a * (k + 1) / (a * k + 1)
//! ```
//!
//! The gamma half of that file uses a table of ratios per gamma value that we
//! do not carry. In its place is one parametric step, `a^(1 / (1 + boost *
//! luminance))`: it lifts the alpha of light text and leaves dark text alone,
//! which is the direction the Microsoft table goes. Both strengths are
//! parameters, so they can be tuned (or turned to zero) without touching code.
//!
//! The curve depends on the foreground only through its luminance, so it is
//! tabulated once: 33 luminance buckets by 256 alphas. Blending a pixel is a
//! table read, never a float operation.

const BUCKETS: usize = 33;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverageParams {
    /// Strength of the contrast step. 0 disables it; Windows Terminal ships 0.5.
    pub enhanced_contrast: f32,
    /// Strength of the gamma step. 0 disables it.
    pub gamma_boost: f32,
}

impl Default for CoverageParams {
    fn default() -> Self {
        CoverageParams {
            enhanced_contrast: 0.5,
            gamma_boost: 1.2,
        }
    }
}

impl CoverageParams {
    /// Raw coverage, untouched.
    pub const OFF: CoverageParams = CoverageParams {
        enhanced_contrast: 0.0,
        gamma_boost: 0.0,
    };
}

/// `a * (k + 1) / (a * k + 1)`.
pub fn enhance(a: f32, k: f32) -> f32 {
    a * (k + 1.0) / (a * k + 1.0)
}

/// Rec. 601 luma of an sRGB colour, 0..=1.
pub fn luminance(r: u8, g: u8, b: u8) -> f32 {
    (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
}

/// The corrected alpha for a foreground of the given luminance.
pub fn correct(alpha: f32, lum: f32, p: CoverageParams) -> f32 {
    let contrast = p.enhanced_contrast * (4.0 * (0.75 - lum)).clamp(0.0, 1.0);
    let a = enhance(alpha.clamp(0.0, 1.0), contrast);
    a.powf(1.0 / (1.0 + p.gamma_boost * lum)).clamp(0.0, 1.0)
}

pub struct CoverageCurve {
    params: CoverageParams,
    table: Vec<u8>,
}

impl CoverageCurve {
    pub fn new(params: CoverageParams) -> Self {
        let mut table = vec![0u8; BUCKETS * 256];
        for bucket in 0..BUCKETS {
            let lum = bucket as f32 / (BUCKETS - 1) as f32;
            for a in 0..256 {
                let v = correct(a as f32 / 255.0, lum, params);
                table[bucket * 256 + a] = (v * 255.0).round() as u8;
            }
        }
        CoverageCurve { params, table }
    }

    pub fn params(&self) -> CoverageParams {
        self.params
    }

    /// The 256-entry row for a foreground of this luminance.
    pub fn row(&self, lum: f32) -> &[u8] {
        let bucket = (lum.clamp(0.0, 1.0) * (BUCKETS - 1) as f32).round() as usize;
        &self.table[bucket * 256..bucket * 256 + 256]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_is_the_identity() {
        let curve = CoverageCurve::new(CoverageParams::OFF);
        for lum in [0.0, 0.5, 1.0] {
            for a in 0..=255usize {
                assert_eq!(curve.row(lum)[a] as usize, a);
            }
        }
    }

    #[test]
    fn gamma_serves_light_text_and_contrast_serves_dark_text() {
        let both = CoverageCurve::new(CoverageParams::default());
        assert!(both.row(0.9)[128] > 128 + 20);
        let contrast_only = CoverageCurve::new(CoverageParams {
            gamma_boost: 0.0,
            ..CoverageParams::default()
        });
        assert_eq!(
            contrast_only.row(0.9)[128],
            128,
            "no contrast step for light text"
        );
        assert!(
            contrast_only.row(0.0)[128] > 128,
            "dark text gets the contrast step"
        );
    }

    #[test]
    fn the_curve_keeps_its_ends_and_never_goes_down() {
        let curve = CoverageCurve::new(CoverageParams::default());
        for lum in [0.0, 0.3, 0.8, 1.0] {
            let row = curve.row(lum);
            assert_eq!((row[0], row[255]), (0, 255));
            assert!(row.windows(2).all(|w| w[0] <= w[1]));
        }
    }
}
