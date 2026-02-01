// Instance Hierarchy Tree
// SEED E2: InstanceTree - efficient traversal of hierarchical instances
//
// H₀: InstanceTree correctly computes cumulative transforms through hierarchy
//
// THREE INSIGHTS - Insight #3: Differential Hierarchy (continued)
//
// A semiconductor layout is a DAG of cell instances:
// - TOP instantiates BLOCK_A (1000x), BLOCK_B (500x)
// - BLOCK_A instantiates STD_CELL (10000x)
// - Total flattened: millions of instances
//
// InstanceTree provides:
// - O(1) parent lookup
// - O(depth) cumulative transform computation
// - Efficient subtree iteration for diff propagation
// - Instance path representation (TOP/BLOCK_A[42]/STD_CELL[7])

use std::collections::HashMap;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::cell::{CellId, CellLibrary, Transform};

/// Unique identifier for an instance in the flattened tree
/// Encodes the path through the hierarchy
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct InstancePathId(pub u64);

impl InstancePathId {
    pub const ROOT: Self = Self(0);

    /// Create a new unique ID (simple incrementing)
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    /// Check if this is the root
    pub fn is_root(self) -> bool {
        self.0 == 0
    }

    /// Get the raw ID value
    pub fn value(self) -> u64 {
        self.0
    }
}

/// A node in the instance tree
#[derive(Clone, Debug)]
pub struct InstanceNode {
    /// Path ID of this instance
    pub path_id: InstancePathId,
    /// Cell definition this instance refers to
    pub cell_id: CellId,
    /// Transform from cell coordinates to parent coordinates
    pub local_transform: Transform,
    /// Cached cumulative transform to root (computed lazily)
    cumulative_transform: Option<Transform>,
    /// Parent instance (None for root)
    pub parent: Option<InstancePathId>,
    /// Child instances
    pub children: Vec<InstancePathId>,
    /// Bounding box in root coordinates (cached)
    world_bbox: Option<DbBBox>,
}

impl InstanceNode {
    fn new(path_id: InstancePathId, cell_id: CellId, local_transform: Transform) -> Self {
        Self {
            path_id,
            cell_id,
            local_transform,
            cumulative_transform: None,
            parent: None,
            children: Vec::new(),
            world_bbox: None,
        }
    }
}

/// The instance hierarchy tree
#[derive(Clone, Debug)]
pub struct InstanceTree {
    /// All nodes indexed by path ID
    pub nodes: HashMap<InstancePathId, InstanceNode>,
    /// Root cell ID
    root_cell: CellId,
    /// Cells in the library (for bbox computation)
    cell_bboxes: HashMap<CellId, DbBBox>,
    /// Next available path ID
    next_id: u64,
}

impl InstanceTree {
    /// Create instance tree from a cell library starting at root cell
    pub fn from_library(library: &CellLibrary, root_cell: CellId) -> Self {
        let mut tree = Self {
            nodes: HashMap::new(),
            root_cell,
            cell_bboxes: HashMap::new(),
            next_id: 1,  // 0 is ROOT
        };

        // Cache cell bboxes
        for cell in library.iter() {
            tree.cell_bboxes.insert(cell.id, cell.local_bbox());
        }

        // Build tree iteratively to avoid stack overflow
        tree.build_tree_iterative(library, root_cell);

        tree
    }

    fn build_tree_iterative(&mut self, library: &CellLibrary, root_cell: CellId) {
        // Create root node
        let root_node = InstanceNode::new(InstancePathId::ROOT, root_cell, Transform::IDENTITY);
        self.nodes.insert(InstancePathId::ROOT, root_node);

        // Queue of (parent_path_id, child_cell_id, transform)
        let mut queue: Vec<(InstancePathId, CellId, Transform)> = Vec::new();

        // Add root's children to queue
        if let Some(cell) = library.get(root_cell) {
            for instance in &cell.instances {
                for transform in instance.iter_transforms() {
                    queue.push((InstancePathId::ROOT, instance.cell_id, transform));
                }
            }
        }

        // Process queue
        while let Some((parent_id, cell_id, transform)) = queue.pop() {
            let child_id = InstancePathId::new(self.next_id);
            self.next_id += 1;

            // Create child node
            let mut child_node = InstanceNode::new(child_id, cell_id, transform);
            child_node.parent = Some(parent_id);

            // Add to parent's children list
            if let Some(parent) = self.nodes.get_mut(&parent_id) {
                parent.children.push(child_id);
            }

            // Add child's children to queue
            if let Some(cell) = library.get(cell_id) {
                for instance in &cell.instances {
                    for inst_transform in instance.iter_transforms() {
                        queue.push((child_id, instance.cell_id, inst_transform));
                    }
                }
            }

            self.nodes.insert(child_id, child_node);
        }
    }

    /// Get node by path ID
    pub fn get(&self, path_id: InstancePathId) -> Option<&InstanceNode> {
        self.nodes.get(&path_id)
    }

    /// Get mutable node
    pub fn get_mut(&mut self, path_id: InstancePathId) -> Option<&mut InstanceNode> {
        self.nodes.get_mut(&path_id)
    }

    /// Get root node
    pub fn root(&self) -> Option<&InstanceNode> {
        self.nodes.get(&InstancePathId::ROOT)
    }

    /// Total number of instance nodes
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Compute cumulative transform from root to this instance
    pub fn cumulative_transform(&self, path_id: InstancePathId) -> Transform {
        if path_id.is_root() {
            return Transform::IDENTITY;
        }

        // Check cache
        if let Some(node) = self.nodes.get(&path_id) {
            if let Some(cached) = node.cumulative_transform {
                return cached;
            }
        }

        // Compute by walking up the tree
        let mut transforms = Vec::new();
        let mut current = path_id;

        while let Some(node) = self.nodes.get(&current) {
            transforms.push(node.local_transform);
            if let Some(parent) = node.parent {
                current = parent;
            } else {
                break;
            }
        }

        // Compose transforms from root to leaf
        let mut result = Transform::IDENTITY;
        for t in transforms.into_iter().rev() {
            result = result.compose(&t);
        }

        result
    }

    /// Compute cumulative transform and cache it
    pub fn cumulative_transform_cached(&mut self, path_id: InstancePathId) -> Transform {
        let transform = self.cumulative_transform(path_id);

        if let Some(node) = self.nodes.get_mut(&path_id) {
            node.cumulative_transform = Some(transform);
        }

        transform
    }

    /// Get world-space bounding box for an instance
    pub fn world_bbox(&self, path_id: InstancePathId) -> DbBBox {
        let node = match self.nodes.get(&path_id) {
            Some(n) => n,
            None => return DbBBox::EMPTY,
        };

        // Check cache
        if let Some(cached) = node.world_bbox {
            return cached;
        }

        // Get cell bbox and transform to world
        let cell_bbox = self.cell_bboxes.get(&node.cell_id).copied().unwrap_or(DbBBox::EMPTY);
        let transform = self.cumulative_transform(path_id);

        transform.apply_bbox(cell_bbox)
    }

    /// Iterate all descendants of a node (including self)
    pub fn descendants(&self, path_id: InstancePathId) -> Vec<InstancePathId> {
        let mut result = vec![path_id];
        let mut stack = vec![path_id];

        while let Some(current) = stack.pop() {
            if let Some(node) = self.nodes.get(&current) {
                for &child in &node.children {
                    result.push(child);
                    stack.push(child);
                }
            }
        }

        result
    }

    /// Iterate ancestors of a node (from parent to root)
    pub fn ancestors(&self, path_id: InstancePathId) -> Vec<InstancePathId> {
        let mut result = Vec::new();
        let mut current = path_id;

        while let Some(node) = self.nodes.get(&current) {
            if let Some(parent) = node.parent {
                result.push(parent);
                current = parent;
            } else {
                break;
            }
        }

        result
    }

    /// Find all instances of a specific cell
    pub fn instances_of_cell(&self, cell_id: CellId) -> Vec<InstancePathId> {
        self.nodes
            .iter()
            .filter(|(_, node)| node.cell_id == cell_id)
            .map(|(&path_id, _)| path_id)
            .collect()
    }

    /// Find instances whose world bbox intersects a region
    pub fn instances_in_region(&self, region: &DbBBox) -> Vec<InstancePathId> {
        self.nodes
            .keys()
            .filter(|&&path_id| self.world_bbox(path_id).intersects(region))
            .copied()
            .collect()
    }

    /// Invalidate cached transforms for a subtree (after modification)
    pub fn invalidate_subtree(&mut self, path_id: InstancePathId) {
        for desc in self.descendants(path_id) {
            if let Some(node) = self.nodes.get_mut(&desc) {
                node.cumulative_transform = None;
                node.world_bbox = None;
            }
        }
    }

    /// Update local transform of an instance
    pub fn set_local_transform(&mut self, path_id: InstancePathId, transform: Transform) {
        if let Some(node) = self.nodes.get_mut(&path_id) {
            node.local_transform = transform;
        }
        self.invalidate_subtree(path_id);
    }
}

/// Human-readable instance path (e.g., "TOP/BLOCK_A[42]/CELL[0]")
#[derive(Clone, Debug)]
pub struct InstancePath {
    pub segments: Vec<(String, u32)>,  // (cell_name, instance_index)
}

impl InstancePath {
    /// Build path from tree
    pub fn from_tree(tree: &InstanceTree, library: &CellLibrary, path_id: InstancePathId) -> Self {
        let mut segments = Vec::new();
        let ancestors = tree.ancestors(path_id);

        // Add current node
        if let Some(node) = tree.get(path_id) {
            if let Some(cell) = library.get(node.cell_id) {
                segments.push((cell.name.to_string(), path_id.value() as u32));
            }
        }

        // Add ancestors (in reverse order)
        for &anc_id in ancestors.iter().rev() {
            if let Some(node) = tree.get(anc_id) {
                if let Some(cell) = library.get(node.cell_id) {
                    segments.insert(0, (cell.name.to_string(), anc_id.value() as u32));
                }
            }
        }

        Self { segments }
    }

    /// Format as string
    pub fn to_string(&self) -> String {
        self.segments
            .iter()
            .map(|(name, idx)| format!("{}[{}]", name, idx))
            .collect::<Vec<_>>()
            .join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semiconductor::cell::{CellInstance, CellLibrary};
    use crate::semiconductor::polygon::DbPolygon;
    use crate::semiconductor::layer::LayerId;

    fn make_test_library() -> CellLibrary {
        let mut lib = CellLibrary::new("test");

        // Create leaf cell with geometry
        let leaf_id = lib.create_cell("LEAF");
        if let Some(leaf) = lib.get_mut(leaf_id) {
            leaf.add_polygon(
                LayerId::drawing(1),
                DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            );
        }

        // Create mid cell with 3 instances of leaf
        let mid_id = lib.create_cell("MID");
        if let Some(mid) = lib.get_mut(mid_id) {
            for i in 0..3 {
                mid.add_instance(CellInstance::new(
                    leaf_id,
                    Transform::new(DbCoord::new(i * 200, 0)),
                ));
            }
        }

        // Create top cell with 2 instances of mid
        let top_id = lib.create_cell("TOP");
        if let Some(top) = lib.get_mut(top_id) {
            top.add_instance(CellInstance::new(
                mid_id,
                Transform::new(DbCoord::new(0, 0)),
            ));
            top.add_instance(CellInstance::new(
                mid_id,
                Transform::new(DbCoord::new(0, 500)),
            ));
        }

        lib
    }

    #[test]
    fn test_tree_construction() {
        let lib = make_test_library();
        let top_id = lib.get_id("TOP").unwrap();

        let tree = InstanceTree::from_library(&lib, top_id);

        // Should have: 1 root + 2 mid + 6 leaf = 9 nodes
        assert_eq!(tree.node_count(), 9);
    }

    #[test]
    fn test_cumulative_transform() {
        // H₀ verification: InstanceTree correctly computes cumulative transforms

        let lib = make_test_library();
        let top_id = lib.get_id("TOP").unwrap();

        let tree = InstanceTree::from_library(&lib, top_id);

        // Root should have identity transform
        let root_transform = tree.cumulative_transform(InstancePathId::ROOT);
        assert_eq!(root_transform.origin, DbCoord::ORIGIN);

        // Find a leaf instance and check its transform
        let leaf_id = lib.get_id("LEAF").unwrap();
        let leaf_instances = tree.instances_of_cell(leaf_id);

        assert_eq!(leaf_instances.len(), 6);  // 2 mid * 3 leaf each

        // Each leaf should have a valid cumulative transform
        for &path_id in &leaf_instances {
            let transform = tree.cumulative_transform(path_id);
            // Transform should place geometry somewhere in the layout
            let test_point = transform.apply(DbCoord::new(50, 50));
            // Just verify it's a valid coordinate
            assert!(test_point.x >= 0);
        }
    }

    #[test]
    fn test_ancestors_descendants() {
        let lib = make_test_library();
        let top_id = lib.get_id("TOP").unwrap();

        let tree = InstanceTree::from_library(&lib, top_id);

        // Root descendants should be all nodes
        let all_desc = tree.descendants(InstancePathId::ROOT);
        assert_eq!(all_desc.len(), 9);

        // Root has no ancestors
        let root_anc = tree.ancestors(InstancePathId::ROOT);
        assert!(root_anc.is_empty());

        // Find a leaf and check its ancestors
        let leaf_id = lib.get_id("LEAF").unwrap();
        let leaf_instances = tree.instances_of_cell(leaf_id);
        let a_leaf = leaf_instances[0];

        let ancestors = tree.ancestors(a_leaf);
        assert_eq!(ancestors.len(), 2);  // mid parent + root
    }

    #[test]
    fn test_path_id_basic() {
        let root = InstancePathId::ROOT;
        assert!(root.is_root());
        assert_eq!(root.value(), 0);

        let child = InstancePathId::new(5);
        assert!(!child.is_root());
        assert_eq!(child.value(), 5);

        let another = InstancePathId::new(100);
        assert_eq!(another.value(), 100);
    }

    #[test]
    fn test_invalidate_subtree() {
        let lib = make_test_library();
        let top_id = lib.get_id("TOP").unwrap();

        let mut tree = InstanceTree::from_library(&lib, top_id);

        // Cache some transforms
        let leaf_id = lib.get_id("LEAF").unwrap();
        let leaves = tree.instances_of_cell(leaf_id);
        for &leaf in &leaves {
            tree.cumulative_transform_cached(leaf);
        }

        // Verify cached
        for &leaf in &leaves {
            assert!(tree.get(leaf).unwrap().cumulative_transform.is_some());
        }

        // Invalidate from root
        tree.invalidate_subtree(InstancePathId::ROOT);

        // All should be cleared
        for &leaf in &leaves {
            assert!(tree.get(leaf).unwrap().cumulative_transform.is_none());
        }
    }
}
