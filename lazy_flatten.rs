// Lazy Hierarchy Flattening
// SEED E4: LazyFlatten - on-demand flattening of hierarchical layout
//
// H₀: LazyFlatten produces correct geometry matching full flattening
//
// THREE INSIGHTS - Insight #3: Differential Hierarchy
//
// Full flattening of a semiconductor layout can produce billions of polygons:
// - 10M standard cell instances × 20 polygons each = 200M polygons
// - Most polygons are never viewed or checked
//
// LazyFlatten only materializes geometry when needed:
// - Given a region of interest (viewport or DRC window)
// - Traverse hierarchy, accumulating transforms
// - Only flatten cells that overlap the region
// - Cache flattened results for reuse
//
// This is the complement of InstanceTree (E2): InstanceTree knows the
// hierarchy structure, LazyFlatten uses it to extract geometry on demand.

use std::collections::HashMap;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::cell::{CellId, CellLibrary, Transform};

/// A flattened polygon with its world-space transform info
#[derive(Clone, Debug)]
pub struct FlattenedPolygon {
    /// The polygon in world coordinates (fully transformed)
    pub polygon: DbPolygon,
    /// Layer it belongs to
    pub layer: LayerId,
    /// Instance path depth (0 = top-level geometry)
    pub depth: u32,
    /// Cell that owns the original (untransformed) polygon
    pub source_cell: CellId,
}

/// Result of a lazy flatten query
#[derive(Clone, Debug, Default)]
pub struct FlattenResult {
    /// Flattened polygons for each layer
    pub by_layer: HashMap<LayerId, Vec<FlattenedPolygon>>,
    /// Total number of polygons
    pub total_count: usize,
    /// Number of cells visited during flattening
    pub cells_visited: usize,
    /// Number of cells skipped (outside region)
    pub cells_skipped: usize,
}

impl FlattenResult {
    /// Get all polygons on a specific layer
    pub fn layer_polygons(&self, layer: LayerId) -> &[FlattenedPolygon] {
        self.by_layer.get(&layer).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Get all layers present in the result
    pub fn layers(&self) -> impl Iterator<Item = LayerId> + '_ {
        self.by_layer.keys().copied()
    }

    /// Get just the raw polygons on a layer (without metadata)
    pub fn raw_polygons(&self, layer: LayerId) -> Vec<DbPolygon> {
        self.layer_polygons(layer).iter().map(|fp| fp.polygon.clone()).collect()
    }
}

/// Lazy hierarchy flattener
pub struct LazyFlatten<'a> {
    /// Cell library to flatten
    library: &'a CellLibrary,
    /// Maximum hierarchy depth (prevents infinite recursion in cyclic refs)
    max_depth: u32,
}

impl<'a> LazyFlatten<'a> {
    /// Create a new lazy flattener for the given library
    pub fn new(library: &'a CellLibrary) -> Self {
        Self {
            library,
            max_depth: 256,
        }
    }

    /// Set maximum recursion depth
    pub fn with_max_depth(mut self, depth: u32) -> Self {
        self.max_depth = depth;
        self
    }

    /// Flatten all geometry from a cell within a region of interest
    ///
    /// Only geometry that overlaps `region` is included.
    /// Transform is accumulated through the hierarchy.
    pub fn flatten_region(
        &self,
        root_cell: CellId,
        region: &DbBBox,
    ) -> FlattenResult {
        let mut result = FlattenResult::default();
        self.flatten_cell_recursive(
            root_cell,
            &Transform::IDENTITY,
            region,
            0,
            &mut result,
        );
        result
    }

    /// Flatten all geometry from a cell (no region filter)
    pub fn flatten_all(&self, root_cell: CellId) -> FlattenResult {
        self.flatten_region(root_cell, &DbBBox::INFINITE)
    }

    /// Flatten a specific layer from a cell within a region
    pub fn flatten_layer(
        &self,
        root_cell: CellId,
        layer: LayerId,
        region: &DbBBox,
    ) -> Vec<FlattenedPolygon> {
        let result = self.flatten_region(root_cell, region);
        result.by_layer.get(&layer).cloned().unwrap_or_default()
    }

    /// Recursive flattening
    fn flatten_cell_recursive(
        &self,
        cell_id: CellId,
        cumulative_transform: &Transform,
        region: &DbBBox,
        depth: u32,
        result: &mut FlattenResult,
    ) {
        if depth > self.max_depth {
            return;
        }

        let cell = match self.library.get(cell_id) {
            Some(c) => c,
            None => return,
        };

        // Check if cell's bbox (in world coords) overlaps the region
        // Only skip if the cell has geometry AND its bbox doesn't overlap.
        // If cell has no local geometry (only instances), we must recurse
        // because the instances may overlap the region even though the
        // cell itself has no direct geometry to produce a bbox.
        let cell_bbox = cell.local_bbox();
        if !cell_bbox.is_empty() {
            let world_bbox = cumulative_transform.apply_bbox(cell_bbox);
            if !world_bbox.intersects(region) {
                result.cells_skipped += 1;
                return;
            }
        } else if cell.instances.is_empty() {
            // No geometry and no instances: nothing to do
            result.cells_skipped += 1;
            return;
        }

        result.cells_visited += 1;

        // Flatten this cell's own geometry
        for (&layer_id, layer_geom) in &cell.geometry {
            for poly in &layer_geom.polygons {
                // Transform polygon vertices to world coordinates
                let world_poly = transform_polygon(poly, cumulative_transform);

                // Check if transformed polygon overlaps region
                if world_poly.bbox().intersects(region) {
                    result.total_count += 1;
                    let fp = FlattenedPolygon {
                        polygon: world_poly,
                        layer: layer_id,
                        depth,
                        source_cell: cell_id,
                    };
                    result.by_layer.entry(layer_id).or_default().push(fp);
                }
            }
        }

        // Recurse into instances
        for instance in &cell.instances {
            for inst_transform in instance.iter_transforms() {
                let child_transform = inst_transform.compose(cumulative_transform);
                self.flatten_cell_recursive(
                    instance.cell_id,
                    &child_transform,
                    region,
                    depth + 1,
                    result,
                );
            }
        }
    }
}

/// Transform a polygon's vertices by a given transform
fn transform_polygon(poly: &DbPolygon, transform: &Transform) -> DbPolygon {
    let transformed_verts: Vec<DbCoord> = poly
        .vertices()
        .iter()
        .map(|&v| transform.apply(v))
        .collect();
    DbPolygon::new(transformed_verts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semiconductor::cell::{CellInstance, Rotation};

    fn make_test_library() -> (CellLibrary, CellId) {
        let mut lib = CellLibrary::new("test");

        // Leaf cell: a single rectangle on layer (1, 0)
        let leaf_id = lib.create_cell("LEAF");
        lib.get_mut(leaf_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 50)),
        );

        // Mid cell: two instances of leaf + own geometry
        let mid_id = lib.create_cell("MID");
        lib.get_mut(mid_id).unwrap().add_instance(
            CellInstance::new(leaf_id, Transform::IDENTITY),
        );
        lib.get_mut(mid_id).unwrap().add_instance(
            CellInstance::new(leaf_id, Transform::new(DbCoord::new(0, 100))),
        );
        lib.get_mut(mid_id).unwrap().add_polygon(
            LayerId::new(2, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 200)),
        );

        // Top cell: two instances of mid
        let top_id = lib.create_cell("TOP");
        lib.get_mut(top_id).unwrap().add_instance(
            CellInstance::new(mid_id, Transform::IDENTITY),
        );
        lib.get_mut(top_id).unwrap().add_instance(
            CellInstance::new(mid_id, Transform::new(DbCoord::new(200, 0))),
        );

        (lib, top_id)
    }

    #[test]
    fn test_flatten_all() {
        // H₀ verification: Full flattening produces correct geometry count

        let (lib, top_id) = make_test_library();
        let flattener = LazyFlatten::new(&lib);
        let result = flattener.flatten_all(top_id);

        // Expected:
        // TOP has 2 instances of MID
        // Each MID has 2 instances of LEAF + 1 own polygon
        // Total layer 1 polygons: 2 * 2 = 4 (from LEAF instances)
        // Total layer 2 polygons: 2 (from MID geometry)
        // Grand total: 6

        assert_eq!(result.total_count, 6, "Should have 6 total polygons");

        let layer1_polys = result.layer_polygons(LayerId::new(1, 0));
        assert_eq!(layer1_polys.len(), 4, "Should have 4 layer-1 polygons");

        let layer2_polys = result.layer_polygons(LayerId::new(2, 0));
        assert_eq!(layer2_polys.len(), 2, "Should have 2 layer-2 polygons");
    }

    #[test]
    fn test_flatten_region_filter() {
        // Only geometry within region should be returned

        let (lib, top_id) = make_test_library();
        let flattener = LazyFlatten::new(&lib);

        // Region only covers first MID instance (x=0..100)
        let region = DbBBox::new(DbCoord::new(0, 0), DbCoord::new(150, 250));
        let result = flattener.flatten_region(top_id, &region);

        // Should only get polygons from the first MID (not the one at x=200)
        let layer1_polys = result.layer_polygons(LayerId::new(1, 0));
        assert_eq!(layer1_polys.len(), 2, "Should have 2 layer-1 polygons from first MID");

        let layer2_polys = result.layer_polygons(LayerId::new(2, 0));
        assert_eq!(layer2_polys.len(), 1, "Should have 1 layer-2 polygon from first MID");

        assert!(result.cells_skipped > 0, "Should have skipped some cells");
    }

    #[test]
    fn test_flatten_transform_correctness() {
        // Verify that transforms are applied correctly

        let (lib, top_id) = make_test_library();
        let flattener = LazyFlatten::new(&lib);
        let result = flattener.flatten_all(top_id);

        let layer1_polys = result.layer_polygons(LayerId::new(1, 0));

        // Collect bboxes of all layer-1 polygons
        let mut bboxes: Vec<DbBBox> = layer1_polys.iter()
            .map(|fp| fp.polygon.bbox())
            .collect();
        bboxes.sort_by_key(|b| (b.min.x, b.min.y));

        // First MID at origin: LEAF at (0,0) and (0,100)
        // Second MID at (200,0): LEAF at (200,0) and (200,100)
        assert_eq!(bboxes.len(), 4);
        assert_eq!(bboxes[0].min, DbCoord::new(0, 0));
        assert_eq!(bboxes[0].max, DbCoord::new(100, 50));
        assert_eq!(bboxes[1].min, DbCoord::new(0, 100));
        assert_eq!(bboxes[1].max, DbCoord::new(100, 150));
        assert_eq!(bboxes[2].min, DbCoord::new(200, 0));
        assert_eq!(bboxes[2].max, DbCoord::new(300, 50));
        assert_eq!(bboxes[3].min, DbCoord::new(200, 100));
        assert_eq!(bboxes[3].max, DbCoord::new(300, 150));
    }

    #[test]
    fn test_flatten_with_rotation() {
        let mut lib = CellLibrary::new("test");

        let leaf_id = lib.create_cell("RECT");
        lib.get_mut(leaf_id).unwrap().add_polygon(
            LayerId::new(1, 0),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 50)),
        );

        let top_id = lib.create_cell("TOP");
        // Instance with 90° rotation
        lib.get_mut(top_id).unwrap().add_instance(CellInstance::new(
            leaf_id,
            Transform::IDENTITY.with_rotation(Rotation::R90),
        ));

        let flattener = LazyFlatten::new(&lib);
        let result = flattener.flatten_all(top_id);

        let polys = result.layer_polygons(LayerId::new(1, 0));
        assert_eq!(polys.len(), 1);

        // 100x50 rect rotated 90° CCW becomes 50x100
        let bbox = polys[0].polygon.bbox();
        assert_eq!(bbox.width(), 50, "Rotated width should be 50");
        assert_eq!(bbox.height(), 100, "Rotated height should be 100");
    }

    #[test]
    fn test_flatten_empty_cell() {
        let mut lib = CellLibrary::new("test");
        let empty_id = lib.create_cell("EMPTY");

        let flattener = LazyFlatten::new(&lib);
        let result = flattener.flatten_all(empty_id);

        assert_eq!(result.total_count, 0);
    }

    #[test]
    fn test_flatten_layer_filter() {
        let (lib, top_id) = make_test_library();
        let flattener = LazyFlatten::new(&lib);

        let layer1_only = flattener.flatten_layer(
            top_id,
            LayerId::new(1, 0),
            &DbBBox::INFINITE,
        );
        assert_eq!(layer1_only.len(), 4);

        let layer2_only = flattener.flatten_layer(
            top_id,
            LayerId::new(2, 0),
            &DbBBox::INFINITE,
        );
        assert_eq!(layer2_only.len(), 2);

        // Nonexistent layer
        let layer99 = flattener.flatten_layer(
            top_id,
            LayerId::new(99, 0),
            &DbBBox::INFINITE,
        );
        assert_eq!(layer99.len(), 0);
    }

    #[test]
    fn test_flatten_depth_tracking() {
        let (lib, top_id) = make_test_library();
        let flattener = LazyFlatten::new(&lib);
        let result = flattener.flatten_all(top_id);

        // Layer-2 polygons are owned by MID (depth 1 from TOP)
        let layer2_polys = result.layer_polygons(LayerId::new(2, 0));
        for fp in layer2_polys {
            assert_eq!(fp.depth, 1, "MID geometry should be at depth 1");
        }

        // Layer-1 polygons are owned by LEAF (depth 2 from TOP)
        let layer1_polys = result.layer_polygons(LayerId::new(1, 0));
        for fp in layer1_polys {
            assert_eq!(fp.depth, 2, "LEAF geometry should be at depth 2");
        }
    }
}
