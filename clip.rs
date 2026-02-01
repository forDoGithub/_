// Polygon Clipping Operations
// SEED B3: Clip - clip polygons to rectangular regions
//
// H₀: Clipping produces correct geometry within clipping boundary
//
// Polygon clipping is fundamental to semiconductor layout viewing:
// - Tile-based rendering: clip to viewport for display
// - Hierarchical DRC: clip to region of interest
// - Data extraction: clip to die boundary or window
// - Memory management: only process geometry within view
//
// Algorithm: Sutherland-Hodgman for polygon-to-rectangle clipping
// For axis-aligned rectangles, 4 passes (one per edge):
//   1. Clip against left   (x >= clip.min.x)
//   2. Clip against right  (x <= clip.max.x)
//   3. Clip against bottom (y >= clip.min.y)
//   4. Clip against top    (y <= clip.max.y)
//
// Each pass outputs vertices that satisfy the half-plane constraint,
// inserting intersection points where edges cross the clip boundary.

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;

/// Clip a polygon to a rectangular region
///
/// Returns the clipped polygon, or empty vec if polygon is entirely outside.
/// If polygon is entirely inside, returns it unchanged.
pub fn clip_polygon_to_rect(polygon: &DbPolygon, clip_rect: &DbBBox) -> Vec<DbPolygon> {
    let verts = polygon.vertices();
    if verts.len() < 3 {
        return Vec::new();
    }

    // Quick rejection: bbox doesn't intersect clip rect
    let poly_bbox = polygon.bbox();
    if !poly_bbox.intersects(clip_rect) {
        return Vec::new();
    }

    // Quick acceptance: polygon entirely inside clip rect
    if clip_rect.contains_bbox(&poly_bbox) {
        return vec![polygon.clone()];
    }

    // Sutherland-Hodgman: clip against each edge of the rectangle
    let mut current: Vec<DbCoord> = verts.to_vec();

    // Clip against left edge (x >= clip.min.x)
    current = clip_against_edge(&current, ClipEdge::Left(clip_rect.min.x));
    if current.len() < 3 {
        return Vec::new();
    }

    // Clip against right edge (x <= clip.max.x)
    current = clip_against_edge(&current, ClipEdge::Right(clip_rect.max.x));
    if current.len() < 3 {
        return Vec::new();
    }

    // Clip against bottom edge (y >= clip.min.y)
    current = clip_against_edge(&current, ClipEdge::Bottom(clip_rect.min.y));
    if current.len() < 3 {
        return Vec::new();
    }

    // Clip against top edge (y <= clip.max.y)
    current = clip_against_edge(&current, ClipEdge::Top(clip_rect.max.y));
    if current.len() < 3 {
        return Vec::new();
    }

    // Remove duplicate consecutive vertices
    current.dedup();
    if current.len() >= 3 && current.first() == current.last() {
        current.pop();
    }

    if current.len() < 3 {
        return Vec::new();
    }

    vec![DbPolygon::new(current)]
}

/// Clip multiple polygons to a rectangular region
pub fn clip_polygons_to_rect(polygons: &[DbPolygon], clip_rect: &DbBBox) -> Vec<DbPolygon> {
    let mut result = Vec::new();
    for poly in polygons {
        result.extend(clip_polygon_to_rect(poly, clip_rect));
    }
    result
}

/// Clip edge enumeration for Sutherland-Hodgman
#[derive(Clone, Copy, Debug)]
enum ClipEdge {
    Left(i64),   // x >= threshold
    Right(i64),  // x <= threshold
    Bottom(i64), // y >= threshold
    Top(i64),    // y <= threshold
}

impl ClipEdge {
    /// Check if point is inside (on the accepted side of) this clip edge
    fn is_inside(&self, p: DbCoord) -> bool {
        match *self {
            ClipEdge::Left(x)   => p.x >= x,
            ClipEdge::Right(x)  => p.x <= x,
            ClipEdge::Bottom(y) => p.y >= y,
            ClipEdge::Top(y)    => p.y <= y,
        }
    }

    /// Compute intersection of edge (p1 -> p2) with this clip boundary
    /// Uses exact integer arithmetic where possible
    fn intersect(&self, p1: DbCoord, p2: DbCoord) -> DbCoord {
        match *self {
            ClipEdge::Left(x) | ClipEdge::Right(x) => {
                // Vertical clip line at x
                // Parametric: t = (x - p1.x) / (p2.x - p1.x)
                // y = p1.y + t * (p2.y - p1.y)
                let dx = p2.x - p1.x;
                if dx == 0 {
                    // Edge is parallel to clip line - return p1
                    return DbCoord::new(x, p1.y);
                }
                // Use i128 to avoid overflow in intermediate multiplication
                let dy = (p2.y - p1.y) as i128;
                let t_num = (x - p1.x) as i128;
                let y = p1.y + (dy * t_num / dx as i128) as i64;
                DbCoord::new(x, y)
            }
            ClipEdge::Bottom(y) | ClipEdge::Top(y) => {
                // Horizontal clip line at y
                let dy = p2.y - p1.y;
                if dy == 0 {
                    return DbCoord::new(p1.x, y);
                }
                let dx = (p2.x - p1.x) as i128;
                let t_num = (y - p1.y) as i128;
                let x_val = p1.x + (dx * t_num / dy as i128) as i64;
                DbCoord::new(x_val, y)
            }
        }
    }
}

/// Clip polygon vertices against a single clip edge (Sutherland-Hodgman single pass)
fn clip_against_edge(vertices: &[DbCoord], edge: ClipEdge) -> Vec<DbCoord> {
    if vertices.is_empty() {
        return Vec::new();
    }

    let mut output = Vec::new();
    let n = vertices.len();

    for i in 0..n {
        let current = vertices[i];
        let next = vertices[(i + 1) % n];

        let current_inside = edge.is_inside(current);
        let next_inside = edge.is_inside(next);

        match (current_inside, next_inside) {
            (true, true) => {
                // Both inside: output next vertex
                output.push(next);
            }
            (true, false) => {
                // Going outside: output intersection
                output.push(edge.intersect(current, next));
            }
            (false, true) => {
                // Coming inside: output intersection, then next vertex
                output.push(edge.intersect(current, next));
                output.push(next);
            }
            (false, false) => {
                // Both outside: output nothing
            }
        }
    }

    output
}

/// Check if a polygon is entirely within a clipping rectangle
pub fn is_inside_rect(polygon: &DbPolygon, clip_rect: &DbBBox) -> bool {
    clip_rect.contains_bbox(&polygon.bbox())
}

/// Check if a polygon is entirely outside a clipping rectangle
pub fn is_outside_rect(polygon: &DbPolygon, clip_rect: &DbBBox) -> bool {
    !polygon.bbox().intersects(clip_rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clip_entirely_inside() {
        // H₀ verification: Polygon entirely inside clip rect is returned unchanged

        let poly = DbPolygon::rect(DbCoord::new(20, 20), DbCoord::new(80, 80));
        let clip = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));

        let result = clip_polygon_to_rect(&poly, &clip);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].area(), poly.area());
    }

    #[test]
    fn test_clip_entirely_outside() {
        // Polygon entirely outside clip rect returns empty

        let poly = DbPolygon::rect(DbCoord::new(200, 200), DbCoord::new(300, 300));
        let clip = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));

        let result = clip_polygon_to_rect(&poly, &clip);
        assert!(result.is_empty());
    }

    #[test]
    fn test_clip_partial_overlap() {
        // Rectangle partially overlapping clip region

        let poly = DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(150, 150));
        let clip = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));

        let result = clip_polygon_to_rect(&poly, &clip);
        assert_eq!(result.len(), 1);

        // Clipped area should be 50x50 = 2500
        assert_eq!(result[0].area(), 2500);

        // Verify the clipped polygon is within bounds
        let clipped_bbox = result[0].bbox();
        assert_eq!(clipped_bbox.min, DbCoord::new(50, 50));
        assert_eq!(clipped_bbox.max, DbCoord::new(100, 100));
    }

    #[test]
    fn test_clip_l_shape() {
        // L-shaped polygon clipped to smaller region

        let l_shape = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(100, 0),
            DbCoord::new(100, 50),
            DbCoord::new(50, 50),
            DbCoord::new(50, 100),
            DbCoord::new(0, 100),
        ]);

        // Clip to lower-right quadrant - should get the bottom-right rectangle
        let clip = DbBBox::new(DbCoord::new(50, 0), DbCoord::new(100, 50));
        let result = clip_polygon_to_rect(&l_shape, &clip);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].area(), 2500); // 50x50
    }

    #[test]
    fn test_clip_strip() {
        // Clip a wide polygon to a narrow vertical strip

        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 100));
        let clip = DbBBox::new(DbCoord::new(200, 0), DbCoord::new(300, 100));

        let result = clip_polygon_to_rect(&poly, &clip);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].area(), 10000); // 100x100
    }

    #[test]
    fn test_clip_preserves_winding() {
        // Clipped polygon should maintain CCW winding

        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(200, 200));
        let clip = DbBBox::new(DbCoord::new(50, 50), DbCoord::new(150, 150));

        let result = clip_polygon_to_rect(&poly, &clip);
        assert_eq!(result.len(), 1);

        use crate::semiconductor::polygon::Winding;
        assert_eq!(result[0].winding(), Winding::CounterClockwise);
    }

    #[test]
    fn test_clip_triangle() {
        // Non-rectilinear: clip a triangle

        let triangle = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(200, 0),
            DbCoord::new(100, 200),
        ]);

        let clip = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(200, 100));
        let result = clip_polygon_to_rect(&triangle, &clip);
        assert_eq!(result.len(), 1);

        // The clipped triangle should be a trapezoid
        // Bottom edge: (0,0) to (200,0) = 200 wide
        // Top edge at y=100: from x=50 to x=150 = 100 wide (linear interpolation)
        // Area of trapezoid = (200 + 100) * 100 / 2 = 15000
        assert_eq!(result[0].area(), 15000);
    }

    #[test]
    fn test_clip_multiple_polygons() {
        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(50, 50)),
            DbPolygon::rect(DbCoord::new(80, 80), DbCoord::new(120, 120)),
            DbPolygon::rect(DbCoord::new(200, 200), DbCoord::new(300, 300)),
        ];

        let clip = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let result = clip_polygons_to_rect(&polys, &clip);

        // First is entirely inside, second is partially inside, third is outside
        assert_eq!(result.len(), 2);

        let total_area: i128 = result.iter().map(|p| p.area()).sum();
        // First: 50*50 = 2500, Second clipped: 20*20 = 400
        assert_eq!(total_area, 2900);
    }
}
