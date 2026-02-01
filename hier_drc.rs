// Hierarchical DRC
// SEED E5: HierDrc - hierarchy-aware design rule checking
//
// H₀: HierDrc correctly finds violations while exploiting cell reuse
//
// THREE INSIGHTS - Insight #3: Differential Hierarchy (Integration)
//
// Hierarchical DRC exploits the fact that identical cell definitions
// produce identical DRC results. If NAND_X1 is clean, all 10M instances
// of NAND_X1 are clean without re-checking.
//
// Strategy:
// 1. Check each unique cell definition once (intra-cell DRC)
// 2. For inter-cell checks (between instances), only check at cell boundaries
// 3. Cache results per cell: "cell X is clean for rules R"
// 4. On edit: only re-check edited cell and its boundary interactions
//
// This combines:
// - LazyFlatten (E4): get geometry at boundaries
// - DrcIncremental (C5): actual rule checking
// - CellDiff (E1): track what changed
// - DiffPropagate (E3): know which instances are affected

use std::collections::{HashMap, HashSet};
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::layer_stack::{DrcRule, DrcRuleType, ProcessLayerId};
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::cell::{CellId, CellLibrary, Transform};
use crate::semiconductor::lazy_flatten::{LazyFlatten, FlattenResult};
use crate::semiconductor::violation_nbhd::ViolationSeverity;

/// A DRC violation with hierarchy context
#[derive(Clone, Debug)]
pub struct HierViolation {
    /// The DRC rule that was violated
    pub rule: DrcRuleCheck,
    /// Location of the violation in world coordinates
    pub location: DbBBox,
    /// Severity
    pub severity: ViolationSeverity,
    /// Cell where violation originates
    pub cell_id: CellId,
    /// Whether this is an intra-cell or inter-cell violation
    pub violation_type: ViolationType,
}

/// Type of hierarchical DRC violation
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViolationType {
    /// Violation within a single cell definition
    IntraCell,
    /// Violation between geometry from different cell instances
    InterCell,
}

/// A simplified DRC rule check
#[derive(Clone, Debug)]
pub struct DrcRuleCheck {
    /// Rule name (e.g., "M1.S.1")
    pub name: String,
    /// Layers involved
    pub layer_a: LayerId,
    pub layer_b: LayerId,
    /// Minimum required spacing/width in database units
    pub min_distance: i64,
    /// Type of check
    pub check_type: DrcCheckType,
}

/// Type of DRC check
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrcCheckType {
    /// Minimum spacing between shapes on same or different layers
    Spacing,
    /// Minimum width of shapes on a layer
    Width,
    /// Minimum enclosure of one layer by another
    Enclosure,
}

/// Result of checking a cell
#[derive(Clone, Debug)]
pub struct CellCheckResult {
    /// The cell that was checked
    pub cell_id: CellId,
    /// Violations found within this cell
    pub violations: Vec<HierViolation>,
    /// Whether the cell is clean (no violations)
    pub is_clean: bool,
    /// Rules that were checked
    pub rules_checked: Vec<String>,
}

/// Hierarchical DRC engine
pub struct HierDrc<'a> {
    /// Cell library
    library: &'a CellLibrary,
    /// DRC rules to check
    rules: Vec<DrcRuleCheck>,
    /// Cache of cell check results
    cell_cache: HashMap<CellId, CellCheckResult>,
    /// Flattener for boundary extraction
    flattener: LazyFlatten<'a>,
}

impl<'a> HierDrc<'a> {
    /// Create a new hierarchical DRC engine
    pub fn new(library: &'a CellLibrary, rules: Vec<DrcRuleCheck>) -> Self {
        Self {
            library,
            rules,
            cell_cache: HashMap::new(),
            flattener: LazyFlatten::new(library),
        }
    }

    /// Run DRC on a cell and all its sub-cells
    pub fn check_cell(&mut self, root_cell: CellId) -> Vec<HierViolation> {
        let mut all_violations = Vec::new();

        // Collect all unique cells in the hierarchy
        let unique_cells = self.collect_unique_cells(root_cell);

        // Phase 1: Intra-cell DRC (check each unique cell once)
        for &cell_id in &unique_cells {
            if self.cell_cache.contains_key(&cell_id) {
                // Already checked
                let cached = &self.cell_cache[&cell_id];
                all_violations.extend(cached.violations.clone());
                continue;
            }

            let result = self.check_single_cell(cell_id);
            all_violations.extend(result.violations.clone());
            self.cell_cache.insert(cell_id, result);
        }

        // Phase 2: Inter-cell DRC (check between adjacent instances)
        let inter_violations = self.check_inter_cell(root_cell);
        all_violations.extend(inter_violations);

        all_violations
    }

    /// Invalidate cached results for a specific cell
    /// (call when cell geometry changes)
    pub fn invalidate_cell(&mut self, cell_id: CellId) {
        self.cell_cache.remove(&cell_id);
    }

    /// Invalidate all cached results
    pub fn invalidate_all(&mut self) {
        self.cell_cache.clear();
    }

    /// Get cache status
    pub fn cache_stats(&self) -> HierDrcStats {
        let clean_count = self.cell_cache.values().filter(|r| r.is_clean).count();
        HierDrcStats {
            cells_cached: self.cell_cache.len(),
            cells_clean: clean_count,
            cells_with_violations: self.cell_cache.len() - clean_count,
        }
    }

    /// Collect all unique cell IDs in the hierarchy
    fn collect_unique_cells(&self, root_cell: CellId) -> Vec<CellId> {
        let mut visited = HashSet::new();
        let mut queue = vec![root_cell];

        while let Some(cell_id) = queue.pop() {
            if !visited.insert(cell_id) {
                continue;
            }
            if let Some(cell) = self.library.get(cell_id) {
                for inst in &cell.instances {
                    queue.push(inst.cell_id);
                }
            }
        }

        visited.into_iter().collect()
    }

    /// Check DRC rules within a single cell (geometry vs geometry)
    fn check_single_cell(&self, cell_id: CellId) -> CellCheckResult {
        let cell = match self.library.get(cell_id) {
            Some(c) => c,
            None => return CellCheckResult {
                cell_id,
                violations: Vec::new(),
                is_clean: true,
                rules_checked: Vec::new(),
            },
        };

        let mut violations = Vec::new();
        let mut rules_checked = Vec::new();

        for rule in &self.rules {
            rules_checked.push(rule.name.clone());

            // Get geometry on the relevant layers
            let polys_a: Vec<&DbPolygon> = cell
                .get_layer(rule.layer_a)
                .map(|lg| lg.polygons.iter().collect())
                .unwrap_or_default();

            let polys_b: Vec<&DbPolygon> = if rule.layer_a == rule.layer_b {
                polys_a.clone()
            } else {
                cell.get_layer(rule.layer_b)
                    .map(|lg| lg.polygons.iter().collect())
                    .unwrap_or_default()
            };

            // Check each pair
            match rule.check_type {
                DrcCheckType::Spacing => {
                    for (i, pa) in polys_a.iter().enumerate() {
                        let start_j = if rule.layer_a == rule.layer_b { i + 1 } else { 0 };
                        for pj in polys_b.iter().skip(start_j) {
                            if let Some(violation) = check_spacing(pa, pj, rule, cell_id) {
                                violations.push(violation);
                            }
                        }
                    }
                }
                DrcCheckType::Width => {
                    for pa in &polys_a {
                        if let Some(violation) = check_width(pa, rule, cell_id) {
                            violations.push(violation);
                        }
                    }
                }
                DrcCheckType::Enclosure => {
                    for pa in &polys_a {
                        for pb in &polys_b {
                            if let Some(violation) = check_enclosure(pa, pb, rule, cell_id) {
                                violations.push(violation);
                            }
                        }
                    }
                }
            }
        }

        let is_clean = violations.is_empty();
        CellCheckResult {
            cell_id,
            violations,
            is_clean,
            rules_checked,
        }
    }

    /// Check DRC between instances at cell boundaries
    fn check_inter_cell(&self, root_cell: CellId) -> Vec<HierViolation> {
        let mut violations = Vec::new();

        let cell = match self.library.get(root_cell) {
            Some(c) => c,
            None => return violations,
        };

        // For each pair of instances, check geometry near boundaries
        let instances = &cell.instances;
        for i in 0..instances.len() {
            for j in (i + 1)..instances.len() {
                let inst_a = &instances[i];
                let inst_b = &instances[j];

                // Get bboxes to check if instances are close enough to interact
                let bbox_a = self.instance_world_bbox(inst_a.cell_id, &inst_a.iter_transforms().next().unwrap_or(Transform::IDENTITY));
                let bbox_b = self.instance_world_bbox(inst_b.cell_id, &inst_b.iter_transforms().next().unwrap_or(Transform::IDENTITY));

                let max_spacing = self.rules.iter()
                    .map(|r| r.min_distance)
                    .max()
                    .unwrap_or(0);

                if !bbox_a.expand_by(max_spacing).intersects(&bbox_b) {
                    continue;
                }

                // Flatten geometry in the interaction zone
                let interaction_zone = bbox_a.expand_by(max_spacing).intersection(&bbox_b.expand_by(max_spacing));

                // Get flattened geometry from both instances in the interaction zone
                for transform_a in inst_a.iter_transforms() {
                    for transform_b in inst_b.iter_transforms() {
                        let flat_a = self.flatten_instance(inst_a.cell_id, &transform_a, &interaction_zone);
                        let flat_b = self.flatten_instance(inst_b.cell_id, &transform_b, &interaction_zone);

                        // Check spacing between flattened geometry
                        for rule in &self.rules {
                            if rule.check_type != DrcCheckType::Spacing {
                                continue;
                            }

                            let polys_a = flat_a.raw_polygons(rule.layer_a);
                            let polys_b = flat_b.raw_polygons(rule.layer_b);

                            for pa in &polys_a {
                                for pb in &polys_b {
                                    if let Some(v) = check_spacing(pa, pb, rule, root_cell) {
                                        let mut violation = v;
                                        violation.violation_type = ViolationType::InterCell;
                                        violations.push(violation);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        violations
    }

    /// Get world bbox for an instance
    fn instance_world_bbox(&self, cell_id: CellId, transform: &Transform) -> DbBBox {
        self.library.get(cell_id)
            .map(|c| transform.apply_bbox(c.local_bbox()))
            .unwrap_or(DbBBox::EMPTY)
    }

    /// Flatten an instance's geometry within a region
    fn flatten_instance(
        &self,
        cell_id: CellId,
        transform: &Transform,
        region: &DbBBox,
    ) -> FlattenResult {
        // Create a temporary flattener for this context
        let flattener = LazyFlatten::new(self.library);
        // The region needs to be transformed to cell-local coordinates
        // For simplicity, flatten in world coords using full hierarchy
        flattener.flatten_region(cell_id, region)
    }
}

/// Statistics for hierarchical DRC
#[derive(Clone, Debug, Default)]
pub struct HierDrcStats {
    pub cells_cached: usize,
    pub cells_clean: usize,
    pub cells_with_violations: usize,
}

/// Check spacing between two polygons
fn check_spacing(a: &DbPolygon, b: &DbPolygon, rule: &DrcRuleCheck, cell_id: CellId) -> Option<HierViolation> {
    let bbox_a = a.bbox();
    let bbox_b = b.bbox();

    // Quick rejection: if bboxes are far enough apart, no violation
    let gap_x = if bbox_a.max.x < bbox_b.min.x {
        bbox_b.min.x - bbox_a.max.x
    } else if bbox_b.max.x < bbox_a.min.x {
        bbox_a.min.x - bbox_b.max.x
    } else {
        0 // Overlapping in X
    };

    let gap_y = if bbox_a.max.y < bbox_b.min.y {
        bbox_b.min.y - bbox_a.max.y
    } else if bbox_b.max.y < bbox_a.min.y {
        bbox_a.min.y - bbox_b.max.y
    } else {
        0 // Overlapping in Y
    };

    // Manhattan distance between bboxes
    let bbox_dist = gap_x.max(0) + gap_y.max(0);

    // If bbox distance exceeds rule, no violation possible
    if bbox_dist >= rule.min_distance {
        return None;
    }

    // If bboxes overlap, there might be an issue (but shapes could still be spaced)
    // For rectilinear shapes, use edge-based distance
    let actual_dist = if gap_x >= 0 && gap_y >= 0 {
        // Both non-overlapping: actual distance is at least bbox distance
        // For exact check, compute edge-to-edge distance
        // Using bbox distance as conservative estimate
        bbox_dist
    } else if gap_x > 0 {
        gap_x
    } else if gap_y > 0 {
        gap_y
    } else {
        // Overlapping: distance is 0
        0
    };

    if actual_dist < rule.min_distance {
        let violation_bbox = bbox_a.union(&bbox_b);
        Some(HierViolation {
            rule: rule.clone(),
            location: violation_bbox,
            severity: ViolationSeverity::Error,
            cell_id,
            violation_type: ViolationType::IntraCell,
        })
    } else {
        None
    }
}

/// Check minimum width of a polygon
fn check_width(poly: &DbPolygon, rule: &DrcRuleCheck, cell_id: CellId) -> Option<HierViolation> {
    let bbox = poly.bbox();
    let width = bbox.width().min(bbox.height());

    if width < rule.min_distance {
        Some(HierViolation {
            rule: rule.clone(),
            location: bbox,
            severity: ViolationSeverity::Error,
            cell_id,
            violation_type: ViolationType::IntraCell,
        })
    } else {
        None
    }
}

/// Check enclosure of polygon a by polygon b
fn check_enclosure(inner: &DbPolygon, outer: &DbPolygon, rule: &DrcRuleCheck, cell_id: CellId) -> Option<HierViolation> {
    let inner_bbox = inner.bbox();
    let outer_bbox = outer.bbox();

    // Check if inner bbox is contained with sufficient margin
    let margin_left = inner_bbox.min.x - outer_bbox.min.x;
    let margin_right = outer_bbox.max.x - inner_bbox.max.x;
    let margin_bottom = inner_bbox.min.y - outer_bbox.min.y;
    let margin_top = outer_bbox.max.y - inner_bbox.max.y;

    let min_margin = margin_left.min(margin_right).min(margin_bottom).min(margin_top);

    if min_margin < rule.min_distance {
        Some(HierViolation {
            rule: rule.clone(),
            location: inner_bbox.union(&outer_bbox),
            severity: ViolationSeverity::Warning,
            cell_id,
            violation_type: ViolationType::IntraCell,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semiconductor::cell::CellInstance;

    #[test]
    fn test_hier_drc_clean_cell() {
        // H₀ verification: Clean cell produces no violations

        let mut lib = CellLibrary::new("test");
        let cell_id = lib.create_cell("CLEAN");
        // Two shapes on layer 1 with 200nm spacing (rule requires 100nm)
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        );
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(300, 0), DbCoord::new(400, 100)),
        );

        let rules = vec![DrcRuleCheck {
            name: "M1.S.1".to_string(),
            layer_a: LayerId::new(1, 0),
            layer_b: LayerId::new(1, 0),
            min_distance: 100,
            check_type: DrcCheckType::Spacing,
        }];

        let mut drc = HierDrc::new(&lib, rules);
        let violations = drc.check_cell(cell_id);

        assert!(violations.is_empty(), "Clean cell should have no violations");
        assert!(drc.cell_cache[&cell_id].is_clean);
    }

    #[test]
    fn test_hier_drc_spacing_violation() {
        // Two shapes too close together

        let mut lib = CellLibrary::new("test");
        let cell_id = lib.create_cell("VIOLATING");
        // 50nm spacing (rule requires 100nm)
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        );
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(150, 0), DbCoord::new(250, 100)),
        );

        let rules = vec![DrcRuleCheck {
            name: "M1.S.1".to_string(),
            layer_a: LayerId::new(1, 0),
            layer_b: LayerId::new(1, 0),
            min_distance: 100,
            check_type: DrcCheckType::Spacing,
        }];

        let mut drc = HierDrc::new(&lib, rules);
        let violations = drc.check_cell(cell_id);

        assert_eq!(violations.len(), 1, "Should find one spacing violation");
        assert_eq!(violations[0].violation_type, ViolationType::IntraCell);
    }

    #[test]
    fn test_hier_drc_width_violation() {
        let mut lib = CellLibrary::new("test");
        let cell_id = lib.create_cell("NARROW");
        // 50nm wide shape (rule requires 80nm)
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(50, 200)),
        );

        let rules = vec![DrcRuleCheck {
            name: "M1.W.1".to_string(),
            layer_a: LayerId::new(1, 0),
            layer_b: LayerId::new(1, 0),
            min_distance: 80,
            check_type: DrcCheckType::Width,
        }];

        let mut drc = HierDrc::new(&lib, rules);
        let violations = drc.check_cell(cell_id);

        assert_eq!(violations.len(), 1, "Should find one width violation");
    }

    #[test]
    fn test_hier_drc_cache_reuse() {
        // Check that identical cells are only checked once

        let mut lib = CellLibrary::new("test");

        // Clean leaf cell
        let leaf_id = lib.create_cell("LEAF");
        lib.get_mut(leaf_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        );

        // Top cell with two instances of leaf (far apart)
        let top_id = lib.create_cell("TOP");
        lib.get_mut(top_id).unwrap().add_instance(
            CellInstance::new(leaf_id, Transform::IDENTITY),
        );
        lib.get_mut(top_id).unwrap().add_instance(
            CellInstance::new(leaf_id, Transform::new(DbCoord::new(500, 0))),
        );

        let rules = vec![DrcRuleCheck {
            name: "M1.S.1".to_string(),
            layer_a: LayerId::new(1, 0),
            layer_b: LayerId::new(1, 0),
            min_distance: 100,
            check_type: DrcCheckType::Spacing,
        }];

        let mut drc = HierDrc::new(&lib, rules);
        let violations = drc.check_cell(top_id);

        assert!(violations.is_empty(), "No violations in clean design");

        // Both leaf and top should be cached
        let stats = drc.cache_stats();
        assert_eq!(stats.cells_cached, 2, "Both cells should be cached");
        assert_eq!(stats.cells_clean, 2, "Both should be clean");
    }

    #[test]
    fn test_hier_drc_invalidation() {
        let mut lib = CellLibrary::new("test");
        let cell_id = lib.create_cell("CELL");
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        );

        let rules = vec![DrcRuleCheck {
            name: "M1.W.1".to_string(),
            layer_a: LayerId::new(1, 0),
            layer_b: LayerId::new(1, 0),
            min_distance: 50,
            check_type: DrcCheckType::Width,
        }];

        let mut drc = HierDrc::new(&lib, rules);
        let _violations = drc.check_cell(cell_id);
        assert_eq!(drc.cache_stats().cells_cached, 1);

        drc.invalidate_cell(cell_id);
        assert_eq!(drc.cache_stats().cells_cached, 0);
    }

    #[test]
    fn test_hier_drc_enclosure() {
        let mut lib = CellLibrary::new("test");
        let cell_id = lib.create_cell("ENCL");

        // Inner polygon on layer 1
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(10, 10), DbCoord::new(90, 90)),
        );
        // Outer polygon on layer 2 — only 10nm enclosure (needs 20nm)
        lib.get_mut(cell_id).unwrap().add_polygon(
            LayerId::new(2, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        );

        let rules = vec![DrcRuleCheck {
            name: "M1.E.1".to_string(),
            layer_a: LayerId::new(1, 0),
            layer_b: LayerId::new(2, 0),
            min_distance: 20,
            check_type: DrcCheckType::Enclosure,
        }];

        let mut drc = HierDrc::new(&lib, rules);
        let violations = drc.check_cell(cell_id);

        assert_eq!(violations.len(), 1, "Should find enclosure violation");
    }
}
