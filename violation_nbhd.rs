// DRC Violation Neighborhood
// SEED C3: ViolationNbhd - spatial clustering of DRC violations
//
// H₀: ViolationNbhd correctly groups violations within interaction distance
//
// THREE INSIGHTS - Insight #1: Sub-Linear DRC (continued)
//
// DRC violations cluster spatially - a problem in one area often causes
// multiple related violations. Grouping violations by neighborhood:
// 1. Reduces visual clutter in the UI
// 2. Enables focused repair (fix one area at a time)
// 3. Supports incremental re-check (only re-verify affected neighborhoods)
//
// A violation neighborhood is defined by:
// - A center point (centroid of violations)
// - A bounding box containing all violations
// - An interaction radius (violations within this distance are related)

use std::collections::{HashMap, HashSet};
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::layer_stack::{ProcessLayerId, DrcRuleType};

/// Unique identifier for a DRC violation
pub type ViolationId = u64;

/// Severity of a DRC violation
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum ViolationSeverity {
    Warning,    // May cause yield loss
    Error,      // Will cause chip failure
    Critical,   // Catastrophic - affects multiple devices
}

/// A single DRC violation
#[derive(Clone, Debug)]
pub struct DrcViolation {
    pub id: ViolationId,
    /// Rule that was violated
    pub rule_name: String,
    pub rule_type: DrcRuleType,
    /// Layer(s) involved
    pub layer: ProcessLayerId,
    pub layer2: Option<ProcessLayerId>,
    /// Location of violation
    pub bbox: DbBBox,
    /// Measured value vs required
    pub measured_value: i64,
    pub required_value: i64,
    /// Severity
    pub severity: ViolationSeverity,
    /// Geometry IDs involved (for highlighting)
    pub geometry_ids: Vec<u64>,
}

impl DrcViolation {
    pub fn new(
        id: ViolationId,
        rule_name: impl Into<String>,
        rule_type: DrcRuleType,
        layer: ProcessLayerId,
        bbox: DbBBox,
    ) -> Self {
        Self {
            id,
            rule_name: rule_name.into(),
            rule_type,
            layer,
            layer2: None,
            bbox,
            measured_value: 0,
            required_value: 0,
            severity: ViolationSeverity::Error,
            geometry_ids: Vec::new(),
        }
    }

    pub fn with_values(mut self, measured: i64, required: i64) -> Self {
        self.measured_value = measured;
        self.required_value = required;
        self
    }

    pub fn with_severity(mut self, severity: ViolationSeverity) -> Self {
        self.severity = severity;
        self
    }

    pub fn with_geometries(mut self, ids: Vec<u64>) -> Self {
        self.geometry_ids = ids;
        self
    }

    /// Center point of the violation
    pub fn center(&self) -> DbCoord {
        self.bbox.center()
    }

    /// How much does this violate the rule? (negative = violation)
    pub fn margin(&self) -> i64 {
        self.measured_value - self.required_value
    }
}

/// A neighborhood of related violations
#[derive(Clone, Debug)]
pub struct ViolationNeighborhood {
    pub id: u64,
    /// Violations in this neighborhood
    pub violations: Vec<ViolationId>,
    /// Bounding box of all violations
    pub bbox: DbBBox,
    /// Centroid of violations
    pub centroid: DbCoord,
    /// Worst severity in neighborhood
    pub worst_severity: ViolationSeverity,
    /// Count by rule type
    pub by_rule_type: HashMap<DrcRuleType, usize>,
}

impl ViolationNeighborhood {
    fn new(id: u64) -> Self {
        Self {
            id,
            violations: Vec::new(),
            bbox: DbBBox::EMPTY,
            centroid: DbCoord::ORIGIN,
            worst_severity: ViolationSeverity::Warning,
            by_rule_type: HashMap::new(),
        }
    }

    fn add_violation(&mut self, violation: &DrcViolation) {
        self.violations.push(violation.id);
        self.bbox = self.bbox.union(&violation.bbox);

        if violation.severity > self.worst_severity {
            self.worst_severity = violation.severity;
        }

        *self.by_rule_type.entry(violation.rule_type).or_insert(0) += 1;
    }

    fn finalize(&mut self, violations: &HashMap<ViolationId, DrcViolation>) {
        if self.violations.is_empty() {
            return;
        }

        // Compute centroid
        let mut sum_x: i128 = 0;
        let mut sum_y: i128 = 0;
        let mut count = 0;

        for &vid in &self.violations {
            if let Some(v) = violations.get(&vid) {
                let c = v.center();
                sum_x += c.x as i128;
                sum_y += c.y as i128;
                count += 1;
            }
        }

        if count > 0 {
            self.centroid = DbCoord::new(
                (sum_x / count as i128) as i64,
                (sum_y / count as i128) as i64,
            );
        }
    }

    /// Number of violations
    pub fn count(&self) -> usize {
        self.violations.len()
    }
}

/// Manager for DRC violations and their neighborhoods
#[derive(Clone, Debug, Default)]
pub struct ViolationManager {
    /// All violations
    violations: HashMap<ViolationId, DrcViolation>,
    /// Neighborhoods
    neighborhoods: Vec<ViolationNeighborhood>,
    /// Violation to neighborhood mapping
    violation_to_nbhd: HashMap<ViolationId, u64>,
    /// Next violation ID
    next_id: ViolationId,
    /// Interaction radius for neighborhood clustering
    interaction_radius: i64,
}

impl ViolationManager {
    pub fn new(interaction_radius: i64) -> Self {
        Self {
            violations: HashMap::new(),
            neighborhoods: Vec::new(),
            violation_to_nbhd: HashMap::new(),
            next_id: 0,
            interaction_radius,
        }
    }

    /// Add a violation and return its ID
    pub fn add_violation(&mut self, mut violation: DrcViolation) -> ViolationId {
        let id = self.next_id;
        self.next_id += 1;
        violation.id = id;
        self.violations.insert(id, violation);
        id
    }

    /// Get violation by ID
    pub fn get(&self, id: ViolationId) -> Option<&DrcViolation> {
        self.violations.get(&id)
    }

    /// Total violation count
    pub fn violation_count(&self) -> usize {
        self.violations.len()
    }

    /// Neighborhood count
    pub fn neighborhood_count(&self) -> usize {
        self.neighborhoods.len()
    }

    /// Cluster violations into neighborhoods using union-find
    pub fn cluster_neighborhoods(&mut self) {
        if self.violations.is_empty() {
            return;
        }

        // Build spatial index for violations
        let violation_ids: Vec<_> = self.violations.keys().copied().collect();
        let n = violation_ids.len();

        // Union-find parent array
        let mut parent: Vec<usize> = (0..n).collect();

        fn find(parent: &mut [usize], i: usize) -> usize {
            if parent[i] != i {
                parent[i] = find(parent, parent[i]);
            }
            parent[i]
        }

        fn union(parent: &mut [usize], i: usize, j: usize) {
            let pi = find(parent, i);
            let pj = find(parent, j);
            if pi != pj {
                parent[pi] = pj;
            }
        }

        // Find violations within interaction radius
        // O(n²) but violations are typically sparse
        let radius_sq = (self.interaction_radius as i128) * (self.interaction_radius as i128);

        for i in 0..n {
            for j in (i + 1)..n {
                let vi = &self.violations[&violation_ids[i]];
                let vj = &self.violations[&violation_ids[j]];

                // Check if bboxes are within interaction radius
                let expanded_i = vi.bbox.expand_by(self.interaction_radius);
                if expanded_i.intersects(&vj.bbox) {
                    // More precise: check center distance
                    let dist_sq = vi.center().distance_squared(vj.center());
                    if dist_sq <= radius_sq * 4 {  // 2x radius for bbox centers
                        union(&mut parent, i, j);
                    }
                }
            }
        }

        // Group violations by root
        let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
        for i in 0..n {
            let root = find(&mut parent, i);
            groups.entry(root).or_default().push(i);
        }

        // Create neighborhoods
        self.neighborhoods.clear();
        self.violation_to_nbhd.clear();

        for (nbhd_id, (_root, indices)) in groups.into_iter().enumerate() {
            let mut nbhd = ViolationNeighborhood::new(nbhd_id as u64);

            for &idx in &indices {
                let vid = violation_ids[idx];
                if let Some(v) = self.violations.get(&vid) {
                    nbhd.add_violation(v);
                    self.violation_to_nbhd.insert(vid, nbhd_id as u64);
                }
            }

            nbhd.finalize(&self.violations);
            self.neighborhoods.push(nbhd);
        }

        // Sort neighborhoods by severity (worst first), then by count
        self.neighborhoods.sort_by(|a, b| {
            b.worst_severity.cmp(&a.worst_severity)
                .then_with(|| b.count().cmp(&a.count()))
        });
    }

    /// Get all neighborhoods
    pub fn neighborhoods(&self) -> &[ViolationNeighborhood] {
        &self.neighborhoods
    }

    /// Get neighborhood for a violation
    pub fn neighborhood_for(&self, vid: ViolationId) -> Option<&ViolationNeighborhood> {
        self.violation_to_nbhd.get(&vid)
            .and_then(|&nbhd_id| {
                self.neighborhoods.iter().find(|n| n.id == nbhd_id)
            })
    }

    /// Get violations in a region
    pub fn violations_in_region(&self, region: &DbBBox) -> Vec<&DrcViolation> {
        self.violations
            .values()
            .filter(|v| v.bbox.intersects(region))
            .collect()
    }

    /// Get violations by severity
    pub fn violations_by_severity(&self, severity: ViolationSeverity) -> Vec<&DrcViolation> {
        self.violations
            .values()
            .filter(|v| v.severity == severity)
            .collect()
    }

    /// Summary statistics
    pub fn stats(&self) -> ViolationStats {
        let mut by_severity = HashMap::new();
        let mut by_rule_type = HashMap::new();

        for v in self.violations.values() {
            *by_severity.entry(v.severity).or_insert(0) += 1;
            *by_rule_type.entry(v.rule_type).or_insert(0) += 1;
        }

        ViolationStats {
            total_violations: self.violations.len(),
            total_neighborhoods: self.neighborhoods.len(),
            by_severity,
            by_rule_type,
        }
    }

    /// Clear all violations and neighborhoods
    pub fn clear(&mut self) {
        self.violations.clear();
        self.neighborhoods.clear();
        self.violation_to_nbhd.clear();
        self.next_id = 0;
    }
}

/// Statistics about violations
#[derive(Clone, Debug)]
pub struct ViolationStats {
    pub total_violations: usize,
    pub total_neighborhoods: usize,
    pub by_severity: HashMap<ViolationSeverity, usize>,
    pub by_rule_type: HashMap<DrcRuleType, usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_violation(x: i64, y: i64, rule_type: DrcRuleType) -> DrcViolation {
        DrcViolation::new(
            0,  // Will be assigned by manager
            format!("TEST.{:?}", rule_type),
            rule_type,
            ProcessLayerId::METAL1,
            DbBBox::from_corners(
                DbCoord::new(x, y),
                DbCoord::new(x + 100, y + 100),
            ),
        )
    }

    #[test]
    fn test_violation_clustering() {
        // H₀ verification: ViolationNbhd correctly groups violations within interaction distance

        let mut mgr = ViolationManager::new(500);  // 500 DBU interaction radius

        // Cluster 1: Three violations close together
        mgr.add_violation(make_violation(0, 0, DrcRuleType::MinSpacing));
        mgr.add_violation(make_violation(200, 0, DrcRuleType::MinSpacing));
        mgr.add_violation(make_violation(100, 200, DrcRuleType::MinWidth));

        // Cluster 2: Two violations far from cluster 1
        mgr.add_violation(make_violation(10000, 10000, DrcRuleType::MinSpacing));
        mgr.add_violation(make_violation(10200, 10000, DrcRuleType::MinSpacing));

        // Isolated violation
        mgr.add_violation(make_violation(50000, 50000, DrcRuleType::MinArea));

        mgr.cluster_neighborhoods();

        assert_eq!(mgr.violation_count(), 6);
        assert_eq!(mgr.neighborhood_count(), 3, "Should have 3 neighborhoods");

        // Find the neighborhoods by size
        let nbhds = mgr.neighborhoods();
        let sizes: Vec<_> = nbhds.iter().map(|n| n.count()).collect();

        assert!(sizes.contains(&3), "Should have a neighborhood with 3 violations");
        assert!(sizes.contains(&2), "Should have a neighborhood with 2 violations");
        assert!(sizes.contains(&1), "Should have a neighborhood with 1 violation");
    }

    #[test]
    fn test_neighborhood_bbox() {
        let mut mgr = ViolationManager::new(1000);

        mgr.add_violation(make_violation(0, 0, DrcRuleType::MinSpacing));
        mgr.add_violation(make_violation(500, 500, DrcRuleType::MinSpacing));

        mgr.cluster_neighborhoods();

        let nbhd = &mgr.neighborhoods()[0];
        assert_eq!(nbhd.count(), 2);

        // Bbox should encompass both violations
        assert!(nbhd.bbox.contains_point(DbCoord::new(50, 50)));
        assert!(nbhd.bbox.contains_point(DbCoord::new(550, 550)));
    }

    #[test]
    fn test_severity_sorting() {
        let mut mgr = ViolationManager::new(100);

        // Add violations with different severities in separate neighborhoods
        let mut v1 = make_violation(0, 0, DrcRuleType::MinSpacing);
        v1.severity = ViolationSeverity::Warning;
        mgr.add_violation(v1);

        let mut v2 = make_violation(10000, 0, DrcRuleType::MinSpacing);
        v2.severity = ViolationSeverity::Critical;
        mgr.add_violation(v2);

        let mut v3 = make_violation(20000, 0, DrcRuleType::MinSpacing);
        v3.severity = ViolationSeverity::Error;
        mgr.add_violation(v3);

        mgr.cluster_neighborhoods();

        // Should be sorted: Critical, Error, Warning
        let nbhds = mgr.neighborhoods();
        assert_eq!(nbhds[0].worst_severity, ViolationSeverity::Critical);
        assert_eq!(nbhds[1].worst_severity, ViolationSeverity::Error);
        assert_eq!(nbhds[2].worst_severity, ViolationSeverity::Warning);
    }

    #[test]
    fn test_violations_in_region() {
        let mut mgr = ViolationManager::new(100);

        mgr.add_violation(make_violation(0, 0, DrcRuleType::MinSpacing));
        mgr.add_violation(make_violation(1000, 1000, DrcRuleType::MinSpacing));
        mgr.add_violation(make_violation(2000, 2000, DrcRuleType::MinSpacing));

        let region = DbBBox::from_corners(
            DbCoord::new(500, 500),
            DbCoord::new(1500, 1500),
        );

        let in_region = mgr.violations_in_region(&region);
        assert_eq!(in_region.len(), 1);
    }

    #[test]
    fn test_stats() {
        let mut mgr = ViolationManager::new(100);

        let mut v1 = make_violation(0, 0, DrcRuleType::MinSpacing);
        v1.severity = ViolationSeverity::Error;
        mgr.add_violation(v1);

        let mut v2 = make_violation(1000, 0, DrcRuleType::MinWidth);
        v2.severity = ViolationSeverity::Error;
        mgr.add_violation(v2);

        let mut v3 = make_violation(2000, 0, DrcRuleType::MinSpacing);
        v3.severity = ViolationSeverity::Warning;
        mgr.add_violation(v3);

        mgr.cluster_neighborhoods();

        let stats = mgr.stats();
        assert_eq!(stats.total_violations, 3);
        assert_eq!(stats.by_severity[&ViolationSeverity::Error], 2);
        assert_eq!(stats.by_severity[&ViolationSeverity::Warning], 1);
        assert_eq!(stats.by_rule_type[&DrcRuleType::MinSpacing], 2);
        assert_eq!(stats.by_rule_type[&DrcRuleType::MinWidth], 1);
    }
}
