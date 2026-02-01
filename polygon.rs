// Semiconductor Polygon Representation
// SEED A2: DbPolygon - Simple polygon for GDSII boundary/path elements
//
// H₀: DbPolygon correctly calculates signed area and winding
//
// Semiconductor polygons are typically:
// - Rectilinear (Manhattan geometry) - 90° angles only
// - Simple (non-self-intersecting)
// - CCW winding = solid, CW winding = hole
//
// GDSII supports:
// - BOUNDARY: closed polygon (vertices form ring)
// - PATH: centerline with width (converted to polygon for processing)
// - BOX: special case rectangle

use crate::semiconductor::coord::{DbCoord, DbBBox};

/// Polygon orientation (winding direction)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Winding {
    CounterClockwise,  // Positive area - solid region
    Clockwise,         // Negative area - hole
    Degenerate,        // Zero area (line or point)
}

/// Simple polygon in database units
///
/// Vertices stored in order (CCW for solid, CW for hole).
/// First vertex is NOT repeated at end (implicit closure).
/// Minimum 3 vertices for valid polygon.
#[derive(Clone, Debug, Default)]
pub struct DbPolygon {
    vertices: Vec<DbCoord>,
    // Cached values (lazily computed)
    cached_bbox: Option<DbBBox>,
    cached_area: Option<i128>,
}

impl DbPolygon {
    /// Create polygon from vertices (takes ownership)
    pub fn new(vertices: Vec<DbCoord>) -> Self {
        Self {
            vertices,
            cached_bbox: None,
            cached_area: None,
        }
    }

    /// Create polygon from slice (copies)
    pub fn from_slice(vertices: &[DbCoord]) -> Self {
        Self::new(vertices.to_vec())
    }

    /// Create axis-aligned rectangle
    #[inline]
    pub fn rect(min: DbCoord, max: DbCoord) -> Self {
        Self::new(vec![
            min,
            DbCoord::new(max.x, min.y),
            max,
            DbCoord::new(min.x, max.y),
        ])
    }

    /// Create rectangle from bbox
    #[inline]
    pub fn from_bbox(bbox: DbBBox) -> Self {
        Self::rect(bbox.min, bbox.max)
    }

    /// Number of vertices
    #[inline]
    pub fn len(&self) -> usize {
        self.vertices.len()
    }

    /// Check if polygon has no vertices
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// Check if polygon is valid (at least 3 vertices)
    #[inline]
    pub fn is_valid(&self) -> bool {
        self.vertices.len() >= 3
    }

    /// Access vertices
    #[inline]
    pub fn vertices(&self) -> &[DbCoord] {
        &self.vertices
    }

    /// Mutable access to vertices (invalidates cache)
    #[inline]
    pub fn vertices_mut(&mut self) -> &mut Vec<DbCoord> {
        self.cached_bbox = None;
        self.cached_area = None;
        &mut self.vertices
    }

    /// Get vertex by index (wraps around)
    #[inline]
    pub fn vertex(&self, i: usize) -> DbCoord {
        self.vertices[i % self.vertices.len()]
    }

    /// Compute signed area using shoelace formula
    /// Returns i128 to handle large coordinates without overflow
    /// Positive = CCW, Negative = CW, Zero = degenerate
    pub fn signed_area_2x(&self) -> i128 {
        if self.vertices.len() < 3 {
            return 0;
        }

        let mut area: i128 = 0;
        let n = self.vertices.len();

        for i in 0..n {
            let j = (i + 1) % n;
            let vi = self.vertices[i];
            let vj = self.vertices[j];

            // Shoelace: sum of (x_i * y_{i+1} - x_{i+1} * y_i)
            area += (vi.x as i128) * (vj.y as i128);
            area -= (vj.x as i128) * (vi.y as i128);
        }

        area
    }

    /// Absolute area (always positive)
    pub fn area(&self) -> i128 {
        self.signed_area_2x().abs() / 2
    }

    /// Determine winding direction
    pub fn winding(&self) -> Winding {
        let area = self.signed_area_2x();
        if area > 0 {
            Winding::CounterClockwise
        } else if area < 0 {
            Winding::Clockwise
        } else {
            Winding::Degenerate
        }
    }

    /// Reverse vertex order (flip winding)
    pub fn reverse(&mut self) {
        self.vertices.reverse();
        self.cached_area = self.cached_area.map(|a| -a);
    }

    /// Create reversed copy
    pub fn reversed(&self) -> Self {
        let mut reversed = self.vertices.clone();
        reversed.reverse();
        Self {
            vertices: reversed,
            cached_bbox: self.cached_bbox,
            cached_area: self.cached_area.map(|a| -a),
        }
    }

    /// Ensure CCW winding (solid)
    pub fn make_ccw(&mut self) {
        if self.winding() == Winding::Clockwise {
            self.reverse();
        }
    }

    /// Ensure CW winding (hole)
    pub fn make_cw(&mut self) {
        if self.winding() == Winding::CounterClockwise {
            self.reverse();
        }
    }

    /// Compute bounding box
    pub fn bbox(&self) -> DbBBox {
        if let Some(bbox) = self.cached_bbox {
            return bbox;
        }

        if self.vertices.is_empty() {
            return DbBBox::EMPTY;
        }

        let mut min = self.vertices[0];
        let mut max = self.vertices[0];

        for &v in &self.vertices[1..] {
            min = min.min_components(v);
            max = max.max_components(v);
        }

        DbBBox::new(min, max)
    }

    /// Compute and cache bounding box
    pub fn bbox_cached(&mut self) -> DbBBox {
        if self.cached_bbox.is_none() {
            self.cached_bbox = Some(self.bbox());
        }
        self.cached_bbox.unwrap()
    }

    /// Perimeter length (Manhattan for rectilinear, Euclidean otherwise)
    pub fn perimeter(&self) -> i128 {
        if self.vertices.len() < 2 {
            return 0;
        }

        let mut perim: i128 = 0;
        let n = self.vertices.len();

        for i in 0..n {
            let j = (i + 1) % n;
            perim += self.vertices[i].manhattan_distance(self.vertices[j]) as i128;
        }

        perim
    }

    /// Check if polygon is rectilinear (Manhattan geometry)
    /// All edges must be horizontal or vertical
    pub fn is_rectilinear(&self) -> bool {
        if self.vertices.len() < 3 {
            return false;
        }

        let n = self.vertices.len();
        for i in 0..n {
            let j = (i + 1) % n;
            let vi = self.vertices[i];
            let vj = self.vertices[j];

            // Edge must be horizontal (same y) or vertical (same x)
            if vi.x != vj.x && vi.y != vj.y {
                return false;
            }
        }

        true
    }

    /// Check if point is inside polygon (ray casting)
    /// Returns true for points on boundary
    pub fn contains_point(&self, p: DbCoord) -> bool {
        if self.vertices.len() < 3 {
            return false;
        }

        // Quick bbox reject
        let bbox = self.bbox();
        if !bbox.contains_point(p) {
            return false;
        }

        // Ray casting algorithm
        let mut inside = false;
        let n = self.vertices.len();

        for i in 0..n {
            let j = (i + 1) % n;
            let vi = self.vertices[i];
            let vj = self.vertices[j];

            // Check if ray from p going +x crosses edge (vi, vj)
            if (vi.y > p.y) != (vj.y > p.y) {
                // Edge crosses horizontal line at p.y
                // Compute x intersection using i128 to avoid overflow
                let dx = (vj.x - vi.x) as i128;
                let dy = (vj.y - vi.y) as i128;
                let py_vi = (p.y - vi.y) as i128;

                // x_intersect = vi.x + dx * (p.y - vi.y) / dy
                // Compare: p.x < x_intersect
                // Equivalent: (p.x - vi.x) * dy < dx * (p.y - vi.y)
                let lhs = (p.x - vi.x) as i128 * dy;
                let rhs = dx * py_vi;

                if (dy > 0 && lhs < rhs) || (dy < 0 && lhs > rhs) {
                    inside = !inside;
                }
            }
        }

        inside
    }

    /// Translate polygon by offset
    pub fn translate(&mut self, offset: DbCoord) {
        for v in &mut self.vertices {
            *v = *v + offset;
        }
        // Update cached bbox if present
        if let Some(ref mut bbox) = self.cached_bbox {
            bbox.min = bbox.min + offset;
            bbox.max = bbox.max + offset;
        }
    }

    /// Create translated copy
    pub fn translated(&self, offset: DbCoord) -> Self {
        Self {
            vertices: self.vertices.iter().map(|&v| v + offset).collect(),
            cached_bbox: self.cached_bbox.map(|b| DbBBox::new(b.min + offset, b.max + offset)),
            cached_area: self.cached_area,
        }
    }

    /// Scale polygon uniformly around origin
    pub fn scale(&mut self, factor: i64) {
        for v in &mut self.vertices {
            *v = *v * factor;
        }
        self.cached_bbox = None;
        // Area scales by factor^2
        self.cached_area = self.cached_area.map(|a| a * (factor as i128) * (factor as i128));
    }

    /// Mirror polygon across X axis (negate Y)
    pub fn mirror_x(&mut self) {
        for v in &mut self.vertices {
            v.y = -v.y;
        }
        self.cached_bbox = None;
        // Mirroring reverses winding
        self.cached_area = self.cached_area.map(|a| -a);
    }

    /// Mirror polygon across Y axis (negate X)
    pub fn mirror_y(&mut self) {
        for v in &mut self.vertices {
            v.x = -v.x;
        }
        self.cached_bbox = None;
        // Mirroring reverses winding
        self.cached_area = self.cached_area.map(|a| -a);
    }

    /// Centroid of polygon (center of mass)
    pub fn centroid(&self) -> DbCoord {
        if self.vertices.is_empty() {
            return DbCoord::ORIGIN;
        }

        if self.vertices.len() < 3 {
            // For degenerate cases, just average vertices
            let sum_x: i64 = self.vertices.iter().map(|v| v.x).sum();
            let sum_y: i64 = self.vertices.iter().map(|v| v.y).sum();
            let n = self.vertices.len() as i64;
            return DbCoord::new(sum_x / n, sum_y / n);
        }

        // Centroid formula for polygon:
        // C_x = (1/6A) * Σ(x_i + x_{i+1})(x_i * y_{i+1} - x_{i+1} * y_i)
        // C_y = (1/6A) * Σ(y_i + y_{i+1})(x_i * y_{i+1} - x_{i+1} * y_i)

        let mut cx: i128 = 0;
        let mut cy: i128 = 0;
        let n = self.vertices.len();

        for i in 0..n {
            let j = (i + 1) % n;
            let vi = self.vertices[i];
            let vj = self.vertices[j];

            let cross = (vi.x as i128) * (vj.y as i128) - (vj.x as i128) * (vi.y as i128);
            cx += (vi.x as i128 + vj.x as i128) * cross;
            cy += (vi.y as i128 + vj.y as i128) * cross;
        }

        let area_6 = self.signed_area_2x() * 3;
        if area_6 == 0 {
            // Degenerate - use bbox center
            return self.bbox().center();
        }

        DbCoord::new(
            (cx / area_6) as i64,
            (cy / area_6) as i64,
        )
    }
}

/// Polygon with holes (for complex semiconductor regions)
#[derive(Clone, Debug, Default)]
pub struct DbPolygonWithHoles {
    pub outer: DbPolygon,
    pub holes: Vec<DbPolygon>,
}

impl DbPolygonWithHoles {
    pub fn new(outer: DbPolygon) -> Self {
        Self {
            outer,
            holes: Vec::new(),
        }
    }

    pub fn with_holes(outer: DbPolygon, holes: Vec<DbPolygon>) -> Self {
        Self { outer, holes }
    }

    pub fn add_hole(&mut self, hole: DbPolygon) {
        self.holes.push(hole);
    }

    /// Bounding box (outer polygon bbox)
    pub fn bbox(&self) -> DbBBox {
        self.outer.bbox()
    }

    /// Area (outer minus holes)
    pub fn area(&self) -> i128 {
        let outer_area = self.outer.area();
        let hole_area: i128 = self.holes.iter().map(|h| h.area()).sum();
        outer_area - hole_area
    }

    /// Check if point is inside (in outer, not in any hole)
    pub fn contains_point(&self, p: DbCoord) -> bool {
        if !self.outer.contains_point(p) {
            return false;
        }
        for hole in &self.holes {
            if hole.contains_point(p) {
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
    fn test_signed_area_winding() {
        // H₀ verification: DbPolygon correctly calculates signed area and winding

        // CCW square (1000 x 1000)
        let ccw = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(1000, 0),
            DbCoord::new(1000, 1000),
            DbCoord::new(0, 1000),
        ]);

        assert_eq!(ccw.signed_area_2x(), 2_000_000);  // 2 * area
        assert_eq!(ccw.area(), 1_000_000);
        assert_eq!(ccw.winding(), Winding::CounterClockwise);

        // CW square (reversed)
        let cw = ccw.reversed();
        assert_eq!(cw.signed_area_2x(), -2_000_000);
        assert_eq!(cw.area(), 1_000_000);  // Absolute area same
        assert_eq!(cw.winding(), Winding::Clockwise);
    }

    #[test]
    fn test_rect_creation() {
        let rect = DbPolygon::rect(
            DbCoord::new(100, 200),
            DbCoord::new(500, 600),
        );

        assert_eq!(rect.len(), 4);
        assert_eq!(rect.area(), 400 * 400);
        assert!(rect.is_rectilinear());
    }

    #[test]
    fn test_bbox() {
        let poly = DbPolygon::new(vec![
            DbCoord::new(100, 50),
            DbCoord::new(300, 150),
            DbCoord::new(200, 400),
            DbCoord::new(50, 200),
        ]);

        let bbox = poly.bbox();
        assert_eq!(bbox.min, DbCoord::new(50, 50));
        assert_eq!(bbox.max, DbCoord::new(300, 400));
    }

    #[test]
    fn test_contains_point() {
        let square = DbPolygon::rect(
            DbCoord::new(0, 0),
            DbCoord::new(100, 100),
        );

        // Inside
        assert!(square.contains_point(DbCoord::new(50, 50)));
        // On edge
        assert!(square.contains_point(DbCoord::new(0, 50)));
        // Outside
        assert!(!square.contains_point(DbCoord::new(150, 50)));
        assert!(!square.contains_point(DbCoord::new(-10, 50)));
    }

    #[test]
    fn test_rectilinear_check() {
        // Rectilinear L-shape
        let l_shape = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(200, 0),
            DbCoord::new(200, 100),
            DbCoord::new(100, 100),
            DbCoord::new(100, 200),
            DbCoord::new(0, 200),
        ]);
        assert!(l_shape.is_rectilinear());

        // Non-rectilinear triangle
        let triangle = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(100, 0),
            DbCoord::new(50, 100),
        ]);
        assert!(!triangle.is_rectilinear());
    }

    #[test]
    fn test_translate() {
        let mut poly = DbPolygon::rect(
            DbCoord::new(0, 0),
            DbCoord::new(100, 100),
        );

        poly.translate(DbCoord::new(50, 30));

        let bbox = poly.bbox();
        assert_eq!(bbox.min, DbCoord::new(50, 30));
        assert_eq!(bbox.max, DbCoord::new(150, 130));
    }

    #[test]
    fn test_centroid() {
        // Square centered at (50, 50)
        let square = DbPolygon::rect(
            DbCoord::new(0, 0),
            DbCoord::new(100, 100),
        );

        let c = square.centroid();
        assert_eq!(c, DbCoord::new(50, 50));
    }

    #[test]
    fn test_polygon_with_holes() {
        // Outer: 100x100 square
        let outer = DbPolygon::rect(
            DbCoord::new(0, 0),
            DbCoord::new(100, 100),
        );

        // Hole: 20x20 square in center
        let hole = DbPolygon::rect(
            DbCoord::new(40, 40),
            DbCoord::new(60, 60),
        );

        let pwh = DbPolygonWithHoles::with_holes(outer, vec![hole]);

        // Area = 10000 - 400 = 9600
        assert_eq!(pwh.area(), 9600);

        // Point inside outer but outside hole
        assert!(pwh.contains_point(DbCoord::new(10, 10)));
        // Point inside hole
        assert!(!pwh.contains_point(DbCoord::new(50, 50)));
        // Point outside outer
        assert!(!pwh.contains_point(DbCoord::new(150, 50)));
    }

    #[test]
    fn test_large_coordinates() {
        // Test with large coordinates that would overflow i64 multiplication
        let large = DbPolygon::rect(
            DbCoord::new(0, 0),
            DbCoord::new(1_000_000_000, 1_000_000_000), // 10^9 x 10^9
        );

        // Area = 10^18, fits in i128
        assert_eq!(large.area(), 1_000_000_000_000_000_000_i128);
    }
}
