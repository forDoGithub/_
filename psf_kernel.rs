// Point Spread Function Kernel for Lithography Simulation
// SEED D1: PsfKernel - optical proximity effect modeling
//
// H₀: PsfKernel convolution correctly models aerial image intensity
//
// THREE INSIGHTS - Insight #2: Litho-Aware Cursor
//
// Lithography prints shapes differently than drawn due to optical effects:
// - Diffraction limits resolution (shapes blur at edges)
// - Proximity effects (nearby shapes affect each other)
// - Corner rounding (sharp corners become rounded)
//
// The Point Spread Function (PSF) models how light from each point spreads:
// - For a coherent source: Airy disk pattern
// - For partially coherent: Sum of Airy disks
// - Approximated as Gaussian for real-time rendering
//
// Aerial image = PSF ⊗ Mask (convolution)
// Printed contour = {points where aerial_image = threshold}

use std::f64::consts::PI;

/// Point Spread Function parameters
#[derive(Clone, Copy, Debug)]
pub struct PsfParams {
    /// Numerical aperture of the projection lens
    pub na: f64,
    /// Wavelength in nanometers (e.g., 193 for ArF, 13.5 for EUV)
    pub wavelength_nm: f64,
    /// Partial coherence factor (0 = coherent, 1 = incoherent)
    pub sigma: f64,
    /// Defocus in nanometers
    pub defocus_nm: f64,
}

impl Default for PsfParams {
    fn default() -> Self {
        Self {
            na: 1.35,           // Immersion lithography
            wavelength_nm: 193.0, // ArF excimer laser
            sigma: 0.75,        // Typical partial coherence
            defocus_nm: 0.0,    // Best focus
        }
    }
}

impl PsfParams {
    /// Create parameters for EUV lithography
    pub fn euv() -> Self {
        Self {
            na: 0.55,           // High-NA EUV (future: 0.55)
            wavelength_nm: 13.5, // EUV wavelength
            sigma: 0.8,
            defocus_nm: 0.0,
        }
    }

    /// Create parameters for ArF immersion lithography
    pub fn arf_immersion() -> Self {
        Self::default()
    }

    /// Resolution limit (minimum half-pitch) in nm
    pub fn resolution_nm(&self) -> f64 {
        // Rayleigh criterion: R = k1 * λ / NA
        let k1 = 0.25;  // Aggressive patterning
        k1 * self.wavelength_nm / self.na
    }

    /// Depth of focus in nm
    pub fn dof_nm(&self) -> f64 {
        // DOF = k2 * λ / NA²
        let k2 = 0.5;
        k2 * self.wavelength_nm / (self.na * self.na)
    }
}

/// Precomputed PSF kernel for convolution
#[derive(Clone, Debug)]
pub struct PsfKernel {
    /// Kernel values (2D, row-major)
    pub values: Vec<f32>,
    /// Kernel size (width = height = size)
    pub size: usize,
    /// Pixel size in nm
    pub pixel_nm: f64,
    /// Parameters used to generate kernel
    pub params: PsfParams,
    /// Sigma of Gaussian approximation in pixels
    sigma_pixels: f64,
}

impl PsfKernel {
    /// Create PSF kernel from parameters
    ///
    /// # Arguments
    /// * `params` - PSF parameters
    /// * `pixel_nm` - Size of each pixel in nanometers
    /// * `kernel_size` - Size of kernel (must be odd)
    pub fn new(params: PsfParams, pixel_nm: f64, kernel_size: usize) -> Self {
        let size = if kernel_size % 2 == 0 {
            kernel_size + 1  // Ensure odd
        } else {
            kernel_size
        };

        let half = (size / 2) as i32;

        // Gaussian sigma based on Airy disk approximation
        // First zero of Airy disk at r = 0.61 * λ / NA
        // Gaussian sigma ≈ 0.42 * λ / NA for good approximation
        let sigma_nm = 0.42 * params.wavelength_nm / params.na;

        // Account for defocus (increases blur)
        let defocus_factor = 1.0 + (params.defocus_nm / params.dof_nm()).powi(2);
        let effective_sigma_nm = sigma_nm * defocus_factor.sqrt();

        let sigma_pixels = effective_sigma_nm / pixel_nm;

        // Generate Gaussian kernel
        let mut values = vec![0.0f32; size * size];
        let mut sum = 0.0f64;

        for y in 0..size {
            for x in 0..size {
                let dx = (x as i32 - half) as f64;
                let dy = (y as i32 - half) as f64;
                let r_sq = dx * dx + dy * dy;

                // Gaussian: exp(-r² / (2σ²))
                let val = (-r_sq / (2.0 * sigma_pixels * sigma_pixels)).exp();
                values[y * size + x] = val as f32;
                sum += val;
            }
        }

        // Normalize to sum to 1
        for v in &mut values {
            *v = (*v as f64 / sum) as f32;
        }

        Self {
            values,
            size,
            pixel_nm,
            params,
            sigma_pixels,
        }
    }

    /// Create kernel for typical DUV lithography at given pixel size
    pub fn duv(pixel_nm: f64) -> Self {
        // Kernel size should be ~6σ
        let params = PsfParams::arf_immersion();
        let sigma_nm = 0.42 * params.wavelength_nm / params.na;
        let kernel_size = ((6.0 * sigma_nm / pixel_nm).ceil() as usize) | 1;
        Self::new(params, pixel_nm, kernel_size.max(5))
    }

    /// Create kernel for EUV lithography at given pixel size
    pub fn euv(pixel_nm: f64) -> Self {
        let params = PsfParams::euv();
        let sigma_nm = 0.42 * params.wavelength_nm / params.na;
        let kernel_size = ((6.0 * sigma_nm / pixel_nm).ceil() as usize) | 1;
        Self::new(params, pixel_nm, kernel_size.max(5))
    }

    /// Get kernel value at offset from center
    #[inline]
    pub fn get(&self, dx: i32, dy: i32) -> f32 {
        let half = (self.size / 2) as i32;
        if dx.abs() > half || dy.abs() > half {
            return 0.0;
        }
        let x = (dx + half) as usize;
        let y = (dy + half) as usize;
        self.values[y * self.size + x]
    }

    /// Half-size of kernel (extent from center)
    pub fn half_size(&self) -> i32 {
        (self.size / 2) as i32
    }

    /// Convolve with a binary mask image
    /// Returns aerial image intensity (0.0 to 1.0)
    pub fn convolve(&self, mask: &[u8], width: usize, height: usize) -> Vec<f32> {
        let mut result = vec![0.0f32; width * height];
        let half = self.half_size();

        for y in 0..height {
            for x in 0..width {
                let mut sum = 0.0f32;

                for ky in -half..=half {
                    for kx in -half..=half {
                        let mx = x as i32 + kx;
                        let my = y as i32 + ky;

                        if mx >= 0 && mx < width as i32 && my >= 0 && my < height as i32 {
                            let mask_val = mask[my as usize * width + mx as usize] as f32 / 255.0;
                            sum += mask_val * self.get(kx, ky);
                        }
                    }
                }

                result[y * width + x] = sum;
            }
        }

        result
    }

    /// Separable convolution (faster for large kernels)
    /// Approximates 2D Gaussian as two 1D passes
    pub fn convolve_separable(&self, mask: &[u8], width: usize, height: usize) -> Vec<f32> {
        // Generate 1D kernel
        let half = self.half_size();
        let mut kernel_1d = vec![0.0f32; self.size];
        let mut sum = 0.0f64;

        for i in 0..self.size {
            let d = (i as i32 - half) as f64;
            let val = (-d * d / (2.0 * self.sigma_pixels * self.sigma_pixels)).exp();
            kernel_1d[i] = val as f32;
            sum += val;
        }

        for v in &mut kernel_1d {
            *v /= sum as f32;
        }

        // Horizontal pass
        let mut temp = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                let mut acc = 0.0f32;
                for k in -half..=half {
                    let mx = x as i32 + k;
                    if mx >= 0 && mx < width as i32 {
                        let mask_val = mask[y * width + mx as usize] as f32 / 255.0;
                        acc += mask_val * kernel_1d[(k + half) as usize];
                    }
                }
                temp[y * width + x] = acc;
            }
        }

        // Vertical pass
        let mut result = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                let mut acc = 0.0f32;
                for k in -half..=half {
                    let my = y as i32 + k;
                    if my >= 0 && my < height as i32 {
                        acc += temp[my as usize * width + x] * kernel_1d[(k + half) as usize];
                    }
                }
                result[y * width + x] = acc;
            }
        }

        result
    }

    /// Extract contour at threshold intensity
    /// Returns list of (x, y) points on the contour
    pub fn extract_contour(
        aerial_image: &[f32],
        width: usize,
        height: usize,
        threshold: f32,
    ) -> Vec<(usize, usize)> {
        let mut contour = Vec::new();

        for y in 1..height - 1 {
            for x in 1..width - 1 {
                let val = aerial_image[y * width + x];

                // Check if this pixel is on the contour
                // (value crosses threshold with a neighbor)
                let neighbors = [
                    aerial_image[y * width + x - 1],      // left
                    aerial_image[y * width + x + 1],      // right
                    aerial_image[(y - 1) * width + x],    // up
                    aerial_image[(y + 1) * width + x],    // down
                ];

                let is_above = val >= threshold;
                for &n in &neighbors {
                    let n_above = n >= threshold;
                    if is_above != n_above {
                        contour.push((x, y));
                        break;
                    }
                }
            }
        }

        contour
    }
}

/// Threshold model for resist
#[derive(Clone, Copy, Debug)]
pub struct ResistModel {
    /// Threshold intensity (0.0 to 1.0)
    pub threshold: f32,
    /// Positive or negative resist
    pub positive: bool,
}

impl Default for ResistModel {
    fn default() -> Self {
        Self {
            threshold: 0.3,  // Typical threshold
            positive: true,
        }
    }
}

impl ResistModel {
    /// Check if a point prints (is exposed above threshold for positive resist)
    pub fn prints(&self, intensity: f32) -> bool {
        if self.positive {
            intensity >= self.threshold
        } else {
            intensity < self.threshold
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_psf_kernel_normalized() {
        let kernel = PsfKernel::duv(5.0);  // 5nm pixels

        // Kernel should sum to 1.0
        let sum: f32 = kernel.values.iter().sum();
        assert!(
            (sum - 1.0).abs() < 1e-5,
            "Kernel should be normalized, sum = {}",
            sum
        );
    }

    #[test]
    fn test_psf_kernel_symmetric() {
        let kernel = PsfKernel::duv(5.0);
        let half = kernel.half_size();

        // Should be radially symmetric
        for d in 1..=half {
            let v_right = kernel.get(d, 0);
            let v_left = kernel.get(-d, 0);
            let v_up = kernel.get(0, d);
            let v_down = kernel.get(0, -d);

            assert!(
                (v_right - v_left).abs() < 1e-6,
                "Horizontal symmetry failed"
            );
            assert!(
                (v_up - v_down).abs() < 1e-6,
                "Vertical symmetry failed"
            );
            assert!(
                (v_right - v_up).abs() < 1e-6,
                "Radial symmetry failed"
            );
        }
    }

    #[test]
    fn test_convolution_uniform_mask() {
        // H₀ verification: PsfKernel convolution correctly models aerial image intensity

        let kernel = PsfKernel::new(PsfParams::default(), 10.0, 11);

        // Uniform white mask should give uniform output
        let width = 50;
        let height = 50;
        let mask = vec![255u8; width * height];

        let aerial = kernel.convolve(&mask, width, height);

        // Interior pixels should be ~1.0
        let interior_val = aerial[25 * width + 25];
        assert!(
            (interior_val - 1.0).abs() < 0.01,
            "Uniform mask should give ~1.0, got {}",
            interior_val
        );
    }

    #[test]
    fn test_convolution_edge_blur() {
        let kernel = PsfKernel::new(PsfParams::default(), 10.0, 11);

        let width = 100;
        let height = 100;

        // Half black, half white (vertical edge at x=50)
        let mut mask = vec![0u8; width * height];
        for y in 0..height {
            for x in 50..width {
                mask[y * width + x] = 255;
            }
        }

        let aerial = kernel.convolve(&mask, width, height);

        // At the edge (x=50), intensity should be ~0.5
        let edge_val = aerial[50 * width + 50];
        assert!(
            (edge_val - 0.5).abs() < 0.1,
            "Edge should have ~0.5 intensity, got {}",
            edge_val
        );

        // Far from edge should be 0 or 1
        let dark_val = aerial[50 * width + 10];
        let bright_val = aerial[50 * width + 90];

        assert!(dark_val < 0.1, "Far dark should be ~0, got {}", dark_val);
        assert!(bright_val > 0.9, "Far bright should be ~1, got {}", bright_val);
    }

    #[test]
    fn test_separable_matches_direct() {
        let kernel = PsfKernel::new(PsfParams::default(), 10.0, 11);

        let width = 30;
        let height = 30;

        // Random-ish pattern
        let mut mask = vec![0u8; width * height];
        for i in 0..mask.len() {
            mask[i] = if (i * 7 + i / 3) % 3 == 0 { 255 } else { 0 };
        }

        let direct = kernel.convolve(&mask, width, height);
        let separable = kernel.convolve_separable(&mask, width, height);

        // Should be approximately equal
        for i in 0..direct.len() {
            assert!(
                (direct[i] - separable[i]).abs() < 0.05,
                "Separable should match direct at {}: {} vs {}",
                i, direct[i], separable[i]
            );
        }
    }

    #[test]
    fn test_contour_extraction() {
        let width = 50;
        let height = 50;

        // Create a simple gradient (ramp from 0 to 1)
        let mut aerial = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                aerial[y * width + x] = x as f32 / width as f32;
            }
        }

        let contour = PsfKernel::extract_contour(&aerial, width, height, 0.5);

        // Contour should be a vertical line near x=25
        assert!(!contour.is_empty());
        for &(x, _y) in &contour {
            assert!(
                (x as i32 - 25).abs() <= 1,
                "Contour point at x={} should be near 25",
                x
            );
        }
    }

    #[test]
    fn test_resolution_dof() {
        let duv = PsfParams::arf_immersion();
        let euv = PsfParams::euv();

        // DUV should have ~35nm resolution
        assert!(duv.resolution_nm() > 30.0 && duv.resolution_nm() < 50.0);

        // EUV should have better resolution
        assert!(euv.resolution_nm() < duv.resolution_nm());

        // Both should have reasonable DOF
        assert!(duv.dof_nm() > 50.0);
        assert!(euv.dof_nm() > 20.0);
    }
}
