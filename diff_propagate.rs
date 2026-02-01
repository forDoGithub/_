// Differential Propagation through Instance Hierarchy
// SEED E3: DiffPropagate - O(1) average propagation of cell changes
//
// H₀: DiffPropagate correctly identifies all affected instances when a cell changes
//
// THREE INSIGHTS - Insight #3: Differential Hierarchy (continued)
//
// When a cell is modified, all its instances are affected. But we don't need
// to re-process everything - just propagate the DIFF:
//
// 1. Cell LEAF modified → CellDiff created
// 2. Find all instances of LEAF in the tree
// 3. Transform the diff's affected_bbox to each instance's world coordinates
// 4. Union all transformed bboxes = total affected region
//
// This is O(instances_of_cell) not O(total_geometry), which is typically
// O(1) for local edits since most cells have few direct instances.

use std::collections::{HashMap, HashSet};
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::cell::CellId;
use crate::semiconductor::cell_diff::CellDiff;
use crate::semiconductor::instance_tree::{InstanceTree, InstancePathId};

/// Result of propagating a diff through the hierarchy
#[derive(Clone, Debug)]
pub struct PropagatedDiff {
    /// Original cell that was modified
    pub source_cell: CellId,
    /// Original diff
    pub source_diff: CellDiff,
    /// Instances affected by this diff
    pub affected_instances: Vec<InstancePathId>,
    /// World-space bounding box of all affected regions
    pub affected_bbox: DbBBox,
    /// Per-instance affected regions (for targeted re-rendering)
    pub instance_regions: HashMap<InstancePathId, DbBBox>,
}

impl PropagatedDiff {
    /// Number of affected instances
    pub fn instance_count(&self) -> usize {
        self.affected_instances.len()
    }

    /// Check if a world-space region is affected
    pub fn affects_region(&self, region: &DbBBox) -> bool {
        self.affected_bbox.intersects(region)
    }

    /// Get affected region for a specific instance
    pub fn instance_region(&self, path_id: InstancePathId) -> Option<DbBBox> {
        self.instance_regions.get(&path_id).copied()
    }
}

/// Propagates diffs through the instance hierarchy
#[derive(Clone, Debug)]
pub struct DiffPropagator {
    /// Cached: which cells contain instances of which other cells
    /// reverse_deps[child] = set of cells that instantiate child
    reverse_deps: HashMap<CellId, HashSet<CellId>>,
}

impl DiffPropagator {
    /// Create propagator from instance tree
    pub fn from_tree(tree: &InstanceTree) -> Self {
        let mut reverse_deps: HashMap<CellId, HashSet<CellId>> = HashMap::new();

        // Build reverse dependency map
        for node in tree.nodes.values() {
            if let Some(parent_path) = node.parent {
                if let Some(parent_node) = tree.get(parent_path) {
                    reverse_deps
                        .entry(node.cell_id)
                        .or_default()
                        .insert(parent_node.cell_id);
                }
            }
        }

        Self { reverse_deps }
    }

    /// Create empty propagator
    pub fn new() -> Self {
        Self {
            reverse_deps: HashMap::new(),
        }
    }

    /// Register that parent_cell contains instances of child_cell
    pub fn register_dependency(&mut self, parent_cell: CellId, child_cell: CellId) {
        self.reverse_deps
            .entry(child_cell)
            .or_default()
            .insert(parent_cell);
    }

    /// Get cells that directly instantiate a given cell
    pub fn direct_parents(&self, cell_id: CellId) -> impl Iterator<Item = CellId> + '_ {
        self.reverse_deps
            .get(&cell_id)
            .into_iter()
            .flat_map(|set| set.iter().copied())
    }

    /// Propagate a cell diff to all affected instances
    pub fn propagate(&self, diff: &CellDiff, tree: &InstanceTree) -> PropagatedDiff {
        let source_cell = diff.cell_id;
        let local_bbox = diff.affected_bbox;

        // Find all instances of this cell
        let affected_instances = tree.instances_of_cell(source_cell);

        // Transform affected bbox to each instance's world coordinates
        let mut instance_regions = HashMap::new();
        let mut total_bbox = DbBBox::EMPTY;

        for &path_id in &affected_instances {
            let transform = tree.cumulative_transform(path_id);
            let world_bbox = transform.apply_bbox(local_bbox);

            instance_regions.insert(path_id, world_bbox);
            total_bbox = total_bbox.union(&world_bbox);
        }

        PropagatedDiff {
            source_cell,
            source_diff: diff.clone(),
            affected_instances,
            affected_bbox: total_bbox,
            instance_regions,
        }
    }

    /// Propagate multiple diffs and merge results
    pub fn propagate_batch(
        &self,
        diffs: &[CellDiff],
        tree: &InstanceTree,
    ) -> Vec<PropagatedDiff> {
        diffs.iter().map(|d| self.propagate(d, tree)).collect()
    }

    /// Compute the total affected region from multiple propagated diffs
    pub fn total_affected_region(propagated: &[PropagatedDiff]) -> DbBBox {
        propagated
            .iter()
            .fold(DbBBox::EMPTY, |acc, p| acc.union(&p.affected_bbox))
    }

    /// Find all cells that would be affected by changing a cell
    /// (transitive closure through hierarchy)
    pub fn affected_cells(&self, cell_id: CellId) -> HashSet<CellId> {
        let mut affected = HashSet::new();
        let mut stack = vec![cell_id];

        while let Some(current) = stack.pop() {
            if affected.insert(current) {
                // Add all parents
                for parent in self.direct_parents(current) {
                    stack.push(parent);
                }
            }
        }

        affected
    }
}

impl Default for DiffPropagator {
    fn default() -> Self {
        Self::new()
    }
}

/// Batch diff propagation with deduplication
#[derive(Clone, Debug, Default)]
pub struct BatchPropagator {
    /// Accumulated affected regions per instance
    affected_regions: HashMap<InstancePathId, DbBBox>,
    /// Total affected bbox
    total_bbox: DbBBox,
    /// Source cells that were modified
    source_cells: HashSet<CellId>,
}

impl BatchPropagator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a propagated diff to the batch
    pub fn add(&mut self, propagated: PropagatedDiff) {
        self.source_cells.insert(propagated.source_cell);
        self.total_bbox = self.total_bbox.union(&propagated.affected_bbox);

        for (path_id, bbox) in propagated.instance_regions {
            self.affected_regions
                .entry(path_id)
                .and_modify(|existing| *existing = existing.union(&bbox))
                .or_insert(bbox);
        }
    }

    /// Get total affected region
    pub fn total_bbox(&self) -> DbBBox {
        self.total_bbox
    }

    /// Get all affected instances
    pub fn affected_instances(&self) -> impl Iterator<Item = InstancePathId> + '_ {
        self.affected_regions.keys().copied()
    }

    /// Get affected region for an instance
    pub fn instance_bbox(&self, path_id: InstancePathId) -> Option<DbBBox> {
        self.affected_regions.get(&path_id).copied()
    }

    /// Number of affected instances
    pub fn instance_count(&self) -> usize {
        self.affected_regions.len()
    }

    /// Clear accumulated state
    pub fn clear(&mut self) {
        self.affected_regions.clear();
        self.total_bbox = DbBBox::EMPTY;
        self.source_cells.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semiconductor::cell::{CellInstance, CellLibrary, Transform};
    use crate::semiconductor::cell_diff::{CellDiff, PolygonChange};
    use crate::semiconductor::polygon::DbPolygon;
    use crate::semiconductor::layer::LayerId;

    fn make_test_library() -> (CellLibrary, CellId, CellId, CellId) {
        let mut lib = CellLibrary::new("test");

        let leaf_id = lib.create_cell("LEAF");
        if let Some(leaf) = lib.get_mut(leaf_id) {
            leaf.add_polygon(
                LayerId::drawing(1),
                DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            );
        }

        let mid_id = lib.create_cell("MID");
        if let Some(mid) = lib.get_mut(mid_id) {
            mid.add_instance(CellInstance::new(leaf_id, Transform::new(DbCoord::new(0, 0))));
            mid.add_instance(CellInstance::new(leaf_id, Transform::new(DbCoord::new(200, 0))));
        }

        let top_id = lib.create_cell("TOP");
        if let Some(top) = lib.get_mut(top_id) {
            top.add_instance(CellInstance::new(mid_id, Transform::new(DbCoord::new(0, 0))));
            top.add_instance(CellInstance::new(mid_id, Transform::new(DbCoord::new(0, 1000))));
        }

        (lib, leaf_id, mid_id, top_id)
    }

    #[test]
    fn test_diff_propagation() {
        // H₀ verification: DiffPropagate correctly identifies all affected instances

        let (lib, leaf_id, _mid_id, top_id) = make_test_library();
        let tree = InstanceTree::from_library(&lib, top_id);
        let propagator = DiffPropagator::from_tree(&tree);

        // Create a diff for the leaf cell
        let mut diff = CellDiff::new(leaf_id, 0, 1);
        diff.add_polygon_change(PolygonChange::Added {
            id: 1,
            layer: LayerId::drawing(1),
            polygon: DbPolygon::rect(DbCoord::new(50, 50), DbCoord::new(80, 80)),
        });

        // Propagate
        let propagated = propagator.propagate(&diff, &tree);

        // Should affect 4 instances (2 mid × 2 leaf per mid)
        assert_eq!(propagated.instance_count(), 4);

        // Each instance should have a region
        for &path_id in &propagated.affected_instances {
            assert!(propagated.instance_region(path_id).is_some());
        }

        // Total bbox should encompass all instances
        assert!(!propagated.affected_bbox.is_empty());
    }

    #[test]
    fn test_affected_cells_transitive() {
        let (lib, leaf_id, mid_id, top_id) = make_test_library();
        let tree = InstanceTree::from_library(&lib, top_id);
        let propagator = DiffPropagator::from_tree(&tree);

        // Changing LEAF affects MID and TOP
        let affected = propagator.affected_cells(leaf_id);
        assert!(affected.contains(&leaf_id));
        assert!(affected.contains(&mid_id));
        assert!(affected.contains(&top_id));

        // Changing TOP only affects TOP
        let top_affected = propagator.affected_cells(top_id);
        assert!(top_affected.contains(&top_id));
        assert!(!top_affected.contains(&leaf_id));
    }

    #[test]
    fn test_batch_propagator() {
        let (lib, leaf_id, mid_id, top_id) = make_test_library();
        let tree = InstanceTree::from_library(&lib, top_id);
        let propagator = DiffPropagator::from_tree(&tree);

        // Create diffs for both leaf and mid
        let mut leaf_diff = CellDiff::new(leaf_id, 0, 1);
        leaf_diff.add_polygon_change(PolygonChange::Added {
            id: 1,
            layer: LayerId::drawing(1),
            polygon: DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(10, 10)),
        });

        let mut mid_diff = CellDiff::new(mid_id, 0, 1);
        mid_diff.add_polygon_change(PolygonChange::Added {
            id: 2,
            layer: LayerId::drawing(1),
            polygon: DbPolygon::rect(DbCoord::new(100, 100), DbCoord::new(150, 150)),
        });

        // Batch propagate
        let mut batch = BatchPropagator::new();
        batch.add(propagator.propagate(&leaf_diff, &tree));
        batch.add(propagator.propagate(&mid_diff, &tree));

        // Should have instances from both
        assert!(batch.instance_count() > 0);
        assert!(!batch.total_bbox().is_empty());
    }

    #[test]
    fn test_transform_correctness() {
        let (lib, leaf_id, _mid_id, top_id) = make_test_library();
        let tree = InstanceTree::from_library(&lib, top_id);
        let propagator = DiffPropagator::from_tree(&tree);

        // Diff at origin in leaf coordinates
        let mut diff = CellDiff::new(leaf_id, 0, 1);
        diff.affected_bbox = DbBBox::from_corners(
            DbCoord::new(0, 0),
            DbCoord::new(50, 50),
        );

        let propagated = propagator.propagate(&diff, &tree);

        // Check that transforms are applied correctly
        // Original is 0-50 in leaf coords
        // After transform, should be at various positions

        for &path_id in &propagated.affected_instances {
            let region = propagated.instance_region(path_id).unwrap();
            // Region should be 50x50 (same size, just translated)
            assert_eq!(region.width(), 50);
            assert_eq!(region.height(), 50);
        }
    }
}
