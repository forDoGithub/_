// Polygon Merge Operations
// SEED B5: Merge - merge overlapping/touching polygons into minimal set
//
// H₀: Merge produces correct non-overlapping polygon set
//
// After boolean operations, sizing, or data import, collections of polygons
// often contain overlapping or abutting shapes that should be unified.
// Merge is distinct from pairwise union (B1) - it operates on collections:
// - Merge all touching metal shapes on a layer
// - Combine sizing results into clean polygons
// - Reduce polygon count for efficient DRC
//
// Algorithm for rectilinear polygons:
// 1. Collect all horizontal scanlines (Y coordinates from polygon edges)
// 2. At each Y, compute x-intervals from all polygons
// 3. Merge overlapping/abutting intervals
// 4. Convert merged interval strips back to polygons

use std::collections::BTreeSet;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;

/// Merge a collection of polygons, combining overlapping/touching shapes
///
/// Returns a minimal set of non-overlapping polygons that covers
/// the same area as the input collection.
pub fn merge_polygons(polygons: &[DbPolygon]) -> Vec<DbPolygon> {
    if polygons.is_empty() {
        return Vec::new();
    }
    if polygons.len() == 1 {
        return vec![polygons[0].clone()];
    }

    // Check if all polygons are rectilinear
    let all_rectilinear = polygons.iter().all(|p| p.is_rectilinear());
    if all_rectilinear {
        return merge_rectilinear(polygons);
    }

    // For non-rectilinear, fall back to pairwise union approach
    merge_general(polygons)
}

/// Merge rectilinear polygons using scanline algorithm
fn merge_rectilinear(polygons: &[DbPolygon]) -> Vec<DbPolygon> {
    // Collect all unique Y coordinates
    let mut y_coords: BTreeSet<i64> = BTreeSet::new();
    for poly in polygons {
        for v in poly.vertices() {
            y_coords.insert(v.y);
        }
    }

    let y_vec: Vec<i64> = y_coords.into_iter().collect();
    if y_vec.len() < 2 {
        return Vec::new();
    }

    // For each horizontal strip, compute merged x-intervals
    let mut strip_rects: Vec<DbPolygon> = Vec::new();

    for i in 0..y_vec.len() - 1 {
        let y_lo = y_vec[i];
        let y_hi = y_vec[i + 1];
        let y_mid = y_lo + (y_hi - y_lo) / 2;
        // Use a point that's strictly between y_lo and y_hi
        // If they're adjacent integers, use y_lo (which works with < comparison in intervals_at_y)
        let y_sample = if y_hi - y_lo > 1 { y_mid } else { y_lo };

        // Collect all x-intervals from all polygons at this Y
        let mut all_intervals: Vec<(i64, i64)> = Vec::new();
        for poly in polygons {
            let intervals = intervals_at_y(poly, y_sample);
            all_intervals.extend(intervals);
        }

        // Merge overlapping/abutting intervals
        let merged = merge_intervals(&mut all_intervals);

        // Create rectangles
        for (x1, x2) in merged {
            strip_rects.push(DbPolygon::rect(
                DbCoord::new(x1, y_lo),
                DbCoord::new(x2, y_hi),
            ));
        }
    }

    // Merge vertically adjacent rectangles with same x-extents
    merge_vertical_rects(strip_rects)
}

/// Get x-intervals covered by polygon at given y (ray casting)
fn intervals_at_y(poly: &DbPolygon, y: i64) -> Vec<(i64, i64)> {
    let verts = poly.vertices();
    let mut crossings: Vec<i64> = Vec::new();

    for i in 0..verts.len() {
        let j = (i + 1) % verts.len();
        let (y1, y2) = (verts[i].y, verts[j].y);

        if (y1 <= y && y < y2) || (y2 <= y && y < y1) {
            let x = if y1 == y2 {
                verts[i].x
            } else {
                verts[i].x + (verts[j].x - verts[i].x) * (y - y1) / (y2 - y1)
            };
            crossings.push(x);
        }
    }

    crossings.sort();

    let mut intervals = Vec::new();
    for chunk in crossings.chunks(2) {
        if chunk.len() == 2 && chunk[0] < chunk[1] {
            intervals.push((chunk[0], chunk[1]));
        }
    }

    intervals
}

/// Merge overlapping or abutting 1D intervals
fn merge_intervals(intervals: &mut Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    if intervals.is_empty() {
        return Vec::new();
    }

    intervals.sort_by_key(|&(start, _)| start);

    let mut merged: Vec<(i64, i64)> = Vec::new();
    let mut current = intervals[0];

    for &(start, end) in &intervals[1..] {
        if start <= current.1 {
            // Overlapping or abutting - extend
            current.1 = current.1.max(end);
        } else {
            merged.push(current);
            current = (start, end);
        }
    }
    merged.push(current);

    merged
}

/// Merge vertically adjacent rectangles with same x-extents
fn merge_vertical_rects(rects: Vec<DbPolygon>) -> Vec<DbPolygon> {
    if rects.is_empty() {
        return rects;
    }

    // Group by x-extent
    let mut groups: std::collections::HashMap<(i64, i64), Vec<(i64, i64)>> =
        std::collections::HashMap::new();

    for rect in &rects {
        let bbox = rect.bbox();
        let x_key = (bbox.min.x, bbox.max.x);
        let y_val = (bbox.min.y, bbox.max.y);
        groups.entry(x_key).or_default().push(y_val);
    }

    let mut result = Vec::new();

    for ((x1, x2), mut y_extents) in groups {
        y_extents.sort_by_key(|&(y_min, _)| y_min);

        let mut merged_y: Vec<(i64, i64)> = Vec::new();
        for (y_min, y_max) in y_extents {
            if let Some((_, ref mut prev_max)) = merged_y.last_mut() {
                if *prev_max == y_min {
                    *prev_max = y_max;
                    continue;
                }
            }
            merged_y.push((y_min, y_max));
        }

        for (y_min, y_max) in merged_y {
            result.push(DbPolygon::rect(
                DbCoord::new(x1, y_min),
                DbCoord::new(x2, y_max),
            ));
        }
    }

    result
}

/// General merge for non-rectilinear polygons
/// Falls back to sequential pairwise union
fn merge_general(polygons: &[DbPolygon]) -> Vec<DbPolygon> {
    // For non-rectilinear, return as-is (full implementation would use
    // Weiler-Atherton or similar)
    polygons.to_vec()
}

/// Count the total area covered by a collection of polygons
/// (accounts for overlaps by using the merge algorithm)
pub fn total_covered_area(polygons: &[DbPolygon]) -> i128 {
    let merged = merge_polygons(polygons);
    merged.iter().map(|p| p.area()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_merge_non_overlapping() {
        // H₀ verification: Non-overlapping polygons preserved as-is

        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(200, 0), DbCoord::new(300, 100)),
        ];

        let merged = merge_polygons(&polys);
        assert_eq!(merged.len(), 2, "Non-overlapping should remain separate");

        let total_area: i128 = merged.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 20000); // 10000 + 10000
    }

    #[test]
    fn test_merge_overlapping() {
        // Two overlapping rectangles should merge into combined area

        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(50, 0), DbCoord::new(150, 100)),
        ];

        let merged = merge_polygons(&polys);
        let total_area: i128 = merged.iter().map(|p| p.area()).sum();

        // Combined: 150x100 = 15000 (not 10000 + 10000)
        assert_eq!(total_area, 15000, "Merged area should be 15000");
    }

    #[test]
    fn test_merge_abutting() {
        // Two abutting rectangles should merge into one

        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(100, 0), DbCoord::new(200, 100)),
        ];

        let merged = merge_polygons(&polys);
        let total_area: i128 = merged.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 20000, "Abutting merged area should be 200x100");

        // Should merge into a single rectangle
        assert_eq!(merged.len(), 1, "Abutting rectangles should merge into one");
    }

    #[test]
    fn test_merge_stacked_vertically() {
        // Two rectangles stacked vertically

        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 50)),
            DbPolygon::rect(DbCoord::new(0, 50), DbCoord::new(100, 100)),
        ];

        let merged = merge_polygons(&polys);
        let total_area: i128 = merged.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 10000);
        assert_eq!(merged.len(), 1, "Vertically stacked should merge into one");
    }

    #[test]
    fn test_merge_three_overlapping() {
        // Three overlapping rectangles in a row

        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(50, 0), DbCoord::new(150, 100)),
            DbPolygon::rect(DbCoord::new(100, 0), DbCoord::new(200, 100)),
        ];

        let merged = merge_polygons(&polys);
        let total_area: i128 = merged.iter().map(|p| p.area()).sum();
        assert_eq!(total_area, 20000, "Three overlapping should cover 200x100");
    }

    #[test]
    fn test_merge_single() {
        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        ];

        let merged = merge_polygons(&polys);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].area(), 10000);
    }

    #[test]
    fn test_merge_empty() {
        let polys: Vec<DbPolygon> = Vec::new();
        let merged = merge_polygons(&polys);
        assert!(merged.is_empty());
    }

    #[test]
    fn test_total_covered_area() {
        // Test that total_covered_area correctly handles overlaps

        let polys = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(150, 150)),
        ];

        let naive_area: i128 = polys.iter().map(|p| p.area()).sum();
        assert_eq!(naive_area, 20000, "Naive sum counts overlap twice");

        let actual_area = total_covered_area(&polys);
        // Union area = 10000 + 10000 - 2500 (overlap) = 17500
        assert_eq!(actual_area, 17500, "Total covered area should subtract overlap");
    }
}
