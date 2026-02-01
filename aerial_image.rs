// Aerial Image Computation
// SEED D2: AerialImage - rasterize polygons and compute optical aerial image
//
// H₀: Aerial image correctly models optical intensity from mask geometry
//
// THREE INSIGHTS - Insight #2: Litho-Aware Cursor
//
// The aerial image is the optical intensity pattern projected onto the wafer:
// 1. Rasterize mask polygons into binary pixel grid
// 2. Convolve with PSF kernel (optical model)
// 3. Result: intensity map showing how light exposes resist
//
// This module bridges polygon geometry → raster → PSF convolution:
// - Polygon rasterization: convert DbPolygon to binary mask pixels
// - Aerial image computation: apply PSF to rasterized mask
// - Intensity query: sample aerial image at arbitrary coordinates
//
// For the litho-aware cursor:
// - Rasterize local region around cursor
// - Convolve with PSF
// - Extract printed contour at resist threshold
// - Display as-printed outline overlaid on drawn geometry

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::psf_kernel::{PsfKernel, ResistModel};

/// Aerial image computation engine
#[derive(Clone, Debug)]
pub struct AerialImage {
    /// Aerial image intensity values (0.0 to 1.0)
    pub pixels: Vec<f32>,
    /// Image width in pixels
    pub width: usize,
    /// Image height in pixels
    pub height: usize,
    /// Bounding box in database units that this image covers
    pub extent: DbBBox,
    /// Pixel size in database units (nm)
    pub pixel_size: i64,
}

impl AerialImage {
    /// Compute aerial image from polygons within a region
    ///
    /// # Arguments
    /// * `polygons` - Mask polygons (in database units)
    /// * `extent` - Region to compute (in database units)
    /// * `pixel_size` - Size of each pixel in database units
    /// * `kernel` - PSF kernel for convolution
    pub fn compute(
        polygons: &[DbPolygon],
        extent: &DbBBox,
        pixel_size: i64,
        kernel: &PsfKernel,
    ) -> Self {
        let width = ((extent.width() + pixel_size - 1) / pixel_size) as usize;
        let height = ((extent.height() + pixel_size - 1) / pixel_size) as usize;

        if width == 0 || height == 0 {
            return Self {
                pixels: Vec::new(),
                width: 0,
                height: 0,
                extent: *extent,
                pixel_size,
            };
        }

        // Step 1: Rasterize polygons to binary mask
        let mask = rasterize_polygons(polygons, extent, pixel_size, width, height);

        // Step 2: Convolve with PSF kernel
        let pixels = kernel.convolve_separable(&mask, width, height);

        Self {
            pixels,
            width,
            height,
            extent: *extent,
            pixel_size,
        }
    }

    /// Sample intensity at a point in database coordinates
    /// Returns None if point is outside the image extent
    pub fn sample(&self, point: DbCoord) -> Option<f32> {
        if self.width == 0 || self.height == 0 {
            return None;
        }

        let px = (point.x - self.extent.min.x) / self.pixel_size;
        let py = (point.y - self.extent.min.y) / self.pixel_size;

        if px < 0 || py < 0 || px >= self.width as i64 || py >= self.height as i64 {
            return None;
        }

        Some(self.pixels[py as usize * self.width + px as usize])
    }

    /// Sample with bilinear interpolation for smoother results
    pub fn sample_bilinear(&self, point: DbCoord) -> Option<f32> {
        if self.width < 2 || self.height < 2 {
            return self.sample(point);
        }

        let fx = (point.x - self.extent.min.x) as f64 / self.pixel_size as f64;
        let fy = (point.y - self.extent.min.y) as f64 / self.pixel_size as f64;

        if fx < 0.0 || fy < 0.0 || fx >= (self.width - 1) as f64 || fy >= (self.height - 1) as f64 {
            return self.sample(point);
        }

        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = x0 + 1;
        let y1 = y0 + 1;

        let tx = (fx - x0 as f64) as f32;
        let ty = (fy - y0 as f64) as f32;

        let v00 = self.pixels[y0 * self.width + x0];
        let v10 = self.pixels[y0 * self.width + x1];
        let v01 = self.pixels[y1 * self.width + x0];
        let v11 = self.pixels[y1 * self.width + x1];

        let top = v00 * (1.0 - tx) + v10 * tx;
        let bot = v01 * (1.0 - tx) + v11 * tx;
        let val = top * (1.0 - ty) + bot * ty;

        Some(val)
    }

    /// Check if a point prints (intensity above resist threshold)
    pub fn prints_at(&self, point: DbCoord, resist: &ResistModel) -> Option<bool> {
        self.sample(point).map(|intensity| resist.prints(intensity))
    }

    /// Get maximum intensity in the image
    pub fn max_intensity(&self) -> f32 {
        self.pixels.iter().cloned().fold(0.0f32, f32::max)
    }

    /// Get minimum intensity in the image
    pub fn min_intensity(&self) -> f32 {
        self.pixels.iter().cloned().fold(1.0f32, f32::min)
    }

    /// Compute CD (critical dimension) along a horizontal line at given y
    /// CD = width of region where intensity >= threshold
    pub fn measure_cd_horizontal(&self, y_db: i64, threshold: f32) -> i64 {
        if self.height == 0 || self.width == 0 {
            return 0;
        }

        let py = ((y_db - self.extent.min.y) / self.pixel_size) as usize;
        if py >= self.height {
            return 0;
        }

        let row_start = py * self.width;
        let mut first_above = None;
        let mut last_above = None;

        for x in 0..self.width {
            if self.pixels[row_start + x] >= threshold {
                if first_above.is_none() {
                    first_above = Some(x);
                }
                last_above = Some(x);
            }
        }

        match (first_above, last_above) {
            (Some(first), Some(last)) => ((last - first + 1) as i64) * self.pixel_size,
            _ => 0,
        }
    }
}

/// Rasterize polygons into a binary mask
///
/// Each pixel is 0 (dark) or 255 (bright) based on whether
/// the pixel center is inside any polygon.
pub fn rasterize_polygons(
    polygons: &[DbPolygon],
    extent: &DbBBox,
    pixel_size: i64,
    width: usize,
    height: usize,
) -> Vec<u8> {
    let mut mask = vec![0u8; width * height];

    for poly in polygons {
        // Quick rejection: polygon bbox doesn't overlap extent
        let poly_bbox = poly.bbox();
        if !poly_bbox.intersects(extent) {
            continue;
        }

        // Compute pixel range for this polygon
        let px_min = ((poly_bbox.min.x - extent.min.x) / pixel_size).max(0) as usize;
        let px_max = (((poly_bbox.max.x - extent.min.x) / pixel_size) + 1).min(width as i64) as usize;
        let py_min = ((poly_bbox.min.y - extent.min.y) / pixel_size).max(0) as usize;
        let py_max = (((poly_bbox.max.y - extent.min.y) / pixel_size) + 1).min(height as i64) as usize;

        for py in py_min..py_max {
            for px in px_min..px_max {
                if mask[py * width + px] == 255 {
                    continue; // Already filled by another polygon
                }

                // Pixel center in database coordinates
                let center = DbCoord::new(
                    extent.min.x + px as i64 * pixel_size + pixel_size / 2,
                    extent.min.y + py as i64 * pixel_size + pixel_size / 2,
                );

                if poly.contains_point(center) {
                    mask[py * width + px] = 255;
                }
            }
        }
    }

    mask
}

/// Rasterize a single polygon using scanline fill (faster for rectilinear)
pub fn rasterize_polygon_scanline(
    poly: &DbPolygon,
    extent: &DbBBox,
    pixel_size: i64,
    width: usize,
    height: usize,
) -> Vec<u8> {
    let mut mask = vec![0u8; width * height];

    if !poly.is_rectilinear() {
        // Fall back to point-in-polygon for non-rectilinear
        let poly_bbox = poly.bbox();
        let px_min = ((poly_bbox.min.x - extent.min.x) / pixel_size).max(0) as usize;
        let px_max = (((poly_bbox.max.x - extent.min.x) / pixel_size) + 1).min(width as i64) as usize;
        let py_min = ((poly_bbox.min.y - extent.min.y) / pixel_size).max(0) as usize;
        let py_max = (((poly_bbox.max.y - extent.min.y) / pixel_size) + 1).min(height as i64) as usize;

        for py in py_min..py_max {
            let y_db = extent.min.y + py as i64 * pixel_size + pixel_size / 2;
            for px in px_min..px_max {
                let x_db = extent.min.x + px as i64 * pixel_size + pixel_size / 2;
                if poly.contains_point(DbCoord::new(x_db, y_db)) {
                    mask[py * width + px] = 255;
                }
            }
        }
        return mask;
    }

    // Scanline fill for rectilinear polygons
    let verts = poly.vertices();
    let n = verts.len();

    for py in 0..height {
        let y_db = extent.min.y + py as i64 * pixel_size + pixel_size / 2;

        // Find x-crossings at this y
        let mut crossings: Vec<i64> = Vec::new();

        for i in 0..n {
            let j = (i + 1) % n;
            let (y1, y2) = (verts[i].y, verts[j].y);

            if (y1 <= y_db && y_db < y2) || (y2 <= y_db && y_db < y1) {
                let x = if y1 == y2 {
                    verts[i].x
                } else {
                    verts[i].x + (verts[j].x - verts[i].x) * (y_db - y1) / (y2 - y1)
                };
                crossings.push(x);
            }
        }

        crossings.sort();

        // Fill between pairs of crossings using contains_point convention:
        // A pixel is filled if its center falls within the fill region
        // We use pixel centers to match the point-in-polygon rasterizer exactly
        for chunk in crossings.chunks(2) {
            if chunk.len() == 2 {
                let x_lo = chunk[0];
                let x_hi = chunk[1];
                // Narrow the pixel search range
                let px_lo = ((x_lo - extent.min.x) / pixel_size).max(0) as usize;
                let px_hi = (((x_hi - extent.min.x) + pixel_size - 1) / pixel_size)
                    .min(width as i64) as usize;
                for px in px_lo..px_hi {
                    let center_x = extent.min.x + px as i64 * pixel_size + pixel_size / 2;
                    // Match point-in-polygon: the center must be strictly within
                    // the polygon region. The crossings define where winding changes.
                    // We use the same contains_point check implicitly: center_x must
                    // be between the entry and exit crossings.
                    if center_x >= x_lo && center_x < x_hi {
                        mask[py * width + px] = 255;
                    }
                }
            }
        }
    }

    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rasterize_rectangle() {
        // H₀ verification: Rasterization correctly converts polygons to pixels

        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let extent = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let pixel_size = 10;
        let width = 10;
        let height = 10;

        let mask = rasterize_polygons(&[poly], &extent, pixel_size, width, height);

        // All pixels should be filled (pixel centers at 5, 15, 25, ..., 95)
        let filled_count = mask.iter().filter(|&&v| v == 255).count();
        assert_eq!(filled_count, 100, "All 10x10 pixels should be filled");
    }

    #[test]
    fn test_rasterize_partial() {
        // Polygon covers only part of the extent
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(50, 50));
        let extent = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let pixel_size = 10;

        let mask = rasterize_polygons(&[poly], &extent, pixel_size, 10, 10);

        // Pixels with centers (5,5) through (45,45) should be filled
        let filled_count = mask.iter().filter(|&&v| v == 255).count();
        assert_eq!(filled_count, 25, "5x5 pixel region should be filled");
    }

    #[test]
    fn test_aerial_image_uniform() {
        // Uniform mask should produce ~1.0 intensity in center
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000));
        let extent = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));
        let kernel = PsfKernel::new(
            crate::semiconductor::psf_kernel::PsfParams::default(),
            10.0,
            11,
        );

        let aerial = AerialImage::compute(&[poly], &extent, 10, &kernel);

        // Center should be ~1.0
        let center_val = aerial.sample(DbCoord::new(500, 500)).unwrap();
        assert!(center_val > 0.9, "Center of uniform mask should be ~1.0, got {}", center_val);
    }

    #[test]
    fn test_aerial_image_empty() {
        // No polygons should produce zero intensity
        let extent = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let kernel = PsfKernel::new(
            crate::semiconductor::psf_kernel::PsfParams::default(),
            10.0,
            11,
        );

        let aerial = AerialImage::compute(&[], &extent, 10, &kernel);

        let val = aerial.sample(DbCoord::new(50, 50)).unwrap();
        assert!(val < 0.01, "Empty mask should have ~0 intensity, got {}", val);
    }

    #[test]
    fn test_aerial_image_edge_blur() {
        // Edge of polygon should have ~0.5 intensity
        let poly = DbPolygon::rect(DbCoord::new(500, 0), DbCoord::new(1000, 1000));
        let extent = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));
        let kernel = PsfKernel::new(
            crate::semiconductor::psf_kernel::PsfParams::default(),
            10.0,
            11,
        );

        let aerial = AerialImage::compute(&[poly], &extent, 10, &kernel);

        // At the edge (x=500), intensity should be ~0.5
        let edge_val = aerial.sample(DbCoord::new(500, 500)).unwrap();
        assert!(
            (edge_val - 0.5).abs() < 0.15,
            "Edge should have ~0.5 intensity, got {}",
            edge_val
        );

        // Far inside should be ~1.0
        let inside_val = aerial.sample(DbCoord::new(800, 500)).unwrap();
        assert!(inside_val > 0.9, "Far inside should be ~1.0, got {}", inside_val);

        // Far outside should be ~0.0
        let outside_val = aerial.sample(DbCoord::new(200, 500)).unwrap();
        assert!(outside_val < 0.1, "Far outside should be ~0.0, got {}", outside_val);
    }

    #[test]
    fn test_measure_cd() {
        // Create a polygon and measure its printed CD
        let poly = DbPolygon::rect(DbCoord::new(400, 0), DbCoord::new(600, 1000));
        let extent = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));
        let kernel = PsfKernel::new(
            crate::semiconductor::psf_kernel::PsfParams::default(),
            10.0,
            11,
        );

        let aerial = AerialImage::compute(&[poly], &extent, 10, &kernel);

        // Drawn CD = 200nm. Printed CD should be somewhat close
        let printed_cd = aerial.measure_cd_horizontal(500, 0.3);

        // Printed CD should be within 50nm of drawn CD for this test case
        assert!(
            (printed_cd - 200).abs() < 50,
            "Printed CD should be near 200nm, got {}",
            printed_cd
        );
    }

    #[test]
    fn test_scanline_rasterize_matches() {
        // Scanline rasterization should match point-in-polygon for rectilinear
        let poly = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(100, 0),
            DbCoord::new(100, 50),
            DbCoord::new(50, 50),
            DbCoord::new(50, 100),
            DbCoord::new(0, 100),
        ]);

        let extent = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let pixel_size = 10;
        let width = 10;
        let height = 10;

        let mask_pip = rasterize_polygons(&[poly.clone()], &extent, pixel_size, width, height);
        let mask_scan = rasterize_polygon_scanline(&poly, &extent, pixel_size, width, height);

        assert_eq!(mask_pip, mask_scan, "Scanline should match point-in-polygon");
    }
}
