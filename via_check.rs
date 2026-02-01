// Via Enclosure and Alignment Check
// SEED F4: ViaCheck - verify via enclosure by metal and alignment rules
//
// H₀: ViaCheck correctly identifies via enclosure violations
//
// Vias connect metal layers vertically. Foundries require:
// 1. Minimum via size (width and height)
// 2. Minimum enclosure by both the upper and lower metal layers
// 3. Alignment to grid (optional)
// 4. Minimum via-to-via spacing
//
// These checks are distinct from general DRC because they involve
// three layers (via, metal_above, metal_below) simultaneously.

use std::collections::HashMap;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;

/// Via rule definition
#[derive(Clone, Debug)]
pub struct ViaRule {
    /// Rule name (e.g., "V1.E.1")
    pub name: String,
    /// Via layer
    pub via_layer: LayerId,
    /// Metal layer above
    pub metal_above: LayerId,
    /// Metal layer below
    pub metal_below: LayerId,
    /// Minimum via width
    pub min_width: i64,
    /// Minimum via height
    pub min_height: i64,
    /// Minimum enclosure by metal above
    pub min_enclosure_above: i64,
    /// Minimum enclosure by metal below
    pub min_enclosure_below: i64,
    /// Minimum via-to-via spacing
    pub min_spacing: i64,
}

/// A via violation
#[derive(Clone, Debug)]
pub struct ViaViolation {
    /// Rule that was violated
    pub rule_name: String,
    /// Via polygon index
    pub via_index: usize,
    /// Type of violation
    pub violation_type: ViaViolationType,
    /// Location of violation
    pub location: DbBBox,
    /// Actual measured value
    pub actual: i64,
    /// Required minimum value
    pub required: i64,
}

/// Types of via violations
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViaViolationType {
    /// Via is too narrow
    WidthTooSmall,
    /// Via is too short
    HeightTooSmall,
    /// Insufficient enclosure by metal above
    EnclosureAbove,
    /// Insufficient enclosure by metal below
    EnclosureBelow,
    /// Via-to-via spacing too small
    SpacingTooSmall,
    /// Via not enclosed by any metal above
    NoMetalAbove,
    /// Via not enclosed by any metal below
    NoMetalBelow,
}

/// Input for via checking
pub struct ViaCheckInput {
    /// Polygons per layer
    pub layers: HashMap<LayerId, Vec<DbPolygon>>,
}

/// Result of via checking
#[derive(Clone, Debug, Default)]
pub struct ViaCheckResult {
    /// All violations found
    pub violations: Vec<ViaViolation>,
    /// Number of vias checked
    pub vias_checked: usize,
    /// Number of clean vias
    pub vias_clean: usize,
}

/// Run via checks
pub fn check_vias(
    input: &ViaCheckInput,
    rules: &[ViaRule],
) -> ViaCheckResult {
    let mut result = ViaCheckResult::default();

    for rule in rules {
        let via_polys = match input.layers.get(&rule.via_layer) {
            Some(p) => p,
            None => continue,
        };
        let above_polys = input.layers.get(&rule.metal_above);
        let below_polys = input.layers.get(&rule.metal_below);

        // Precompute bboxes for metal layers
        let above_bboxes: Vec<DbBBox> = above_polys
            .map(|polys| polys.iter().map(|p| p.bbox()).collect())
            .unwrap_or_default();
        let below_bboxes: Vec<DbBBox> = below_polys
            .map(|polys| polys.iter().map(|p| p.bbox()).collect())
            .unwrap_or_default();

        for (vi, via_poly) in via_polys.iter().enumerate() {
            let via_bbox = via_poly.bbox();
            let via_w = via_bbox.width();
            let via_h = via_bbox.height();
            let mut via_clean = true;

            result.vias_checked += 1;

            // Check minimum width
            if via_w < rule.min_width {
                result.violations.push(ViaViolation {
                    rule_name: rule.name.clone(),
                    via_index: vi,
                    violation_type: ViaViolationType::WidthTooSmall,
                    location: via_bbox,
                    actual: via_w,
                    required: rule.min_width,
                });
                via_clean = false;
            }

            // Check minimum height
            if via_h < rule.min_height {
                result.violations.push(ViaViolation {
                    rule_name: rule.name.clone(),
                    via_index: vi,
                    violation_type: ViaViolationType::HeightTooSmall,
                    location: via_bbox,
                    actual: via_h,
                    required: rule.min_height,
                });
                via_clean = false;
            }

            // Check enclosure by metal above
            let encl_above = best_enclosure(&via_bbox, &above_bboxes);
            match encl_above {
                None => {
                    result.violations.push(ViaViolation {
                        rule_name: rule.name.clone(),
                        via_index: vi,
                        violation_type: ViaViolationType::NoMetalAbove,
                        location: via_bbox,
                        actual: 0,
                        required: rule.min_enclosure_above,
                    });
                    via_clean = false;
                }
                Some(encl) if encl < rule.min_enclosure_above => {
                    result.violations.push(ViaViolation {
                        rule_name: rule.name.clone(),
                        via_index: vi,
                        violation_type: ViaViolationType::EnclosureAbove,
                        location: via_bbox,
                        actual: encl,
                        required: rule.min_enclosure_above,
                    });
                    via_clean = false;
                }
                _ => {}
            }

            // Check enclosure by metal below
            let encl_below = best_enclosure(&via_bbox, &below_bboxes);
            match encl_below {
                None => {
                    result.violations.push(ViaViolation {
                        rule_name: rule.name.clone(),
                        via_index: vi,
                        violation_type: ViaViolationType::NoMetalBelow,
                        location: via_bbox,
                        actual: 0,
                        required: rule.min_enclosure_below,
                    });
                    via_clean = false;
                }
                Some(encl) if encl < rule.min_enclosure_below => {
                    result.violations.push(ViaViolation {
                        rule_name: rule.name.clone(),
                        via_index: vi,
                        violation_type: ViaViolationType::EnclosureBelow,
                        location: via_bbox,
                        actual: encl,
                        required: rule.min_enclosure_below,
                    });
                    via_clean = false;
                }
                _ => {}
            }

            // Check via-to-via spacing
            for (vj, other_via) in via_polys.iter().enumerate() {
                if vj <= vi {
                    continue;
                }
                let other_bbox = other_via.bbox();
                let spacing = bbox_spacing(&via_bbox, &other_bbox);
                if spacing < rule.min_spacing {
                    result.violations.push(ViaViolation {
                        rule_name: rule.name.clone(),
                        via_index: vi,
                        violation_type: ViaViolationType::SpacingTooSmall,
                        location: via_bbox.union(&other_bbox),
                        actual: spacing,
                        required: rule.min_spacing,
                    });
                    via_clean = false;
                }
            }

            if via_clean {
                result.vias_clean += 1;
            }
        }
    }

    result
}

/// Find the best (maximum) minimum enclosure of `inner` by any of the `outers`.
/// Returns None if no outer contains inner.
fn best_enclosure(inner: &DbBBox, outers: &[DbBBox]) -> Option<i64> {
    let mut best: Option<i64> = None;

    for outer in outers {
        if !outer.contains_bbox(inner) {
            continue;
        }
        let encl = min_enclosure(inner, outer);
        match best {
            None => best = Some(encl),
            Some(prev) if encl > prev => best = Some(encl),
            _ => {}
        }
    }

    // If no outer fully contains inner, find the one with the most overlap
    // and report the minimum margin (which will be negative for violations)
    if best.is_none() {
        for outer in outers {
            if outer.intersects(inner) {
                let encl = min_enclosure(inner, outer);
                match best {
                    None => best = Some(encl),
                    Some(prev) if encl > prev => best = Some(encl),
                    _ => {}
                }
            }
        }
    }

    best
}

/// Compute minimum enclosure of inner bbox by outer bbox.
/// Returns the minimum margin on any side. Negative means insufficient.
fn min_enclosure(inner: &DbBBox, outer: &DbBBox) -> i64 {
    let left = inner.min.x - outer.min.x;
    let right = outer.max.x - inner.max.x;
    let bottom = inner.min.y - outer.min.y;
    let top = outer.max.y - inner.max.y;
    left.min(right).min(bottom).min(top)
}

/// Compute spacing between two bboxes (0 if overlapping)
fn bbox_spacing(a: &DbBBox, b: &DbBBox) -> i64 {
    let gap_x = if a.max.x <= b.min.x {
        b.min.x - a.max.x
    } else if b.max.x <= a.min.x {
        a.min.x - b.max.x
    } else {
        0
    };

    let gap_y = if a.max.y <= b.min.y {
        b.min.y - a.max.y
    } else if b.max.y <= a.min.y {
        a.min.y - b.max.y
    } else {
        0
    };

    // For non-overlapping bboxes, spacing is max of the two gaps
    // For overlapping, spacing is 0
    if gap_x > 0 && gap_y > 0 {
        // Corner-to-corner: use Manhattan distance
        gap_x + gap_y
    } else {
        gap_x.max(gap_y).max(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_default_rule() -> ViaRule {
        ViaRule {
            name: "V1".to_string(),
            via_layer: LayerId::new(10, 0),
            metal_above: LayerId::new(2, 0),
            metal_below: LayerId::new(1, 0),
            min_width: 50,
            min_height: 50,
            min_enclosure_above: 20,
            min_enclosure_below: 20,
            min_spacing: 100,
        }
    }

    #[test]
    fn test_clean_via() {
        // H₀ verification: Well-enclosed via with proper size → no violations

        let mut layers = HashMap::new();
        // Via: 50x50 at center
        layers.insert(LayerId::new(10, 0), vec![
            DbPolygon::rect(DbCoord::new(100, 100), DbCoord::new(150, 150)),
        ]);
        // Metal above: large rectangle enclosing via with 50nm margin
        layers.insert(LayerId::new(2, 0), vec![
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(200, 200)),
        ]);
        // Metal below: large rectangle
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(200, 200)),
        ]);

        let input = ViaCheckInput { layers };
        let result = check_vias(&input, &[make_default_rule()]);

        assert!(result.violations.is_empty(), "Clean via should have no violations");
        assert_eq!(result.vias_checked, 1);
        assert_eq!(result.vias_clean, 1);
    }

    #[test]
    fn test_via_too_small() {
        let mut layers = HashMap::new();
        // Via: 30x30 (needs 50x50)
        layers.insert(LayerId::new(10, 0), vec![
            DbPolygon::rect(DbCoord::new(100, 100), DbCoord::new(130, 130)),
        ]);
        layers.insert(LayerId::new(2, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(300, 300)),
        ]);
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(300, 300)),
        ]);

        let input = ViaCheckInput { layers };
        let result = check_vias(&input, &[make_default_rule()]);

        let size_violations: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ViaViolationType::WidthTooSmall
                     || v.violation_type == ViaViolationType::HeightTooSmall)
            .collect();
        assert_eq!(size_violations.len(), 2, "Width and height both too small");
    }

    #[test]
    fn test_insufficient_enclosure() {
        let mut layers = HashMap::new();
        // Via: 50x50
        layers.insert(LayerId::new(10, 0), vec![
            DbPolygon::rect(DbCoord::new(100, 100), DbCoord::new(150, 150)),
        ]);
        // Metal above: only 10nm enclosure on left (needs 20nm)
        layers.insert(LayerId::new(2, 0), vec![
            DbPolygon::rect(DbCoord::new(90, 50), DbCoord::new(200, 200)),
        ]);
        // Metal below: proper enclosure
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(200, 200)),
        ]);

        let input = ViaCheckInput { layers };
        let result = check_vias(&input, &[make_default_rule()]);

        let encl_violations: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ViaViolationType::EnclosureAbove)
            .collect();
        assert_eq!(encl_violations.len(), 1, "Should find enclosure violation above");
        assert_eq!(encl_violations[0].actual, 10);
        assert_eq!(encl_violations[0].required, 20);
    }

    #[test]
    fn test_no_metal_above() {
        let mut layers = HashMap::new();
        layers.insert(LayerId::new(10, 0), vec![
            DbPolygon::rect(DbCoord::new(100, 100), DbCoord::new(150, 150)),
        ]);
        // No metal above layer at all
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(200, 200)),
        ]);

        let input = ViaCheckInput { layers };
        let result = check_vias(&input, &[make_default_rule()]);

        let no_metal: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ViaViolationType::NoMetalAbove)
            .collect();
        assert_eq!(no_metal.len(), 1);
    }

    #[test]
    fn test_via_spacing() {
        let mut layers = HashMap::new();
        // Two vias 50nm apart (needs 100nm)
        layers.insert(LayerId::new(10, 0), vec![
            DbPolygon::rect(DbCoord::new(100, 100), DbCoord::new(150, 150)),
            DbPolygon::rect(DbCoord::new(200, 100), DbCoord::new(250, 150)),
        ]);
        layers.insert(LayerId::new(2, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(400, 400)),
        ]);
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(400, 400)),
        ]);

        let input = ViaCheckInput { layers };
        let result = check_vias(&input, &[make_default_rule()]);

        let spacing_violations: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ViaViolationType::SpacingTooSmall)
            .collect();
        assert_eq!(spacing_violations.len(), 1, "Should find spacing violation");
        assert_eq!(spacing_violations[0].actual, 50);
    }

    #[test]
    fn test_empty_input() {
        let input = ViaCheckInput { layers: HashMap::new() };
        let result = check_vias(&input, &[make_default_rule()]);
        assert!(result.violations.is_empty());
        assert_eq!(result.vias_checked, 0);
    }

    #[test]
    fn test_multiple_enclosing_metals() {
        // Via enclosed by multiple metals — best enclosure should be used
        let mut layers = HashMap::new();
        layers.insert(LayerId::new(10, 0), vec![
            DbPolygon::rect(DbCoord::new(100, 100), DbCoord::new(150, 150)),
        ]);
        // Two metal-above polygons: one tight, one generous
        layers.insert(LayerId::new(2, 0), vec![
            DbPolygon::rect(DbCoord::new(95, 95), DbCoord::new(155, 155)),  // 5nm enclosure
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(200, 200)),  // 50nm enclosure
        ]);
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(200, 200)),
        ]);

        let input = ViaCheckInput { layers };
        let result = check_vias(&input, &[make_default_rule()]);

        // The best enclosure is 50nm (from second metal), which passes the 20nm rule
        let encl_violations: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ViaViolationType::EnclosureAbove)
            .collect();
        assert!(encl_violations.is_empty(),
            "Best enclosure (50nm) should pass 20nm rule");
    }
}
