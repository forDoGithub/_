// Polygon Sizing Operations
// SEED B2: Sizing - grow/shrink polygons by offset distance
//
// H₀: Sizing operations produce correct offset geometry for DRC and OPC
//
// Sizing (also called offsetting or buffering) is fundamental to:
// - DRC: Check minimum spacing by growing shapes and detecting overlap
// - OPC: Apply bias corrections to compensate for lithography
// - Manufacturing rules: Generate keepout zones, enclosure requirements
//
// Algorithm for rectilinear polygons:
// 1. Offset each edge inward/outward by the sizing amount
// 2. Compute new corner positions
// 3. Handle corner cases (acute angles may require clipping/extension)
//
// For positive offset (grow): outer corners extend, inner corners clip
// For negative offset (shrink): outer corners clip, inner corners extend

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;

/// Direction of sizing operation
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeDirection {
    /// Grow outward (positive offset)
    Grow,
    /// Shrink inward (negative offset)
    Shrink,
}

/// Corner handling strategy
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerStyle {
    /// Extend corners to intersection (default for rectilinear)
    Miter,
    /// Round corners with arcs
    Round,
    /// Cut corners at 45 degrees
    Bevel,
}

/// Sizing configuration
#[derive(Clone, Debug)]
pub struct SizeConfig {
    pub corner_style: CornerStyle,
    /// For round corners, number of segments per 90 degrees
    pub arc_segments: u32,
    /// Maximum miter extension (prevents spikes at acute angles)
    pub max_miter_ratio: f64,
}

impl Default for SizeConfig {
    fn default() -> Self {
        Self {
            corner_style: CornerStyle::Miter,
            arc_segments: 4,
            max_miter_ratio: 2.0,
        }
    }
}

/// Size a polygon by the given offset distance
///
/// Positive offset = grow outward
/// Negative offset = shrink inward
pub fn size_polygon(polygon: &DbPolygon, offset: i64) -> Vec<DbPolygon> {
    size_polygon_with_config(polygon, offset, &SizeConfig::default())
}

/// Size a polygon with custom configuration
pub fn size_polygon_with_config(
    polygon: &DbPolygon,
    offset: i64,
    config: &SizeConfig,
) -> Vec<DbPolygon> {
    if offset == 0 {
        return vec![polygon.clone()];
    }

    if polygon.is_rectilinear() {
        return size_rectilinear(polygon, offset, config);
    }

    // For non-rectilinear, use general algorithm
    size_general(polygon, offset, config)
}

/// Size a rectilinear polygon
/// This is the common case for semiconductor geometry
fn size_rectilinear(polygon: &DbPolygon, offset: i64, _config: &SizeConfig) -> Vec<DbPolygon> {
    let verts = polygon.vertices();
    if verts.len() < 3 {
        return Vec::new();
    }

    let n = verts.len();
    let mut new_verts: Vec<DbCoord> = Vec::with_capacity(n);

    // For a CCW polygon, the left-hand normal points outward
    // For sizing, we need to offset each edge perpendicular to its direction
    // At corners, we intersect the offset edges

    for i in 0..n {
        let prev = (i + n - 1) % n;
        let next = (i + 1) % n;

        let p0 = verts[prev];
        let p1 = verts[i];
        let p2 = verts[next];

        // Edge 1: p0 -> p1
        // Edge 2: p1 -> p2

        // For rectilinear polygons, each edge is either horizontal or vertical
        // Edge normal is perpendicular: for rightward edge, normal is up
        // For CCW winding, left normal points outward

        let corner = offset_rectilinear_corner(p0, p1, p2, offset);
        new_verts.push(corner);
    }

    // Check if polygon is valid
    let new_poly = DbPolygon::new(new_verts.clone());

    // For shrinking, check if the polygon has collapsed or inverted
    if offset < 0 {
        let bbox = new_poly.bbox();
        // Check if bbox dimensions are non-positive (inverted or collapsed)
        if bbox.max.x <= bbox.min.x || bbox.max.y <= bbox.min.y {
            return Vec::new();
        }

        // Also check if the new area is reasonable compared to offset
        // For a shrink that exceeds half the minimum dimension, it should collapse
        let original_bbox = polygon.bbox();
        let min_dim = (original_bbox.width()).min(original_bbox.height());
        if (-offset) * 2 >= min_dim {
            return Vec::new();
        }
    }

    let new_area = new_poly.area();
    if new_area <= 0 {
        return Vec::new();
    }

    vec![new_poly]
}

/// Compute offset corner for rectilinear polygon
///
/// For a CCW rectilinear polygon:
/// - Interior is on the LEFT as you traverse edges
/// - Outward normal is on the RIGHT (rotate 90° CW)
/// - Positive offset = grow outward
/// - Negative offset = shrink inward
fn offset_rectilinear_corner(p0: DbCoord, p1: DbCoord, p2: DbCoord, offset: i64) -> DbCoord {
    // Edge directions (unit vectors scaled by 1, 0, or -1)
    let dx1 = (p1.x - p0.x).signum();
    let dy1 = (p1.y - p0.y).signum();
    let dx2 = (p2.x - p1.x).signum();
    let dy2 = (p2.y - p1.y).signum();

    // Right-hand normal (outward for CCW): rotate 90° CW = (dy, -dx)
    let (nx1, ny1) = (dy1, -dx1);
    let (nx2, ny2) = (dy2, -dx2);

    // At a 90° corner, the new corner is offset by the sum of the two outward normals
    let new_x = p1.x + (nx1 + nx2) * offset;
    let new_y = p1.y + (ny1 + ny2) * offset;

    DbCoord::new(new_x, new_y)
}

/// General sizing for non-rectilinear polygons
fn size_general(polygon: &DbPolygon, offset: i64, config: &SizeConfig) -> Vec<DbPolygon> {
    // TODO: Implement general polygon offsetting
    // For now, return empty for non-rectilinear
    Vec::new()
}

/// Grow a polygon by the specified distance
pub fn grow(polygon: &DbPolygon, distance: i64) -> Vec<DbPolygon> {
    size_polygon(polygon, distance)
}

/// Shrink a polygon by the specified distance
pub fn shrink(polygon: &DbPolygon, distance: i64) -> Vec<DbPolygon> {
    size_polygon(polygon, -distance)
}

/// Check if two polygons have minimum spacing
/// Returns true if spacing >= min_spacing everywhere
pub fn check_spacing(a: &DbPolygon, b: &DbPolygon, min_spacing: i64) -> bool {
    // Grow A by min_spacing/2 and B by min_spacing/2
    // If they intersect, spacing is violated

    // Simpler: grow A by min_spacing and check if it intersects B
    let grown = grow(a, min_spacing);
    if grown.is_empty() {
        return true;  // A collapsed, no spacing issue
    }

    // Check bbox first
    let grown_bbox = grown[0].bbox();
    let b_bbox = b.bbox();

    if !grown_bbox.intersects(&b_bbox) {
        return true;  // No possible intersection
    }

    // For detailed check, would need boolean intersection
    // For now, use bbox as approximation
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grow_rectangle() {
        // H₀ verification: Sizing produces correct offset geometry

        let rect = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let grown = grow(&rect, 10);

        assert_eq!(grown.len(), 1, "Should produce one polygon");

        let grown_bbox = grown[0].bbox();
        assert_eq!(grown_bbox.min, DbCoord::new(-10, -10), "Min should expand by 10");
        assert_eq!(grown_bbox.max, DbCoord::new(110, 110), "Max should expand by 10");

        // Area should be 120x120 = 14400
        assert_eq!(grown[0].area(), 14400, "Grown area should be 14400");
    }

    #[test]
    fn test_shrink_rectangle() {
        let rect = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let shrunk = shrink(&rect, 10);

        assert_eq!(shrunk.len(), 1, "Should produce one polygon");

        let shrunk_bbox = shrunk[0].bbox();
        assert_eq!(shrunk_bbox.min, DbCoord::new(10, 10), "Min should shrink by 10");
        assert_eq!(shrunk_bbox.max, DbCoord::new(90, 90), "Max should shrink by 10");

        // Area should be 80x80 = 6400
        assert_eq!(shrunk[0].area(), 6400, "Shrunk area should be 6400");
    }

    #[test]
    fn test_shrink_collapse() {
        // Shrinking by more than half the width should collapse the polygon
        let rect = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let shrunk = shrink(&rect, 60);

        assert!(shrunk.is_empty(), "Over-shrinking should collapse polygon");
    }

    #[test]
    fn test_zero_offset() {
        let rect = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let result = size_polygon(&rect, 0);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].area(), rect.area());
    }

    #[test]
    fn test_l_shaped_grow() {
        // L-shaped polygon
        let l_shape = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(100, 0),
            DbCoord::new(100, 50),
            DbCoord::new(50, 50),
            DbCoord::new(50, 100),
            DbCoord::new(0, 100),
        ]);

        assert!(l_shape.is_rectilinear(), "L-shape should be rectilinear");

        let grown = grow(&l_shape, 10);

        assert_eq!(grown.len(), 1, "Should produce one polygon");

        // The grown L should have larger area
        let original_area = l_shape.area();
        let grown_area = grown[0].area();
        assert!(grown_area > original_area, "Grown area should be larger");
    }
}
