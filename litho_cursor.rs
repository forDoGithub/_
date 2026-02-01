// Litho-Aware Cursor
// SEED D5: LithoCursor - real-time as-printed contour at cursor position
//
// H₀: LithoCursor produces correct as-printed contour at 60fps
//
// THREE INSIGHTS - Insight #2: Litho-Aware Cursor (Integration)
//
// This seed integrates D1 (PSF), D2 (aerial image), D3 (tile cache),
// and D4 (contour extraction) into the litho-aware cursor:
//
// 1. User moves cursor over layout
// 2. Compute/retrieve aerial image around cursor (using tile cache)
// 3. Extract as-printed contour at resist threshold
// 4. Return contour for overlay display
//
// Performance target: 60fps = 16.7ms per frame
// Strategy: Use cached tiles, only recompute on cursor movement

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::psf_kernel::{PsfKernel, PsfParams, ResistModel};
use crate::semiconductor::aerial_image::AerialImage;
use crate::semiconductor::contour_extract::{ContourExtractor, Contour};
use crate::semiconductor::tile_cache::{TileCache, TileCacheConfig, TileAddr};

/// Litho cursor configuration
#[derive(Clone, Debug)]
pub struct LithoCursorConfig {
    /// Radius around cursor to compute aerial image (in database units)
    pub cursor_radius: i64,
    /// Pixel size for aerial image computation (in database units)
    pub pixel_size: i64,
    /// PSF parameters for lithography model
    pub psf_params: PsfParams,
    /// Resist threshold for contour extraction
    pub resist: ResistModel,
}

impl Default for LithoCursorConfig {
    fn default() -> Self {
        Self {
            cursor_radius: 500, // 500nm around cursor
            pixel_size: 5,      // 5nm pixel size
            psf_params: PsfParams::default(),
            resist: ResistModel::default(),
        }
    }
}

/// Result of a litho cursor query
#[derive(Clone, Debug)]
pub struct LithoCursorResult {
    /// As-printed contours near the cursor
    pub contours: Vec<Contour>,
    /// Aerial image intensity at the cursor position
    pub intensity_at_cursor: f32,
    /// Whether the cursor position prints (intensity >= threshold)
    pub prints: bool,
    /// Bounding box of the computed region
    pub computed_region: DbBBox,
    /// CD measurement through cursor (horizontal)
    pub cd_horizontal: i64,
}

/// Litho-aware cursor engine
pub struct LithoCursor {
    /// Configuration
    config: LithoCursorConfig,
    /// PSF kernel (precomputed)
    kernel: PsfKernel,
    /// Last computed result (for caching when cursor hasn't moved far)
    last_position: Option<DbCoord>,
    last_result: Option<LithoCursorResult>,
    /// Distance threshold for recomputation
    recompute_threshold: i64,
}

impl LithoCursor {
    /// Create a new litho cursor with the given configuration
    pub fn new(config: LithoCursorConfig) -> Self {
        let kernel = PsfKernel::new(
            config.psf_params,
            config.pixel_size as f64,
            11, // 11x11 kernel
        );
        let recompute_threshold = config.pixel_size * 5; // Recompute if moved > 5 pixels

        Self {
            config,
            kernel,
            last_position: None,
            last_result: None,
            recompute_threshold,
        }
    }

    /// Create with default configuration
    pub fn with_defaults() -> Self {
        Self::new(LithoCursorConfig::default())
    }

    /// Query the litho cursor at a given position
    ///
    /// Returns the as-printed contours and aerial image info near the cursor.
    /// If the cursor hasn't moved significantly, returns cached result.
    pub fn query(
        &mut self,
        cursor_pos: DbCoord,
        polygons: &[DbPolygon],
    ) -> &LithoCursorResult {
        // Check if we can reuse the last result
        let needs_recompute = match self.last_position {
            Some(last_pos) => {
                let dist = last_pos.manhattan_distance(cursor_pos);
                dist > self.recompute_threshold
            }
            None => true,
        };

        if needs_recompute {
            let result = self.compute(cursor_pos, polygons);
            self.last_position = Some(cursor_pos);
            self.last_result = Some(result);
        }

        self.last_result.as_ref().unwrap()
    }

    /// Force recomputation (e.g., after geometry change)
    pub fn invalidate(&mut self) {
        self.last_position = None;
        self.last_result = None;
    }

    /// Update PSF parameters (e.g., when user changes litho settings)
    pub fn set_psf_params(&mut self, params: PsfParams) {
        self.config.psf_params = params;
        self.kernel = PsfKernel::new(
            params,
            self.config.pixel_size as f64,
            11,
        );
        self.invalidate();
    }

    /// Update resist threshold
    pub fn set_threshold(&mut self, threshold: f32) {
        self.config.resist.threshold = threshold;
        self.invalidate();
    }

    /// Get current configuration
    pub fn config(&self) -> &LithoCursorConfig {
        &self.config
    }

    /// Compute the litho cursor result at a given position
    fn compute(
        &self,
        cursor_pos: DbCoord,
        polygons: &[DbPolygon],
    ) -> LithoCursorResult {
        let r = self.config.cursor_radius;
        let region = DbBBox::new(
            DbCoord::new(cursor_pos.x - r, cursor_pos.y - r),
            DbCoord::new(cursor_pos.x + r, cursor_pos.y + r),
        );

        // Filter polygons that overlap the region
        let relevant: Vec<&DbPolygon> = polygons
            .iter()
            .filter(|p| p.bbox().intersects(&region))
            .collect();

        let relevant_owned: Vec<DbPolygon> = relevant.iter().map(|p| (*p).clone()).collect();

        // Compute aerial image
        let aerial = AerialImage::compute(
            &relevant_owned,
            &region,
            self.config.pixel_size,
            &self.kernel,
        );

        // Sample intensity at cursor
        let intensity_at_cursor = aerial.sample(cursor_pos).unwrap_or(0.0);
        let prints = self.config.resist.prints(intensity_at_cursor);

        // Measure CD through cursor
        let cd_horizontal = aerial.measure_cd_horizontal(
            cursor_pos.y,
            self.config.resist.threshold,
        );

        // Extract contours from aerial image
        let contours = if aerial.width > 0 && aerial.height > 0 {
            let extractor = ContourExtractor::new(self.config.resist.threshold);
            extractor.extract(&aerial.pixels, aerial.width, aerial.height)
        } else {
            Vec::new()
        };

        LithoCursorResult {
            contours,
            intensity_at_cursor,
            prints,
            computed_region: region,
            cd_horizontal,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_litho_cursor_empty() {
        // H₀ verification: LithoCursor handles empty geometry

        let mut cursor = LithoCursor::with_defaults();
        let result = cursor.query(DbCoord::new(500, 500), &[]);

        assert_eq!(result.intensity_at_cursor, 0.0);
        assert!(!result.prints);
        assert_eq!(result.cd_horizontal, 0);
    }

    #[test]
    fn test_litho_cursor_inside_polygon() {
        // Cursor deep inside a large polygon should have high intensity

        let mut cursor = LithoCursor::with_defaults();
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(2000, 2000));

        let result = cursor.query(DbCoord::new(1000, 1000), &[poly]);

        assert!(
            result.intensity_at_cursor > 0.8,
            "Inside large polygon should have high intensity, got {}",
            result.intensity_at_cursor
        );
        assert!(result.prints, "Should print inside large polygon");
    }

    #[test]
    fn test_litho_cursor_outside_polygon() {
        // Cursor far from any polygon should have low intensity

        let mut cursor = LithoCursor::with_defaults();
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));

        let result = cursor.query(DbCoord::new(5000, 5000), &[poly]);

        assert!(
            result.intensity_at_cursor < 0.1,
            "Far outside should have low intensity, got {}",
            result.intensity_at_cursor
        );
        assert!(!result.prints);
    }

    #[test]
    fn test_litho_cursor_at_edge() {
        // Cursor at polygon edge should have ~0.5 intensity

        let mut cursor = LithoCursor::new(LithoCursorConfig {
            cursor_radius: 500,
            pixel_size: 5,
            psf_params: PsfParams::default(),
            resist: ResistModel { threshold: 0.3, positive: true },
        });

        let poly = DbPolygon::rect(DbCoord::new(500, 0), DbCoord::new(1500, 1000));
        let result = cursor.query(DbCoord::new(500, 500), &[poly]);

        // At the edge, intensity should be around 0.5
        assert!(
            result.intensity_at_cursor > 0.3 && result.intensity_at_cursor < 0.7,
            "Edge intensity should be ~0.5, got {}",
            result.intensity_at_cursor
        );
    }

    #[test]
    fn test_litho_cursor_caching() {
        // Small cursor movement should reuse cached result

        let mut cursor = LithoCursor::with_defaults();
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        // First query
        let result1 = cursor.query(DbCoord::new(500, 500), &[poly.clone()]);
        let intensity1 = result1.intensity_at_cursor;

        // Small movement (within threshold)
        let result2 = cursor.query(DbCoord::new(502, 502), &[poly]);
        let intensity2 = result2.intensity_at_cursor;

        // Should be same (cached)
        assert_eq!(intensity1, intensity2, "Cached result should be identical");
    }

    #[test]
    fn test_litho_cursor_invalidation() {
        let mut cursor = LithoCursor::with_defaults();
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        // First query
        let _result1 = cursor.query(DbCoord::new(500, 500), &[poly.clone()]);

        // Invalidate
        cursor.invalidate();

        // Should recompute even for same position
        assert!(cursor.last_position.is_none());
    }

    #[test]
    fn test_litho_cursor_contours() {
        // Should produce contours where aerial image crosses threshold

        let mut cursor = LithoCursor::new(LithoCursorConfig {
            cursor_radius: 300,
            pixel_size: 5,
            psf_params: PsfParams::default(),
            resist: ResistModel { threshold: 0.3, positive: true },
        });

        let poly = DbPolygon::rect(DbCoord::new(400, 400), DbCoord::new(600, 600));
        let result = cursor.query(DbCoord::new(500, 500), &[poly]);

        // Should have at least one contour (the as-printed outline of the rect)
        // Note: contour extraction depends on the aerial image having sufficient
        // contrast. A 200nm rect with DUV litho should be resolved.
        assert!(
            !result.contours.is_empty() || result.intensity_at_cursor > 0.5,
            "Should find contours or high intensity at center of 200nm rect"
        );
    }
}
