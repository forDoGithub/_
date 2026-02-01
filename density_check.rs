// Density Check
// SEED F2: DensityCheck - metal density and fill coverage analysis
//
// H₀: DensityCheck correctly computes pattern density within windows
//
// Semiconductor foundries require metal density to fall within a specified
// range (typically 20%-80%) in every window of a given size. Too-sparse
// metal causes dishing during CMP; too-dense metal causes over-polishing.
//
// Strategy:
// 1. Divide layout into density windows (typically 50μm × 50μm)
// 2. For each window, compute area of metal / window area
// 3. Flag windows outside the allowed density range
//
// This is a critical manufacturing check that runs after DRC.

use std::collections::HashMap;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;

/// Configuration for density checking
#[derive(Clone, Debug)]
pub struct DensityConfig {
    /// Window size in database units (e.g., 50000 for 50μm at 1nm resolution)
    pub window_size: i64,
    /// Step size for sliding window (typically same as window_size for tiling,
    /// or half for overlapping windows)
    pub step_size: i64,
    /// Minimum allowed density (e.g., 0.20 for 20%)
    pub min_density: f64,
    /// Maximum allowed density (e.g., 0.80 for 80%)
    pub max_density: f64,
}

impl Default for DensityConfig {
    fn default() -> Self {
        Self {
            window_size: 50000,
            step_size: 50000,
            min_density: 0.20,
            max_density: 0.80,
        }
    }
}

/// A density window with its computed result
#[derive(Clone, Debug)]
pub struct DensityWindow {
    /// Window bounding box
    pub bbox: DbBBox,
    /// Window column index
    pub col: i32,
    /// Window row index
    pub row: i32,
    /// Computed metal area within the window (in db_unit²)
    pub metal_area: i128,
    /// Window area (in db_unit²)
    pub window_area: i128,
    /// Density ratio (metal_area / window_area)
    pub density: f64,
    /// Whether density is within allowed range
    pub in_range: bool,
}

/// A density violation
#[derive(Clone, Debug)]
pub struct DensityViolation {
    /// Window where violation occurs
    pub window: DensityWindow,
    /// Layer being checked
    pub layer: LayerId,
    /// Whether this is an underdensity or overdensity
    pub violation_type: DensityViolationType,
}

/// Type of density violation
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DensityViolationType {
    /// Below minimum density
    UnderDensity,
    /// Above maximum density
    OverDensity,
}

/// Result of density checking for a layer
#[derive(Clone, Debug)]
pub struct DensityResult {
    /// Layer that was checked
    pub layer: LayerId,
    /// All density windows
    pub windows: Vec<DensityWindow>,
    /// Windows with violations
    pub violations: Vec<DensityViolation>,
    /// Overall density across the entire region
    pub overall_density: f64,
    /// Min/max density across all windows
    pub min_window_density: f64,
    pub max_window_density: f64,
}

/// Compute density for a layer within a region
pub fn check_density(
    polygons: &[DbPolygon],
    layer: LayerId,
    region: &DbBBox,
    config: &DensityConfig,
) -> DensityResult {
    let mut windows = Vec::new();
    let mut violations = Vec::new();
    let mut total_metal_area: i128 = 0;
    let mut total_window_area: i128 = 0;
    let mut min_density = f64::MAX;
    let mut max_density = f64::MIN;

    // Precompute polygon bboxes for quick rejection
    let poly_bboxes: Vec<DbBBox> = polygons.iter().map(|p| p.bbox()).collect();

    // Iterate over density windows
    let mut col = 0i32;
    let mut x = region.min.x;
    while x < region.max.x {
        let mut row = 0i32;
        let mut y = region.min.y;
        while y < region.max.y {
            let win_bbox = DbBBox::new(
                DbCoord::new(x, y),
                DbCoord::new(
                    (x + config.window_size).min(region.max.x),
                    (y + config.window_size).min(region.max.y),
                ),
            );

            let window_area = win_bbox.area();
            if window_area <= 0 {
                y += config.step_size;
                row += 1;
                continue;
            }

            // Compute metal area in this window
            let mut metal_area: i128 = 0;
            for (i, poly) in polygons.iter().enumerate() {
                if !poly_bboxes[i].intersects(&win_bbox) {
                    continue;
                }
                metal_area += clipped_area(poly, &win_bbox);
            }

            // Clamp metal area to window area (overlapping polygons could exceed)
            metal_area = metal_area.min(window_area);

            let density = if window_area > 0 {
                metal_area as f64 / window_area as f64
            } else {
                0.0
            };

            let in_range = density >= config.min_density && density <= config.max_density;

            let window = DensityWindow {
                bbox: win_bbox,
                col,
                row,
                metal_area,
                window_area,
                density,
                in_range,
            };

            if !in_range {
                let vtype = if density < config.min_density {
                    DensityViolationType::UnderDensity
                } else {
                    DensityViolationType::OverDensity
                };
                violations.push(DensityViolation {
                    window: window.clone(),
                    layer,
                    violation_type: vtype,
                });
            }

            if density < min_density { min_density = density; }
            if density > max_density { max_density = density; }

            total_metal_area += metal_area;
            total_window_area += window_area;
            windows.push(window);

            y += config.step_size;
            row += 1;
        }
        x += config.step_size;
        col += 1;
    }

    let overall_density = if total_window_area > 0 {
        total_metal_area as f64 / total_window_area as f64
    } else {
        0.0
    };

    if min_density == f64::MAX { min_density = 0.0; }
    if max_density == f64::MIN { max_density = 0.0; }

    DensityResult {
        layer,
        windows,
        violations,
        overall_density,
        min_window_density: min_density,
        max_window_density: max_density,
    }
}

/// Compute the area of a polygon clipped to a rectangle.
/// For rectilinear polygons, this uses the bbox intersection as a conservative
/// estimate. For exact results on arbitrary polygons, a full clip would be needed.
fn clipped_area(poly: &DbPolygon, clip_rect: &DbBBox) -> i128 {
    let poly_bbox = poly.bbox();

    // If polygon is entirely within clip rect, use polygon's own area
    if clip_rect.contains_bbox(&poly_bbox) {
        return poly.area().unsigned_abs() as i128;
    }

    // If polygon bbox doesn't intersect clip rect, zero area
    if !poly_bbox.intersects(clip_rect) {
        return 0;
    }

    // For rectilinear polygons, compute exact intersection of bbox
    // This is conservative (may overcount for non-rectangular shapes)
    // but correct for the common case of rectangular metal fills.
    let intersect = poly_bbox.intersection(clip_rect);
    let intersect_area = intersect.area();
    let poly_area = poly.area().unsigned_abs() as i128;
    let poly_bbox_area = poly_bbox.area();

    if poly_bbox_area <= 0 {
        return 0;
    }

    // Scale polygon area by the fraction of its bbox that's within the clip rect
    // This is an approximation; exact would require Sutherland-Hodgman clip
    let ratio = intersect_area as f64 / poly_bbox_area as f64;
    (poly_area as f64 * ratio) as i128
}

/// Generate fill polygons to bring density within range
pub fn generate_fill(
    existing_polygons: &[DbPolygon],
    region: &DbBBox,
    target_density: f64,
    fill_size: i64,
    fill_spacing: i64,
) -> Vec<DbPolygon> {
    let mut fills = Vec::new();
    let pitch = fill_size + fill_spacing;

    // Generate a grid of fill squares, skipping where existing metal is
    let mut x = region.min.x;
    while x + fill_size <= region.max.x {
        let mut y = region.min.y;
        while y + fill_size <= region.max.y {
            let fill_bbox = DbBBox::new(
                DbCoord::new(x, y),
                DbCoord::new(x + fill_size, y + fill_size),
            );

            // Check if this fill would overlap existing geometry
            let overlaps = existing_polygons.iter().any(|p| p.bbox().intersects(&fill_bbox));

            if !overlaps {
                fills.push(DbPolygon::rect(
                    DbCoord::new(x, y),
                    DbCoord::new(x + fill_size, y + fill_size),
                ));
            }

            y += pitch;
        }
        x += pitch;
    }

    // Trim fills to approximate target density
    let region_area = region.area() as f64;
    let existing_area: f64 = existing_polygons.iter()
        .map(|p| p.area().unsigned_abs() as f64)
        .sum();
    let current_density = existing_area / region_area;

    if current_density >= target_density {
        return Vec::new(); // Already at or above target
    }

    let needed_area = (target_density - current_density) * region_area;
    let fill_unit_area = (fill_size * fill_size) as f64;
    let fills_needed = (needed_area / fill_unit_area).ceil() as usize;

    fills.truncate(fills_needed);
    fills
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_density_full_coverage() {
        // H₀ verification: 100% coverage → density = 1.0

        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000));
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let config = DensityConfig {
            window_size: 1000,
            step_size: 1000,
            min_density: 0.20,
            max_density: 0.80,
        };

        let result = check_density(&[poly], LayerId::new(1, 0), &region, &config);

        assert_eq!(result.windows.len(), 1);
        assert!(
            (result.windows[0].density - 1.0).abs() < 0.01,
            "Full coverage should have ~100% density, got {}",
            result.windows[0].density
        );
    }

    #[test]
    fn test_density_half_coverage() {
        // 50% coverage
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(500, 1000));
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let config = DensityConfig {
            window_size: 1000,
            step_size: 1000,
            min_density: 0.20,
            max_density: 0.80,
        };

        let result = check_density(&[poly], LayerId::new(1, 0), &region, &config);

        assert_eq!(result.windows.len(), 1);
        assert!(
            (result.windows[0].density - 0.5).abs() < 0.01,
            "Half coverage should have ~50% density, got {}",
            result.windows[0].density
        );
        assert!(result.windows[0].in_range);
    }

    #[test]
    fn test_density_violation_under() {
        // 5% coverage → underdensity
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(50, 1000));
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let config = DensityConfig {
            window_size: 1000,
            step_size: 1000,
            min_density: 0.20,
            max_density: 0.80,
        };

        let result = check_density(&[poly], LayerId::new(1, 0), &region, &config);

        assert_eq!(result.violations.len(), 1);
        assert_eq!(result.violations[0].violation_type, DensityViolationType::UnderDensity);
    }

    #[test]
    fn test_density_violation_over() {
        // 90% coverage → overdensity
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(900, 1000));
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let config = DensityConfig {
            window_size: 1000,
            step_size: 1000,
            min_density: 0.20,
            max_density: 0.80,
        };

        let result = check_density(&[poly], LayerId::new(1, 0), &region, &config);

        assert_eq!(result.violations.len(), 1);
        assert_eq!(result.violations[0].violation_type, DensityViolationType::OverDensity);
    }

    #[test]
    fn test_multiple_windows() {
        // Region large enough for 4 windows (2x2)
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(500, 1000));
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let config = DensityConfig {
            window_size: 500,
            step_size: 500,
            min_density: 0.0,
            max_density: 1.0,
        };

        let result = check_density(&[poly], LayerId::new(1, 0), &region, &config);
        assert_eq!(result.windows.len(), 4, "Should have 2x2 = 4 windows");

        // Left column should be ~100%, right column should be ~0%
        let left_windows: Vec<&DensityWindow> = result.windows.iter()
            .filter(|w| w.bbox.min.x == 0)
            .collect();
        let right_windows: Vec<&DensityWindow> = result.windows.iter()
            .filter(|w| w.bbox.min.x == 500)
            .collect();

        for w in &left_windows {
            assert!(w.density > 0.9, "Left windows should be nearly full, got {}", w.density);
        }
        for w in &right_windows {
            assert!(w.density < 0.1, "Right windows should be nearly empty, got {}", w.density);
        }
    }

    #[test]
    fn test_empty_region() {
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let config = DensityConfig {
            window_size: 1000,
            step_size: 1000,
            min_density: 0.20,
            max_density: 0.80,
        };

        let result = check_density(&[], LayerId::new(1, 0), &region, &config);

        assert_eq!(result.windows.len(), 1);
        assert!((result.windows[0].density).abs() < 0.001);
    }

    #[test]
    fn test_generate_fill() {
        let existing = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        ];
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let fills = generate_fill(&existing, &region, 0.30, 50, 50);

        // Should generate some fill squares
        assert!(!fills.is_empty(), "Should generate fill polygons");

        // No fill should overlap existing geometry
        for fill in &fills {
            assert!(
                !fill.bbox().intersects(&existing[0].bbox()),
                "Fill should not overlap existing metal"
            );
        }
    }

    #[test]
    fn test_overall_density() {
        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(200, 500)),
            DbPolygon::rect(DbCoord::new(600, 0), DbCoord::new(800, 500)),
        ];
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(1000, 500));

        let config = DensityConfig {
            window_size: 1000,
            step_size: 1000,
            min_density: 0.0,
            max_density: 1.0,
        };

        let result = check_density(&polys, LayerId::new(1, 0), &region, &config);

        // Two 200x500 rectangles in a 1000x500 region = 200000 / 500000 = 40%
        assert!(
            (result.overall_density - 0.40).abs() < 0.05,
            "Overall density should be ~40%, got {}",
            result.overall_density
        );
    }
}
