// Geometric Selection and Query Operations
// SEED B6: Select - spatial queries and geometric filtering
//
// H₀: Selection operations correctly filter geometry by spatial/attribute criteria
//
// Selection is the query language of semiconductor layout:
// - Select all shapes on metal1 within a window
// - Select all shapes with area < threshold (potential defects)
// - Select all shapes that interact with a given polygon
// - Select edges by length, direction, or type
//
// These queries form the basis for:
// - DRC rule execution (select violating geometry)
// - Layout navigation (click-to-select in viewer)
// - Data extraction (export regions of interest)
// - Statistics gathering (area coverage, shape count)

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::edge::{DbEdge, extract_edges};

/// Selection criteria for polygons
#[derive(Clone, Debug)]
pub enum SelectCriteria {
    /// Select all polygons (no filter)
    All,
    /// Select polygons intersecting a bounding box
    IntersectsRect(DbBBox),
    /// Select polygons entirely within a bounding box
    WithinRect(DbBBox),
    /// Select polygons containing a point
    ContainsPoint(DbCoord),
    /// Select polygons with area in range [min, max]
    AreaRange { min: i128, max: i128 },
    /// Select polygons with vertex count in range
    VertexCountRange { min: usize, max: usize },
    /// Select polygons that are rectilinear
    IsRectilinear,
    /// Select polygons with perimeter in range
    PerimeterRange { min: i128, max: i128 },
}

/// Apply selection criteria to a collection of polygons
/// Returns indices of matching polygons
pub fn select_indices(polygons: &[DbPolygon], criteria: &SelectCriteria) -> Vec<usize> {
    polygons
        .iter()
        .enumerate()
        .filter(|(_, p)| matches_criteria(p, criteria))
        .map(|(i, _)| i)
        .collect()
}

/// Apply selection criteria, returning matching polygons
pub fn select_polygons(polygons: &[DbPolygon], criteria: &SelectCriteria) -> Vec<DbPolygon> {
    polygons
        .iter()
        .filter(|p| matches_criteria(p, criteria))
        .cloned()
        .collect()
}

/// Check if a polygon matches selection criteria
pub fn matches_criteria(polygon: &DbPolygon, criteria: &SelectCriteria) -> bool {
    match criteria {
        SelectCriteria::All => true,
        SelectCriteria::IntersectsRect(rect) => {
            polygon.bbox().intersects(rect)
        }
        SelectCriteria::WithinRect(rect) => {
            rect.contains_bbox(&polygon.bbox())
        }
        SelectCriteria::ContainsPoint(point) => {
            polygon.contains_point(*point)
        }
        SelectCriteria::AreaRange { min, max } => {
            let area = polygon.area();
            area >= *min && area <= *max
        }
        SelectCriteria::VertexCountRange { min, max } => {
            let count = polygon.len();
            count >= *min && count <= *max
        }
        SelectCriteria::IsRectilinear => {
            polygon.is_rectilinear()
        }
        SelectCriteria::PerimeterRange { min, max } => {
            let perim = polygon.perimeter();
            perim >= *min && perim <= *max
        }
    }
}

/// Find all polygons that interact (overlap or touch) with a given polygon
/// Uses bbox pre-filter for efficiency
pub fn select_interacting(polygons: &[DbPolygon], target: &DbPolygon) -> Vec<usize> {
    let target_bbox = target.bbox();

    polygons
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            // Quick bbox rejection
            if !p.bbox().intersects(&target_bbox) {
                return false;
            }

            // Check if any vertex of p is inside target or vice versa
            for v in p.vertices() {
                if target.contains_point(*v) {
                    return true;
                }
            }
            for v in target.vertices() {
                if p.contains_point(*v) {
                    return true;
                }
            }

            // Check if any edges cross
            let edges_p = extract_edges(p);
            let edges_t = extract_edges(target);
            for ep in &edges_p {
                for et in &edges_t {
                    if edges_cross(ep, et) {
                        return true;
                    }
                }
            }

            false
        })
        .map(|(i, _)| i)
        .collect()
}

/// Find the polygon at a given point (click-to-select)
/// Returns index of the smallest polygon containing the point
pub fn select_at_point(polygons: &[DbPolygon], point: DbCoord) -> Option<usize> {
    let mut best: Option<(usize, i128)> = None;

    for (i, p) in polygons.iter().enumerate() {
        if p.contains_point(point) {
            let area = p.area();
            if best.is_none() || area < best.unwrap().1 {
                best = Some((i, area));
            }
        }
    }

    best.map(|(i, _)| i)
}

/// Compute statistics for a collection of polygons
#[derive(Clone, Debug, Default)]
pub struct PolygonStats {
    pub count: usize,
    pub total_area: i128,
    pub min_area: i128,
    pub max_area: i128,
    pub total_perimeter: i128,
    pub rectilinear_count: usize,
    pub min_vertex_count: usize,
    pub max_vertex_count: usize,
    pub bbox: DbBBox,
}

pub fn compute_stats(polygons: &[DbPolygon]) -> PolygonStats {
    if polygons.is_empty() {
        return PolygonStats::default();
    }

    let mut stats = PolygonStats {
        count: polygons.len(),
        total_area: 0,
        min_area: i128::MAX,
        max_area: 0,
        total_perimeter: 0,
        rectilinear_count: 0,
        min_vertex_count: usize::MAX,
        max_vertex_count: 0,
        bbox: DbBBox::EMPTY,
    };

    for p in polygons {
        let area = p.area();
        stats.total_area += area;
        stats.min_area = stats.min_area.min(area);
        stats.max_area = stats.max_area.max(area);
        stats.total_perimeter += p.perimeter();
        if p.is_rectilinear() {
            stats.rectilinear_count += 1;
        }
        stats.min_vertex_count = stats.min_vertex_count.min(p.len());
        stats.max_vertex_count = stats.max_vertex_count.max(p.len());
        stats.bbox = stats.bbox.union(&p.bbox());
    }

    stats
}

/// Check if two edges cross (proper intersection)
fn edges_cross(a: &DbEdge, b: &DbEdge) -> bool {
    let d1 = DbCoord::new(a.p2.x - a.p1.x, a.p2.y - a.p1.y);
    let d2 = DbCoord::new(b.p2.x - b.p1.x, b.p2.y - b.p1.y);

    let denom = d1.cross(d2);
    if denom == 0 {
        return false;
    }

    let d_origin = DbCoord::new(b.p1.x - a.p1.x, b.p1.y - a.p1.y);
    let t_num = d_origin.cross(d2);
    let u_num = d_origin.cross(d1);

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
    fn test_select_within_rect() {
        // H₀ verification: Selection correctly filters by spatial criteria

        let polygons = vec![
            DbPolygon::rect(DbCoord::new(10, 10), DbCoord::new(50, 50)),
            DbPolygon::rect(DbCoord::new(60, 60), DbCoord::new(90, 90)),
            DbPolygon::rect(DbCoord::new(200, 200), DbCoord::new(300, 300)),
        ];

        let window = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let result = select_indices(&polygons, &SelectCriteria::WithinRect(window));

        assert_eq!(result, vec![0, 1], "First two polygons should be within window");
    }

    #[test]
    fn test_select_intersects_rect() {
        let polygons = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(50, 50)),
            DbPolygon::rect(DbCoord::new(80, 80), DbCoord::new(120, 120)),
            DbPolygon::rect(DbCoord::new(200, 200), DbCoord::new(300, 300)),
        ];

        let window = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let result = select_indices(&polygons, &SelectCriteria::IntersectsRect(window));

        // First is inside, second partially overlaps, third is outside
        assert_eq!(result, vec![0, 1]);
    }

    #[test]
    fn test_select_contains_point() {
        let polygons = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(150, 150)),
            DbPolygon::rect(DbCoord::new(200, 200), DbCoord::new(300, 300)),
        ];

        let result = select_indices(
            &polygons,
            &SelectCriteria::ContainsPoint(DbCoord::new(75, 75)),
        );

        // Point (75, 75) is inside first and second polygons
        assert_eq!(result, vec![0, 1]);
    }

    #[test]
    fn test_select_area_range() {
        let polygons = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(10, 10)),       // area = 100
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),     // area = 10000
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000)),   // area = 1000000
        ];

        let result = select_indices(
            &polygons,
            &SelectCriteria::AreaRange { min: 50, max: 50000 },
        );

        assert_eq!(result, vec![0, 1], "First two should match area range");
    }

    #[test]
    fn test_select_at_point() {
        let polygons = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(200, 200)),     // large
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(100, 100)),   // small, inside large
        ];

        // Click at (75, 75) - should select the smaller polygon
        let result = select_at_point(&polygons, DbCoord::new(75, 75));
        assert_eq!(result, Some(1), "Should select smallest containing polygon");

        // Click at (10, 10) - only the large polygon contains this point
        let result2 = select_at_point(&polygons, DbCoord::new(10, 10));
        assert_eq!(result2, Some(0));

        // Click outside all
        let result3 = select_at_point(&polygons, DbCoord::new(500, 500));
        assert_eq!(result3, None);
    }

    #[test]
    fn test_select_interacting() {
        let polygons = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(150, 0), DbCoord::new(250, 100)),
            DbPolygon::rect(DbCoord::new(300, 300), DbCoord::new(400, 400)),
        ];

        // Target overlaps first polygon
        let target = DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(200, 200));
        let result = select_interacting(&polygons, &target);

        // First polygon overlaps, second polygon abuts at x=150-200 range
        assert!(result.contains(&0), "First polygon should interact");
        assert!(result.contains(&1), "Second polygon should interact (overlap at x=150-200)");
        assert!(!result.contains(&2), "Third polygon should not interact");
    }

    #[test]
    fn test_compute_stats() {
        let polygons = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::rect(DbCoord::new(200, 200), DbCoord::new(250, 250)),
        ];

        let stats = compute_stats(&polygons);

        assert_eq!(stats.count, 2);
        assert_eq!(stats.total_area, 12500); // 10000 + 2500
        assert_eq!(stats.min_area, 2500);
        assert_eq!(stats.max_area, 10000);
        assert_eq!(stats.rectilinear_count, 2);
        assert_eq!(stats.min_vertex_count, 4);
        assert_eq!(stats.max_vertex_count, 4);
        assert_eq!(stats.bbox, DbBBox::new(DbCoord::new(0, 0), DbCoord::new(250, 250)));
    }

    #[test]
    fn test_select_rectilinear() {
        let polygons = vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            DbPolygon::new(vec![
                DbCoord::new(0, 0),
                DbCoord::new(100, 0),
                DbCoord::new(50, 100),
            ]), // triangle
        ];

        let result = select_indices(&polygons, &SelectCriteria::IsRectilinear);
        assert_eq!(result, vec![0], "Only rectangle should match");
    }
}
