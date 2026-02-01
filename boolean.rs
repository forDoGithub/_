// Boolean Polygon Operations
// SEED B1: Boolean - AND, OR, XOR, SUBTRACT for polygons
//
// H₀: Boolean operations produce correct topology for semiconductor geometry
//
// Boolean operations on rectilinear polygons are fundamental to:
// - Layer derivation (e.g., active = diff AND NOT poly)
// - DRC (e.g., check enclosure = layer1 AND layer2)
// - Mask generation (e.g., OPC shapes = design OR bias)
//
// Algorithm: Sweep line with event processing
// 1. Convert polygons to directed edges
// 2. Sort edges by X coordinate
// 3. Sweep left-to-right, tracking active edges
// 4. At each event, determine inside/outside status
// 5. Output result edges based on boolean operation

use std::collections::BTreeSet;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;

/// Boolean operation type
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    /// A AND B: intersection
    And,
    /// A OR B: union
    Or,
    /// A XOR B: symmetric difference
    Xor,
    /// A - B: A minus B
    Subtract,
}

/// A directed edge for sweep line processing
#[derive(Clone, Debug)]
struct SweepEdge {
    /// Starting point (lower Y for vertical edges)
    p1: DbCoord,
    /// Ending point (higher Y for vertical edges)
    p2: DbCoord,
    /// Which polygon this edge belongs to (0 = A, 1 = B)
    polygon_id: u8,
    /// Direction: +1 for left-to-right/bottom-to-top, -1 for opposite
    direction: i8,
}

impl SweepEdge {
    fn is_vertical(&self) -> bool {
        self.p1.x == self.p2.x
    }

    fn x_at_y(&self, y: i64) -> i64 {
        if self.is_vertical() {
            self.p1.x
        } else {
            // Linear interpolation for non-vertical edges
            let dy = self.p2.y - self.p1.y;
            if dy == 0 {
                self.p1.x
            } else {
                self.p1.x + (self.p2.x - self.p1.x) * (y - self.p1.y) / dy
            }
        }
    }

    fn min_x(&self) -> i64 {
        self.p1.x.min(self.p2.x)
    }

    fn max_x(&self) -> i64 {
        self.p1.x.max(self.p2.x)
    }

    fn min_y(&self) -> i64 {
        self.p1.y.min(self.p2.y)
    }

    fn max_y(&self) -> i64 {
        self.p1.y.max(self.p2.y)
    }
}

/// Event in the sweep line algorithm
#[derive(Clone, Debug, PartialEq, Eq)]
struct SweepEvent {
    x: i64,
    y: i64,
    /// True if edge starts here, false if edge ends here
    is_start: bool,
    edge_idx: usize,
}

impl Ord for SweepEvent {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.x.cmp(&other.x)
            .then(self.y.cmp(&other.y))
            .then(self.is_start.cmp(&other.is_start).reverse())
    }
}

impl PartialOrd for SweepEvent {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Perform boolean operation on two polygons
pub fn boolean_op(a: &DbPolygon, b: &DbPolygon, op: BoolOp) -> Vec<DbPolygon> {
    // Quick rejection based on bounding boxes
    let bbox_a = a.bbox();
    let bbox_b = b.bbox();

    match op {
        BoolOp::And => {
            if !bbox_a.intersects(&bbox_b) {
                return Vec::new();
            }
        }
        BoolOp::Subtract => {
            if !bbox_a.intersects(&bbox_b) {
                return vec![a.clone()];
            }
        }
        BoolOp::Or | BoolOp::Xor => {
            // No quick rejection possible
        }
    }

    // For rectilinear polygons, use simplified algorithm
    if a.is_rectilinear() && b.is_rectilinear() {
        return boolean_rectilinear(a, b, op);
    }

    // General case: sweep line algorithm
    boolean_general(a, b, op)
}

/// Boolean operations on rectilinear polygons
/// Uses scanline algorithm optimized for axis-aligned edges
fn boolean_rectilinear(a: &DbPolygon, b: &DbPolygon, op: BoolOp) -> Vec<DbPolygon> {
    let bbox_a = a.bbox();
    let bbox_b = b.bbox();

    // Collect all unique Y coordinates from both polygons
    let mut y_coords: BTreeSet<i64> = BTreeSet::new();
    for v in a.vertices() {
        y_coords.insert(v.y);
    }
    for v in b.vertices() {
        y_coords.insert(v.y);
    }

    let y_vec: Vec<i64> = y_coords.into_iter().collect();

    // For each horizontal strip between consecutive Y values,
    // compute the boolean result of the x-intervals
    let mut result_rects: Vec<DbPolygon> = Vec::new();

    for i in 0..y_vec.len().saturating_sub(1) {
        let y_lo = y_vec[i];
        let y_hi = y_vec[i + 1];
        let y_mid = (y_lo + y_hi) / 2;

        // Get x-intervals at this Y
        let intervals_a = intervals_at_y(a, y_mid);
        let intervals_b = intervals_at_y(b, y_mid);

        // Apply boolean operation
        let result_intervals = boolean_intervals(&intervals_a, &intervals_b, op);

        // Create rectangles for each result interval
        for (x1, x2) in result_intervals {
            result_rects.push(DbPolygon::rect(
                DbCoord::new(x1, y_lo),
                DbCoord::new(x2, y_hi),
            ));
        }
    }

    // Merge adjacent rectangles with same X extents
    merge_rectangles(result_rects)
}

/// Merge vertically adjacent rectangles with same X extents
fn merge_rectangles(rects: Vec<DbPolygon>) -> Vec<DbPolygon> {
    if rects.is_empty() {
        return rects;
    }

    // Group by x-extent
    let mut groups: std::collections::HashMap<(i64, i64), Vec<(i64, i64)>> = std::collections::HashMap::new();

    for rect in &rects {
        let bbox = rect.bbox();
        let x_extent = (bbox.min.x, bbox.max.x);
        let y_extent = (bbox.min.y, bbox.max.y);
        groups.entry(x_extent).or_default().push(y_extent);
    }

    let mut result = Vec::new();

    for ((x1, x2), mut y_extents) in groups {
        // Sort by y_min
        y_extents.sort_by_key(|&(y_min, _)| y_min);

        // Merge adjacent
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (y_min, y_max) in y_extents {
            if let Some((_, ref mut prev_max)) = merged.last_mut() {
                if *prev_max == y_min {
                    // Adjacent - extend
                    *prev_max = y_max;
                    continue;
                }
            }
            merged.push((y_min, y_max));
        }

        for (y_min, y_max) in merged {
            result.push(DbPolygon::rect(
                DbCoord::new(x1, y_min),
                DbCoord::new(x2, y_max),
            ));
        }
    }

    result
}

/// Get x-intervals covered by polygon at given y
fn intervals_at_y(poly: &DbPolygon, y: i64) -> Vec<(i64, i64)> {
    let verts = poly.vertices();
    let mut crossings: Vec<i64> = Vec::new();

    for i in 0..verts.len() {
        let j = (i + 1) % verts.len();
        let (y1, y2) = (verts[i].y, verts[j].y);

        // Check if edge crosses this Y
        if (y1 <= y && y < y2) || (y2 <= y && y < y1) {
            // Compute x at crossing
            let x = if y1 == y2 {
                verts[i].x  // Horizontal edge
            } else {
                verts[i].x + (verts[j].x - verts[i].x) * (y - y1) / (y2 - y1)
            };
            crossings.push(x);
        }
    }

    crossings.sort();

    // Convert crossings to intervals (pairs of crossings)
    let mut intervals = Vec::new();
    for chunk in crossings.chunks(2) {
        if chunk.len() == 2 {
            intervals.push((chunk[0], chunk[1]));
        }
    }

    intervals
}

/// Apply boolean operation to 1D intervals
fn boolean_intervals(a: &[(i64, i64)], b: &[(i64, i64)], op: BoolOp) -> Vec<(i64, i64)> {
    // Collect all interval endpoints
    let mut events: Vec<(i64, i8, u8)> = Vec::new();  // (x, delta, polygon_id)

    for &(x1, x2) in a {
        events.push((x1, 1, 0));
        events.push((x2, -1, 0));
    }
    for &(x1, x2) in b {
        events.push((x1, 1, 1));
        events.push((x2, -1, 1));
    }

    events.sort_by(|e1, e2| e1.0.cmp(&e2.0).then(e2.1.cmp(&e1.1)));

    let mut result = Vec::new();
    let mut count_a = 0i32;
    let mut count_b = 0i32;
    let mut in_result = false;
    let mut result_start = 0i64;

    for (x, delta, poly_id) in events {
        let was_in = match op {
            BoolOp::And => count_a > 0 && count_b > 0,
            BoolOp::Or => count_a > 0 || count_b > 0,
            BoolOp::Xor => (count_a > 0) != (count_b > 0),
            BoolOp::Subtract => count_a > 0 && count_b == 0,
        };

        if poly_id == 0 {
            count_a += delta as i32;
        } else {
            count_b += delta as i32;
        }

        let is_in = match op {
            BoolOp::And => count_a > 0 && count_b > 0,
            BoolOp::Or => count_a > 0 || count_b > 0,
            BoolOp::Xor => (count_a > 0) != (count_b > 0),
            BoolOp::Subtract => count_a > 0 && count_b == 0,
        };

        if !was_in && is_in {
            // Entering result region
            result_start = x;
            in_result = true;
        } else if was_in && !is_in && in_result {
            // Leaving result region
            if x > result_start {
                result.push((result_start, x));
            }
            in_result = false;
        }
    }

    result
}

/// Convert horizontal slices to polygons
fn slices_to_polygons(slices: &[(i64, Vec<(i64, i64)>)]) -> Vec<DbPolygon> {
    if slices.is_empty() {
        return Vec::new();
    }

    // Group slices by their x-intervals
    // Each unique set of intervals forms a potential polygon

    // Simple approach: for each interval that spans multiple Y slices,
    // create a rectangle
    let mut rectangles: Vec<DbPolygon> = Vec::new();

    // Track active intervals
    let mut active: Vec<(i64, i64, i64)> = Vec::new();  // (x1, x2, y_start)

    for &(y, ref intervals) in slices {
        // Check which active intervals continue
        let mut new_active = Vec::new();

        for &(x1, x2, y_start) in &active {
            if intervals.contains(&(x1, x2)) {
                // Interval continues
                new_active.push((x1, x2, y_start));
            } else {
                // Interval ends - emit rectangle
                if y > y_start {
                    rectangles.push(DbPolygon::rect(
                        DbCoord::new(x1, y_start),
                        DbCoord::new(x2, y),
                    ));
                }
            }
        }

        // Check for new intervals
        for &(x1, x2) in intervals {
            if !active.iter().any(|&(ax1, ax2, _)| ax1 == x1 && ax2 == x2) {
                new_active.push((x1, x2, y));
            }
        }

        active = new_active;
    }

    // TODO: Merge adjacent rectangles into larger polygons
    // For now, return individual rectangles
    rectangles
}

/// General boolean operation using sweep line
fn boolean_general(a: &DbPolygon, b: &DbPolygon, op: BoolOp) -> Vec<DbPolygon> {
    // For non-rectilinear polygons, fall back to approximate method
    // or return empty for now
    // Full implementation would use Bentley-Ottmann sweep
    Vec::new()
}

/// Convenience functions
pub fn intersect(a: &DbPolygon, b: &DbPolygon) -> Vec<DbPolygon> {
    boolean_op(a, b, BoolOp::And)
}

pub fn union(a: &DbPolygon, b: &DbPolygon) -> Vec<DbPolygon> {
    boolean_op(a, b, BoolOp::Or)
}

pub fn subtract(a: &DbPolygon, b: &DbPolygon) -> Vec<DbPolygon> {
    boolean_op(a, b, BoolOp::Subtract)
}

pub fn xor(a: &DbPolygon, b: &DbPolygon) -> Vec<DbPolygon> {
    boolean_op(a, b, BoolOp::Xor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_intersect_overlapping_rects() {
        // H₀ verification: Boolean AND produces correct intersection

        let a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(150, 150));

        let result = intersect(&a, &b);

        assert!(!result.is_empty(), "Overlapping rects should intersect");

        // Total area should be 50x50 = 2500
        let total_area: i128 = result.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 2500, "Intersection area should be 2500");
    }

    #[test]
    fn test_intersect_non_overlapping() {
        let a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbPolygon::rect(DbCoord::new(200, 200), DbCoord::new(300, 300));

        let result = intersect(&a, &b);

        assert!(result.is_empty(), "Non-overlapping rects should not intersect");
    }

    #[test]
    fn test_union_overlapping_rects() {
        let a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbPolygon::rect(DbCoord::new(50, 0), DbCoord::new(150, 100));

        let result = union(&a, &b);

        // Result should cover 150x100 = 15000
        let total_area: i128 = result.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 15000, "Union area should be 15000");
    }

    #[test]
    fn test_subtract_partial_overlap() {
        let a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbPolygon::rect(DbCoord::new(50, 0), DbCoord::new(150, 100));

        let result = subtract(&a, &b);

        // A - B should be 50x100 = 5000
        let total_area: i128 = result.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 5000, "Subtract area should be 5000");
    }

    #[test]
    fn test_xor_overlapping_rects() {
        let a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbPolygon::rect(DbCoord::new(50, 0), DbCoord::new(150, 100));

        let result = xor(&a, &b);

        // XOR should be (A - B) + (B - A) = 5000 + 5000 = 10000
        let total_area: i128 = result.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 10000, "XOR area should be 10000");
    }

    #[test]
    fn test_boolean_intervals() {
        // Test 1D interval operations
        let a = vec![(0, 100)];
        let b = vec![(50, 150)];

        let and_result = boolean_intervals(&a, &b, BoolOp::And);
        assert_eq!(and_result, vec![(50, 100)]);

        let or_result = boolean_intervals(&a, &b, BoolOp::Or);
        assert_eq!(or_result, vec![(0, 150)]);

        let sub_result = boolean_intervals(&a, &b, BoolOp::Subtract);
        assert_eq!(sub_result, vec![(0, 50)]);

        let xor_result = boolean_intervals(&a, &b, BoolOp::Xor);
        assert_eq!(xor_result, vec![(0, 50), (100, 150)]);
    }
}
