// Edge Operations
// SEED B4: Edge - edge extraction, classification, and distance computation
//
// H₀: Edge operations produce correct edge geometry for DRC
//
// Edge-based operations are fundamental to semiconductor DRC:
// - Edge spacing: min distance between facing edges of different layers
// - Edge enclosure: one layer edge must be enclosed by another layer
// - Edge length: minimum/maximum edge length constraints
// - Edge direction: convex vs concave, horizontal vs vertical
//
// In semiconductor DRC, edges carry direction information:
// - An edge of polygon A facing polygon B has a specific orientation
// - "Facing edges" are anti-parallel edges within spacing distance
// - Edge pairs define the geometry that DRC rules constrain

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;

/// A directed edge segment
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbEdge {
    /// Start point (following polygon winding order)
    pub p1: DbCoord,
    /// End point
    pub p2: DbCoord,
}

impl DbEdge {
    #[inline]
    pub fn new(p1: DbCoord, p2: DbCoord) -> Self {
        Self { p1, p2 }
    }

    /// Edge direction vector (unnormalized)
    #[inline]
    pub fn direction(&self) -> DbCoord {
        DbCoord::new(self.p2.x - self.p1.x, self.p2.y - self.p1.y)
    }

    /// Edge length squared (exact, returns i128)
    #[inline]
    pub fn length_squared(&self) -> i128 {
        self.p1.distance_squared(self.p2)
    }

    /// Manhattan length (for rectilinear edges, this is exact edge length)
    #[inline]
    pub fn manhattan_length(&self) -> i64 {
        self.p1.manhattan_distance(self.p2)
    }

    /// Check if edge is horizontal
    #[inline]
    pub fn is_horizontal(&self) -> bool {
        self.p1.y == self.p2.y
    }

    /// Check if edge is vertical
    #[inline]
    pub fn is_vertical(&self) -> bool {
        self.p1.x == self.p2.x
    }

    /// Check if edge is rectilinear (horizontal or vertical)
    #[inline]
    pub fn is_rectilinear(&self) -> bool {
        self.is_horizontal() || self.is_vertical()
    }

    /// Classify edge orientation
    pub fn orientation(&self) -> EdgeOrientation {
        let dx = self.p2.x - self.p1.x;
        let dy = self.p2.y - self.p1.y;

        if dy == 0 {
            if dx > 0 { EdgeOrientation::Right }
            else if dx < 0 { EdgeOrientation::Left }
            else { EdgeOrientation::Degenerate }
        } else if dx == 0 {
            if dy > 0 { EdgeOrientation::Up }
            else { EdgeOrientation::Down }
        } else {
            EdgeOrientation::Diagonal
        }
    }

    /// Reversed edge (swap p1 and p2)
    #[inline]
    pub fn reversed(&self) -> Self {
        Self { p1: self.p2, p2: self.p1 }
    }

    /// Midpoint of the edge
    #[inline]
    pub fn midpoint(&self) -> DbCoord {
        DbCoord::new(
            (self.p1.x + self.p2.x) / 2,
            (self.p1.y + self.p2.y) / 2,
        )
    }

    /// Bounding box of the edge
    #[inline]
    pub fn bbox(&self) -> DbBBox {
        DbBBox::from_corners(self.p1, self.p2)
    }

    /// Outward normal for a CCW polygon edge (right-hand normal)
    /// Returns (nx, ny) as signum values for rectilinear edges
    pub fn outward_normal_signum(&self) -> (i64, i64) {
        let dx = (self.p2.x - self.p1.x).signum();
        let dy = (self.p2.y - self.p1.y).signum();
        // Right-hand normal: rotate direction 90° CW = (dy, -dx)
        (dy, -dx)
    }

    /// Minimum distance from a point to this edge segment
    /// Uses exact integer arithmetic
    pub fn distance_to_point_squared(&self, p: DbCoord) -> i128 {
        let edge_vec = DbCoord::new(self.p2.x - self.p1.x, self.p2.y - self.p1.y);
        let point_vec = DbCoord::new(p.x - self.p1.x, p.y - self.p1.y);

        let edge_len_sq = edge_vec.dot(edge_vec);

        if edge_len_sq == 0 {
            // Degenerate edge (point)
            return p.distance_squared(self.p1);
        }

        // Project point onto edge line: t = dot(point_vec, edge_vec) / edge_len_sq
        let t_num = point_vec.dot(edge_vec);

        if t_num <= 0 {
            // Closest to p1
            p.distance_squared(self.p1)
        } else if t_num >= edge_len_sq {
            // Closest to p2
            p.distance_squared(self.p2)
        } else {
            // Closest to interior of edge
            // Distance = |cross(edge_vec, point_vec)| / |edge_vec|
            // Distance² = cross² / edge_len_sq
            let cross = edge_vec.cross(point_vec);
            // cross² / edge_len_sq (both i128)
            (cross * cross) / edge_len_sq
        }
    }

    /// Minimum distance between two edge segments (squared)
    /// For rectilinear edges, this can be computed exactly
    pub fn distance_to_edge_squared(&self, other: &DbEdge) -> i128 {
        // For two rectilinear edges, use simplified computation
        if self.is_rectilinear() && other.is_rectilinear() {
            return rectilinear_edge_distance_sq(self, other);
        }

        // General case: check endpoints and projections
        let mut min_dist = i128::MAX;

        // Check all endpoint-to-edge distances
        min_dist = min_dist.min(self.distance_to_point_squared(other.p1));
        min_dist = min_dist.min(self.distance_to_point_squared(other.p2));
        min_dist = min_dist.min(other.distance_to_point_squared(self.p1));
        min_dist = min_dist.min(other.distance_to_point_squared(self.p2));

        // Check for intersection
        if edges_intersect(self, other) {
            return 0;
        }

        min_dist
    }
}

/// Edge orientation
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeOrientation {
    Right,     // +X direction
    Left,      // -X direction
    Up,        // +Y direction
    Down,      // -Y direction
    Diagonal,  // Non-rectilinear
    Degenerate, // Zero-length
}

/// Edge classification for DRC
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeType {
    /// Convex edge (outer boundary turning outward)
    Convex,
    /// Concave edge (notch or inner corner)
    Concave,
}

/// Extract all edges from a polygon in winding order
pub fn extract_edges(polygon: &DbPolygon) -> Vec<DbEdge> {
    let verts = polygon.vertices();
    let n = verts.len();
    if n < 3 {
        return Vec::new();
    }

    let mut edges = Vec::with_capacity(n);
    for i in 0..n {
        let j = (i + 1) % n;
        edges.push(DbEdge::new(verts[i], verts[j]));
    }
    edges
}

/// Extract only horizontal edges
pub fn extract_horizontal_edges(polygon: &DbPolygon) -> Vec<DbEdge> {
    extract_edges(polygon).into_iter().filter(|e| e.is_horizontal()).collect()
}

/// Extract only vertical edges
pub fn extract_vertical_edges(polygon: &DbPolygon) -> Vec<DbEdge> {
    extract_edges(polygon).into_iter().filter(|e| e.is_vertical()).collect()
}

/// Classify each edge of a polygon as convex or concave
/// For a CCW polygon:
/// - Convex: cross product of consecutive edges is positive (turning left)
/// - Concave: cross product is negative (turning right/inward)
pub fn classify_edges(polygon: &DbPolygon) -> Vec<(DbEdge, EdgeType)> {
    let verts = polygon.vertices();
    let n = verts.len();
    if n < 3 {
        return Vec::new();
    }

    let mut result = Vec::with_capacity(n);

    for i in 0..n {
        let j = (i + 1) % n;
        let k = (i + 2) % n;

        let edge = DbEdge::new(verts[i], verts[j]);

        // Direction of current edge and next edge
        let d1 = DbCoord::new(verts[j].x - verts[i].x, verts[j].y - verts[i].y);
        let d2 = DbCoord::new(verts[k].x - verts[j].x, verts[k].y - verts[j].y);

        // Cross product: positive = left turn (convex for CCW polygon)
        let cross = d1.cross(d2);
        let edge_type = if cross >= 0 {
            EdgeType::Convex
        } else {
            EdgeType::Concave
        };

        result.push((edge, edge_type));
    }

    result
}

/// Find all edge pairs between two polygons within a given spacing distance
/// Returns pairs of (edge_from_a, edge_from_b, distance_squared)
pub fn find_facing_edge_pairs(
    a: &DbPolygon,
    b: &DbPolygon,
    max_spacing: i64,
) -> Vec<(DbEdge, DbEdge, i128)> {
    let edges_a = extract_edges(a);
    let edges_b = extract_edges(b);

    let max_spacing_sq = (max_spacing as i128) * (max_spacing as i128);

    let mut pairs = Vec::new();

    // Quick bbox rejection
    let bbox_a = a.bbox().expand_by(max_spacing);
    let bbox_b = b.bbox();
    if !bbox_a.intersects(&bbox_b) {
        return pairs;
    }

    for ea in &edges_a {
        let ea_bbox = ea.bbox().expand_by(max_spacing);
        for eb in &edges_b {
            // Quick rejection per edge pair
            if !ea_bbox.intersects(&eb.bbox()) {
                continue;
            }

            let dist_sq = ea.distance_to_edge_squared(eb);
            if dist_sq <= max_spacing_sq {
                pairs.push((*ea, *eb, dist_sq));
            }
        }
    }

    pairs
}

/// Compute rectilinear edge-to-edge distance (squared)
fn rectilinear_edge_distance_sq(a: &DbEdge, b: &DbEdge) -> i128 {
    if a.is_horizontal() && b.is_horizontal() {
        // Both horizontal: check Y separation and X overlap
        let y_dist = (a.p1.y - b.p1.y).abs() as i128;
        let a_x_min = a.p1.x.min(a.p2.x);
        let a_x_max = a.p1.x.max(a.p2.x);
        let b_x_min = b.p1.x.min(b.p2.x);
        let b_x_max = b.p1.x.max(b.p2.x);

        if a_x_max >= b_x_min && b_x_max >= a_x_min {
            // X ranges overlap: distance is just Y separation
            y_dist * y_dist
        } else {
            // No X overlap: distance to nearest endpoint
            let x_gap = if a_x_max < b_x_min {
                (b_x_min - a_x_max) as i128
            } else {
                (a_x_min - b_x_max) as i128
            };
            x_gap * x_gap + y_dist * y_dist
        }
    } else if a.is_vertical() && b.is_vertical() {
        // Both vertical: check X separation and Y overlap
        let x_dist = (a.p1.x - b.p1.x).abs() as i128;
        let a_y_min = a.p1.y.min(a.p2.y);
        let a_y_max = a.p1.y.max(a.p2.y);
        let b_y_min = b.p1.y.min(b.p2.y);
        let b_y_max = b.p1.y.max(b.p2.y);

        if a_y_max >= b_y_min && b_y_max >= a_y_min {
            x_dist * x_dist
        } else {
            let y_gap = if a_y_max < b_y_min {
                (b_y_min - a_y_max) as i128
            } else {
                (a_y_min - b_y_max) as i128
            };
            x_dist * x_dist + y_gap * y_gap
        }
    } else {
        // One horizontal, one vertical: check for intersection or endpoint distances
        let mut min_dist = i128::MAX;
        min_dist = min_dist.min(a.distance_to_point_squared(b.p1));
        min_dist = min_dist.min(a.distance_to_point_squared(b.p2));
        min_dist = min_dist.min(b.distance_to_point_squared(a.p1));
        min_dist = min_dist.min(b.distance_to_point_squared(a.p2));

        // Check if the perpendicular projections intersect
        if a.is_horizontal() {
            // a is horizontal at y=a.p1.y, b is vertical at x=b.p1.x
            let a_xmin = a.p1.x.min(a.p2.x);
            let a_xmax = a.p1.x.max(a.p2.x);
            let b_ymin = b.p1.y.min(b.p2.y);
            let b_ymax = b.p1.y.max(b.p2.y);

            if b.p1.x >= a_xmin && b.p1.x <= a_xmax && a.p1.y >= b_ymin && a.p1.y <= b_ymax {
                // They intersect
                return 0;
            }

            // Check projected distances
            if b.p1.x >= a_xmin && b.p1.x <= a_xmax {
                // b.x is within a's x range, shortest distance is vertical
                let dy = if a.p1.y < b_ymin {
                    (b_ymin - a.p1.y) as i128
                } else if a.p1.y > b_ymax {
                    (a.p1.y - b_ymax) as i128
                } else {
                    0
                };
                min_dist = min_dist.min(dy * dy);
            }
            if a.p1.y >= b_ymin && a.p1.y <= b_ymax {
                let dx = if b.p1.x < a_xmin {
                    (a_xmin - b.p1.x) as i128
                } else if b.p1.x > a_xmax {
                    (b.p1.x - a_xmax) as i128
                } else {
                    0
                };
                min_dist = min_dist.min(dx * dx);
            }
        } else {
            // a is vertical, b is horizontal - symmetric case
            let a_ymin = a.p1.y.min(a.p2.y);
            let a_ymax = a.p1.y.max(a.p2.y);
            let b_xmin = b.p1.x.min(b.p2.x);
            let b_xmax = b.p1.x.max(b.p2.x);

            if a.p1.x >= b_xmin && a.p1.x <= b_xmax && b.p1.y >= a_ymin && b.p1.y <= a_ymax {
                return 0;
            }

            if a.p1.x >= b_xmin && a.p1.x <= b_xmax {
                let dy = if b.p1.y < a_ymin {
                    (a_ymin - b.p1.y) as i128
                } else if b.p1.y > a_ymax {
                    (b.p1.y - a_ymax) as i128
                } else {
                    0
                };
                min_dist = min_dist.min(dy * dy);
            }
            if b.p1.y >= a_ymin && b.p1.y <= a_ymax {
                let dx = if a.p1.x < b_xmin {
                    (b_xmin - a.p1.x) as i128
                } else if a.p1.x > b_xmax {
                    (a.p1.x - b_xmax) as i128
                } else {
                    0
                };
                min_dist = min_dist.min(dx * dx);
            }
        }

        min_dist
    }
}

/// Check if two edges intersect (proper or endpoint)
fn edges_intersect(a: &DbEdge, b: &DbEdge) -> bool {
    // Using cross product orientation test
    let d1 = DbCoord::new(a.p2.x - a.p1.x, a.p2.y - a.p1.y);
    let d2 = DbCoord::new(b.p2.x - b.p1.x, b.p2.y - b.p1.y);

    let denom = d1.cross(d2);

    if denom == 0 {
        // Collinear - check for overlap
        return false; // Simplified: collinear segments not treated as intersecting
    }

    let d_origin = DbCoord::new(b.p1.x - a.p1.x, b.p1.y - a.p1.y);

    // t = cross(d_origin, d2) / denom
    // u = cross(d_origin, d1) / denom
    let t_num = d_origin.cross(d2);
    let u_num = d_origin.cross(d1);

    // Both t and u must be in [0, 1]
    // Since denom can be negative, check: 0 <= t_num/denom <= 1
    if denom > 0 {
        t_num >= 0 && t_num <= denom && u_num >= 0 && u_num <= denom
    } else {
        t_num <= 0 && t_num >= denom && u_num <= 0 && u_num >= denom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_edges_rectangle() {
        // H₀ verification: Edge extraction produces correct edges

        let rect = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let edges = extract_edges(&rect);

        assert_eq!(edges.len(), 4, "Rectangle should have 4 edges");

        // All edges should be rectilinear
        for e in &edges {
            assert!(e.is_rectilinear(), "Rectangle edge should be rectilinear");
        }

        // Check total edge length (perimeter)
        let total_length: i64 = edges.iter().map(|e| e.manhattan_length()).sum();
        assert_eq!(total_length, 400, "Perimeter should be 400");
    }

    #[test]
    fn test_edge_orientation() {
        let right = DbEdge::new(DbCoord::new(0, 0), DbCoord::new(100, 0));
        assert_eq!(right.orientation(), EdgeOrientation::Right);

        let up = DbEdge::new(DbCoord::new(0, 0), DbCoord::new(0, 100));
        assert_eq!(up.orientation(), EdgeOrientation::Up);

        let left = DbEdge::new(DbCoord::new(100, 0), DbCoord::new(0, 0));
        assert_eq!(left.orientation(), EdgeOrientation::Left);

        let down = DbEdge::new(DbCoord::new(0, 100), DbCoord::new(0, 0));
        assert_eq!(down.orientation(), EdgeOrientation::Down);

        let diag = DbEdge::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        assert_eq!(diag.orientation(), EdgeOrientation::Diagonal);
    }

    #[test]
    fn test_edge_distance_parallel_horizontal() {
        // Two parallel horizontal edges separated by 50 in Y
        let e1 = DbEdge::new(DbCoord::new(0, 0), DbCoord::new(100, 0));
        let e2 = DbEdge::new(DbCoord::new(0, 50), DbCoord::new(100, 50));

        let dist_sq = e1.distance_to_edge_squared(&e2);
        assert_eq!(dist_sq, 2500, "Distance squared should be 50² = 2500");
    }

    #[test]
    fn test_edge_distance_no_overlap() {
        // Two horizontal edges with no X overlap
        let e1 = DbEdge::new(DbCoord::new(0, 0), DbCoord::new(50, 0));
        let e2 = DbEdge::new(DbCoord::new(100, 30), DbCoord::new(200, 30));

        // Closest points: (50, 0) and (100, 30)
        // Distance: sqrt(50² + 30²) = sqrt(3400)
        let dist_sq = e1.distance_to_edge_squared(&e2);
        assert_eq!(dist_sq, 3400);
    }

    #[test]
    fn test_classify_edges_convex_polygon() {
        // Simple rectangle - all corners are convex for CCW winding
        let rect = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let classified = classify_edges(&rect);

        assert_eq!(classified.len(), 4);
        for (_, edge_type) in &classified {
            assert_eq!(*edge_type, EdgeType::Convex, "Rectangle edges should all be convex");
        }
    }

    #[test]
    fn test_classify_edges_l_shape() {
        // L-shape has one concave corner
        let l_shape = DbPolygon::new(vec![
            DbCoord::new(0, 0),
            DbCoord::new(100, 0),
            DbCoord::new(100, 50),
            DbCoord::new(50, 50),
            DbCoord::new(50, 100),
            DbCoord::new(0, 100),
        ]);

        let classified = classify_edges(&l_shape);
        assert_eq!(classified.len(), 6);

        // Count concave edges
        let concave_count = classified.iter().filter(|(_, t)| *t == EdgeType::Concave).count();
        assert_eq!(concave_count, 1, "L-shape should have exactly 1 concave corner");
    }

    #[test]
    fn test_facing_edge_pairs() {
        // Two rectangles separated by 30 units
        let a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbPolygon::rect(DbCoord::new(130, 0), DbCoord::new(230, 100));

        let pairs = find_facing_edge_pairs(&a, &b, 50);

        assert!(!pairs.is_empty(), "Should find facing edge pairs within spacing 50");

        // The closest edges should be at distance 30 (30² = 900)
        let min_dist = pairs.iter().map(|(_, _, d)| *d).min().unwrap();
        assert_eq!(min_dist, 900, "Minimum distance should be 30² = 900");
    }

    #[test]
    fn test_point_to_edge_distance() {
        // Horizontal edge from (0,0) to (100,0), point at (50, 30)
        let edge = DbEdge::new(DbCoord::new(0, 0), DbCoord::new(100, 0));
        let dist_sq = edge.distance_to_point_squared(DbCoord::new(50, 30));
        assert_eq!(dist_sq, 900, "Distance to midpoint-normal should be 30² = 900");

        // Point beyond edge endpoint: (120, 0) -> closest to (100, 0)
        let dist_sq2 = edge.distance_to_point_squared(DbCoord::new(120, 0));
        assert_eq!(dist_sq2, 400, "Distance to beyond-endpoint should be 20² = 400");
    }
}
