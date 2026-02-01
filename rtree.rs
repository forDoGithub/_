// Semiconductor R-tree Spatial Index
// SEED A7: RTree - spatial queries for geometry search
//
// H₀: RTree range queries return all and only intersecting elements
//
// Semiconductor layouts have millions of polygons. DRC requires checking
// spacing between nearby shapes. R-tree enables:
// - O(log n + k) range queries (k = result count)
// - Efficient viewport culling for rendering
// - Foundation for Sub-Linear DRC (Insight #1)
//
// This is a bulk-loaded R-tree optimized for static layouts:
// - STR (Sort-Tile-Recursive) bulk loading
// - No dynamic insertion/deletion (layouts are read-once)
// - Cache-friendly node layout

use crate::semiconductor::coord::{DbCoord, DbBBox};

/// Element stored in R-tree: bbox + user data
#[derive(Clone, Debug)]
pub struct RTreeElement<T> {
    pub bbox: DbBBox,
    pub data: T,
}

impl<T> RTreeElement<T> {
    pub fn new(bbox: DbBBox, data: T) -> Self {
        Self { bbox, data }
    }
}

/// R-tree node (internal or leaf)
#[derive(Clone, Debug)]
enum RTreeNode<T> {
    Internal {
        bbox: DbBBox,
        children: Vec<RTreeNode<T>>,
    },
    Leaf {
        bbox: DbBBox,
        elements: Vec<RTreeElement<T>>,
    },
}

impl<T> RTreeNode<T> {
    fn bbox(&self) -> DbBBox {
        match self {
            RTreeNode::Internal { bbox, .. } => *bbox,
            RTreeNode::Leaf { bbox, .. } => *bbox,
        }
    }
}

/// Configuration for R-tree construction
#[derive(Clone, Copy, Debug)]
pub struct RTreeConfig {
    /// Maximum elements per leaf node (default 16)
    pub max_leaf_elements: usize,
    /// Maximum children per internal node (default 16)
    pub max_children: usize,
}

impl Default for RTreeConfig {
    fn default() -> Self {
        Self {
            max_leaf_elements: 16,
            max_children: 16,
        }
    }
}

/// R-tree spatial index for 2D bounding boxes
#[derive(Clone, Debug)]
pub struct RTree<T> {
    root: Option<RTreeNode<T>>,
    config: RTreeConfig,
    element_count: usize,
}

impl<T: Clone> RTree<T> {
    /// Create empty R-tree
    pub fn new() -> Self {
        Self {
            root: None,
            config: RTreeConfig::default(),
            element_count: 0,
        }
    }

    /// Create with custom config
    pub fn with_config(config: RTreeConfig) -> Self {
        Self {
            root: None,
            config,
            element_count: 0,
        }
    }

    /// Bulk load from elements using STR algorithm
    pub fn bulk_load(elements: Vec<RTreeElement<T>>) -> Self {
        Self::bulk_load_with_config(elements, RTreeConfig::default())
    }

    /// Bulk load with custom config
    pub fn bulk_load_with_config(elements: Vec<RTreeElement<T>>, config: RTreeConfig) -> Self {
        let element_count = elements.len();

        if elements.is_empty() {
            return Self {
                root: None,
                config,
                element_count: 0,
            };
        }

        let root = Self::str_build(elements, &config);

        Self {
            root: Some(root),
            config,
            element_count,
        }
    }

    /// STR (Sort-Tile-Recursive) bulk loading
    /// 1. Sort by X center, partition into vertical slices
    /// 2. Within each slice, sort by Y center, partition into nodes
    /// 3. Recursively build internal nodes
    fn str_build(mut elements: Vec<RTreeElement<T>>, config: &RTreeConfig) -> RTreeNode<T> {
        let n = elements.len();

        // Base case: fits in a single leaf
        if n <= config.max_leaf_elements {
            let bbox = elements.iter().fold(DbBBox::EMPTY, |acc, e| acc.union(&e.bbox));
            return RTreeNode::Leaf { bbox, elements };
        }

        // Calculate number of leaf nodes needed
        let num_leaves = (n + config.max_leaf_elements - 1) / config.max_leaf_elements;

        // Number of vertical slices (sqrt for roughly square tiling)
        let num_slices = ((num_leaves as f64).sqrt().ceil() as usize).max(1);
        let slice_size = (n + num_slices - 1) / num_slices;

        // Sort by X center
        elements.sort_by_key(|e| e.bbox.center().x);

        // Build leaf nodes
        let mut leaves: Vec<RTreeNode<T>> = Vec::new();

        for slice in elements.chunks_mut(slice_size) {
            // Sort slice by Y center
            slice.sort_by_key(|e| e.bbox.center().y);

            // Partition into leaf nodes
            for chunk in slice.chunks(config.max_leaf_elements) {
                let bbox = chunk.iter().fold(DbBBox::EMPTY, |acc, e| acc.union(&e.bbox));
                leaves.push(RTreeNode::Leaf {
                    bbox,
                    elements: chunk.to_vec(),
                });
            }
        }

        // Recursively build internal nodes
        Self::build_internal_nodes(leaves, config)
    }

    /// Build internal node levels from leaf nodes
    fn build_internal_nodes(mut nodes: Vec<RTreeNode<T>>, config: &RTreeConfig) -> RTreeNode<T> {
        while nodes.len() > 1 {
            // Sort by X center of bbox
            nodes.sort_by_key(|n| n.bbox().center().x);

            let n = nodes.len();
            let num_groups = (n + config.max_children - 1) / config.max_children;
            let num_slices = ((num_groups as f64).sqrt().ceil() as usize).max(1);
            let slice_size = (n + num_slices - 1) / num_slices;

            let mut next_level: Vec<RTreeNode<T>> = Vec::new();

            for slice in nodes.chunks_mut(slice_size) {
                // Sort slice by Y center
                slice.sort_by_key(|n| n.bbox().center().y);

                // Group into internal nodes
                for chunk in slice.chunks(config.max_children) {
                    let bbox = chunk.iter().fold(DbBBox::EMPTY, |acc, n| acc.union(&n.bbox()));
                    next_level.push(RTreeNode::Internal {
                        bbox,
                        children: chunk.to_vec(),
                    });
                }
            }

            nodes = next_level;
        }

        nodes.into_iter().next().unwrap()
    }

    /// Number of elements in the tree
    pub fn len(&self) -> usize {
        self.element_count
    }

    /// Check if tree is empty
    pub fn is_empty(&self) -> bool {
        self.element_count == 0
    }

    /// Get bounding box of entire tree
    pub fn bbox(&self) -> DbBBox {
        self.root.as_ref().map_or(DbBBox::EMPTY, |n| n.bbox())
    }

    /// Query all elements intersecting a region
    pub fn query(&self, region: &DbBBox) -> Vec<&RTreeElement<T>> {
        let mut results = Vec::new();
        if let Some(ref root) = self.root {
            self.query_node(root, region, &mut results);
        }
        results
    }

    fn query_node<'a>(
        &'a self,
        node: &'a RTreeNode<T>,
        region: &DbBBox,
        results: &mut Vec<&'a RTreeElement<T>>,
    ) {
        match node {
            RTreeNode::Internal { bbox, children } => {
                if bbox.intersects(region) {
                    for child in children {
                        self.query_node(child, region, results);
                    }
                }
            }
            RTreeNode::Leaf { bbox, elements } => {
                if bbox.intersects(region) {
                    for elem in elements {
                        if elem.bbox.intersects(region) {
                            results.push(elem);
                        }
                    }
                }
            }
        }
    }

    /// Query all elements containing a point
    pub fn query_point(&self, point: DbCoord) -> Vec<&RTreeElement<T>> {
        let mut results = Vec::new();
        if let Some(ref root) = self.root {
            self.query_point_node(root, point, &mut results);
        }
        results
    }

    fn query_point_node<'a>(
        &'a self,
        node: &'a RTreeNode<T>,
        point: DbCoord,
        results: &mut Vec<&'a RTreeElement<T>>,
    ) {
        match node {
            RTreeNode::Internal { bbox, children } => {
                if bbox.contains_point(point) {
                    for child in children {
                        self.query_point_node(child, point, results);
                    }
                }
            }
            RTreeNode::Leaf { bbox, elements } => {
                if bbox.contains_point(point) {
                    for elem in elements {
                        if elem.bbox.contains_point(point) {
                            results.push(elem);
                        }
                    }
                }
            }
        }
    }

    /// Find nearest element to a point (by bbox distance)
    pub fn nearest(&self, point: DbCoord) -> Option<&RTreeElement<T>> {
        let mut best: Option<(&RTreeElement<T>, i128)> = None;

        if let Some(ref root) = self.root {
            self.nearest_node(root, point, &mut best);
        }

        best.map(|(elem, _)| elem)
    }

    fn nearest_node<'a>(
        &'a self,
        node: &'a RTreeNode<T>,
        point: DbCoord,
        best: &mut Option<(&'a RTreeElement<T>, i128)>,
    ) {
        let node_dist = node.bbox().distance_squared_to_point(point);

        // Prune if this subtree can't improve
        if let Some((_, best_dist)) = best {
            if node_dist >= *best_dist {
                return;
            }
        }

        match node {
            RTreeNode::Internal { children, .. } => {
                // Sort children by distance for better pruning
                let mut sorted_children: Vec<_> = children
                    .iter()
                    .map(|c| (c, c.bbox().distance_squared_to_point(point)))
                    .collect();
                sorted_children.sort_by_key(|(_, d)| *d);

                for (child, _) in sorted_children {
                    self.nearest_node(child, point, best);
                }
            }
            RTreeNode::Leaf { elements, .. } => {
                for elem in elements {
                    let dist = elem.bbox.distance_squared_to_point(point);
                    if best.map_or(true, |(_, best_dist)| dist < best_dist) {
                        *best = Some((elem, dist));
                    }
                }
            }
        }
    }

    /// Find all elements within a distance of a point
    pub fn within_distance(&self, point: DbCoord, max_distance: i64) -> Vec<&RTreeElement<T>> {
        let max_dist_sq = (max_distance as i128) * (max_distance as i128);
        let mut results = Vec::new();

        if let Some(ref root) = self.root {
            self.within_distance_node(root, point, max_dist_sq, &mut results);
        }

        results
    }

    fn within_distance_node<'a>(
        &'a self,
        node: &'a RTreeNode<T>,
        point: DbCoord,
        max_dist_sq: i128,
        results: &mut Vec<&'a RTreeElement<T>>,
    ) {
        let node_dist_sq = node.bbox().distance_squared_to_point(point);
        if node_dist_sq > max_dist_sq {
            return;
        }

        match node {
            RTreeNode::Internal { children, .. } => {
                for child in children {
                    self.within_distance_node(child, point, max_dist_sq, results);
                }
            }
            RTreeNode::Leaf { elements, .. } => {
                for elem in elements {
                    if elem.bbox.distance_squared_to_point(point) <= max_dist_sq {
                        results.push(elem);
                    }
                }
            }
        }
    }

    /// Iterate all elements (depth-first)
    pub fn iter(&self) -> RTreeIter<'_, T> {
        RTreeIter::new(self)
    }
}

impl<T: Clone> Default for RTree<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Iterator over R-tree elements
pub struct RTreeIter<'a, T> {
    stack: Vec<&'a RTreeNode<T>>,
    current_elements: std::slice::Iter<'a, RTreeElement<T>>,
}

impl<'a, T> RTreeIter<'a, T> {
    fn new(tree: &'a RTree<T>) -> Self {
        let mut stack = Vec::new();
        if let Some(ref root) = tree.root {
            stack.push(root);
        }
        Self {
            stack,
            current_elements: [].iter(),
        }
    }
}

impl<'a, T> Iterator for RTreeIter<'a, T> {
    type Item = &'a RTreeElement<T>;

    fn next(&mut self) -> Option<Self::Item> {
        // Try current leaf
        if let Some(elem) = self.current_elements.next() {
            return Some(elem);
        }

        // Find next leaf
        while let Some(node) = self.stack.pop() {
            match node {
                RTreeNode::Internal { children, .. } => {
                    // Push children in reverse order for left-to-right traversal
                    for child in children.iter().rev() {
                        self.stack.push(child);
                    }
                }
                RTreeNode::Leaf { elements, .. } => {
                    self.current_elements = elements.iter();
                    if let Some(elem) = self.current_elements.next() {
                        return Some(elem);
                    }
                }
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_element(x: i64, y: i64, size: i64, data: u32) -> RTreeElement<u32> {
        RTreeElement::new(
            DbBBox::from_corners(
                DbCoord::new(x, y),
                DbCoord::new(x + size, y + size),
            ),
            data,
        )
    }

    #[test]
    fn test_range_query_correctness() {
        // H₀ verification: RTree range queries return all and only intersecting elements

        let elements: Vec<_> = (0..100)
            .map(|i| make_element((i % 10) * 100, (i / 10) * 100, 50, i as u32))
            .collect();

        let tree = RTree::bulk_load(elements.clone());

        // Query a region that should contain specific elements
        let query_region = DbBBox::from_corners(
            DbCoord::new(150, 150),
            DbCoord::new(350, 350),
        );

        let results = tree.query(&query_region);

        // Verify completeness: all intersecting elements found
        for elem in &elements {
            let should_match = elem.bbox.intersects(&query_region);
            let found = results.iter().any(|r| r.data == elem.data);
            assert_eq!(
                should_match, found,
                "Element {} at {:?}: should_match={}, found={}",
                elem.data, elem.bbox, should_match, found
            );
        }

        // Verify soundness: no non-intersecting elements returned
        for result in &results {
            assert!(
                result.bbox.intersects(&query_region),
                "False positive: {} at {:?}",
                result.data, result.bbox
            );
        }
    }

    #[test]
    fn test_empty_tree() {
        let tree: RTree<u32> = RTree::new();
        assert!(tree.is_empty());
        assert_eq!(tree.len(), 0);
        assert!(tree.query(&DbBBox::INFINITE).is_empty());
    }

    #[test]
    fn test_single_element() {
        let elem = make_element(100, 100, 50, 1);
        let tree = RTree::bulk_load(vec![elem]);

        assert_eq!(tree.len(), 1);

        // Should find element
        let results = tree.query(&DbBBox::from_corners(
            DbCoord::new(0, 0),
            DbCoord::new(200, 200),
        ));
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].data, 1);

        // Should not find element
        let results = tree.query(&DbBBox::from_corners(
            DbCoord::new(200, 200),
            DbCoord::new(300, 300),
        ));
        assert!(results.is_empty());
    }

    #[test]
    fn test_point_query() {
        let elements = vec![
            make_element(0, 0, 100, 1),
            make_element(50, 50, 100, 2),  // Overlaps with 1
            make_element(200, 200, 50, 3),
        ];

        let tree = RTree::bulk_load(elements);

        // Point in overlap region
        let results = tree.query_point(DbCoord::new(75, 75));
        assert_eq!(results.len(), 2);

        // Point only in element 1
        let results = tree.query_point(DbCoord::new(25, 25));
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].data, 1);

        // Point outside all
        let results = tree.query_point(DbCoord::new(1000, 1000));
        assert!(results.is_empty());
    }

    #[test]
    fn test_nearest() {
        let elements = vec![
            make_element(0, 0, 50, 1),
            make_element(100, 100, 50, 2),
            make_element(200, 200, 50, 3),
        ];

        let tree = RTree::bulk_load(elements);

        // Nearest to origin
        let nearest = tree.nearest(DbCoord::new(-10, -10));
        assert!(nearest.is_some());
        assert_eq!(nearest.unwrap().data, 1);

        // Nearest to middle
        let nearest = tree.nearest(DbCoord::new(150, 150));
        assert!(nearest.is_some());
        assert_eq!(nearest.unwrap().data, 2);
    }

    #[test]
    fn test_within_distance() {
        let elements = vec![
            make_element(0, 0, 10, 1),
            make_element(100, 0, 10, 2),
            make_element(200, 0, 10, 3),
        ];

        let tree = RTree::bulk_load(elements);

        // Only element 1 within 50 units
        let results = tree.within_distance(DbCoord::new(0, 0), 50);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].data, 1);

        // Elements 1 and 2 within 100 units
        let results = tree.within_distance(DbCoord::new(50, 0), 60);
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_iterator() {
        let elements: Vec<_> = (0..50)
            .map(|i| make_element(i * 10, i * 10, 5, i as u32))
            .collect();

        let tree = RTree::bulk_load(elements.clone());

        let iter_elements: Vec<_> = tree.iter().collect();
        assert_eq!(iter_elements.len(), 50);

        // Verify all original elements present
        for elem in &elements {
            assert!(iter_elements.iter().any(|e| e.data == elem.data));
        }
    }

    #[test]
    fn test_large_dataset() {
        // Stress test with 10,000 elements
        let elements: Vec<_> = (0..10_000)
            .map(|i| make_element(
                (i % 100) * 100,
                (i / 100) * 100,
                50,
                i as u32,
            ))
            .collect();

        let tree = RTree::bulk_load(elements);
        assert_eq!(tree.len(), 10_000);

        // Query should be efficient
        let query_region = DbBBox::from_corners(
            DbCoord::new(500, 500),
            DbCoord::new(1500, 1500),
        );

        let results = tree.query(&query_region);
        assert!(!results.is_empty());
        assert!(results.len() < 1000);  // Much less than full scan
    }
}
