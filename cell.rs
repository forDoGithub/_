// Semiconductor Cell Hierarchy
// SEED A4: Cell, CellRef, CellInstance - hierarchical layout organization
//
// H₀: CellInstance transform correctly positions geometry in parent coordinates
//
// Semiconductor layouts are deeply hierarchical:
// - Standard cells (NAND, NOR, FF) instantiated millions of times
// - IP blocks (RAM, CPU cores) reused across designs
// - Hierarchy enables O(n) storage for O(n²) geometry
//
// GDSII STRUCTURE element defines cell instances with transforms:
// - Translation (origin offset)
// - Rotation (0, 90, 180, 270 degrees)
// - Mirroring (across X axis before rotation)
// - Array replication (columns × rows with spacing)

use std::collections::HashMap;
use std::sync::Arc;

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;

/// Unique cell identifier
pub type CellId = u32;

/// Cell name (string interned for efficiency)
pub type CellName = Arc<str>;

/// Rotation angle (GDSII supports only orthogonal)
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Rotation {
    #[default]
    R0,     // 0 degrees
    R90,    // 90 degrees CCW
    R180,   // 180 degrees
    R270,   // 270 degrees CCW (= 90 CW)
}

impl Rotation {
    /// Combine two rotations
    pub fn compose(self, other: Self) -> Self {
        let sum = (self as u8 + other as u8) % 4;
        match sum {
            0 => Rotation::R0,
            1 => Rotation::R90,
            2 => Rotation::R180,
            3 => Rotation::R270,
            _ => unreachable!(),
        }
    }

    /// Inverse rotation
    pub fn inverse(self) -> Self {
        match self {
            Rotation::R0 => Rotation::R0,
            Rotation::R90 => Rotation::R270,
            Rotation::R180 => Rotation::R180,
            Rotation::R270 => Rotation::R90,
        }
    }

    /// Angle in degrees
    pub fn degrees(self) -> i32 {
        match self {
            Rotation::R0 => 0,
            Rotation::R90 => 90,
            Rotation::R180 => 180,
            Rotation::R270 => 270,
        }
    }
}

/// Instance transformation (translation + rotation + mirror)
///
/// Applied in GDSII order:
/// 1. Mirror across X axis (if reflect_x)
/// 2. Rotate by angle
/// 3. Translate by origin
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Transform {
    pub origin: DbCoord,
    pub rotation: Rotation,
    pub reflect_x: bool,  // Mirror across X axis (negate Y) before rotation
}

impl Transform {
    pub const IDENTITY: Self = Self {
        origin: DbCoord::ORIGIN,
        rotation: Rotation::R0,
        reflect_x: false,
    };

    pub fn new(origin: DbCoord) -> Self {
        Self {
            origin,
            rotation: Rotation::R0,
            reflect_x: false,
        }
    }

    pub fn with_rotation(mut self, rotation: Rotation) -> Self {
        self.rotation = rotation;
        self
    }

    pub fn with_reflect_x(mut self) -> Self {
        self.reflect_x = true;
        self
    }

    /// Apply transform to a point
    /// Order: reflect → rotate → translate
    pub fn apply(&self, p: DbCoord) -> DbCoord {
        let mut x = p.x;
        let mut y = p.y;

        // 1. Reflect across X axis (negate Y)
        if self.reflect_x {
            y = -y;
        }

        // 2. Rotate
        let (rx, ry) = match self.rotation {
            Rotation::R0 => (x, y),
            Rotation::R90 => (-y, x),
            Rotation::R180 => (-x, -y),
            Rotation::R270 => (y, -x),
        };

        // 3. Translate
        DbCoord::new(rx + self.origin.x, ry + self.origin.y)
    }

    /// Apply transform to a bounding box
    /// Returns axis-aligned bbox that contains transformed corners
    pub fn apply_bbox(&self, bbox: DbBBox) -> DbBBox {
        if bbox.is_empty() {
            return bbox;
        }

        // Transform all four corners and compute new AABB
        let corners = [
            DbCoord::new(bbox.min.x, bbox.min.y),
            DbCoord::new(bbox.max.x, bbox.min.y),
            DbCoord::new(bbox.max.x, bbox.max.y),
            DbCoord::new(bbox.min.x, bbox.max.y),
        ];

        let mut result = DbBBox::EMPTY;
        for corner in corners {
            let transformed = self.apply(corner);
            result = result.expand_to_point(transformed);
        }
        result
    }

    /// Compose two transforms: self.compose(other) = apply self then other
    pub fn compose(&self, other: &Self) -> Self {
        // This is complex due to the reflect-rotate-translate order
        // For now, use point transform to derive result

        // Transform origin through other
        let new_origin = other.apply(self.origin);

        // Compose reflections and rotations
        let new_reflect = self.reflect_x ^ other.reflect_x;

        let new_rotation = if other.reflect_x {
            // Reflection inverts rotation direction
            self.rotation.inverse().compose(other.rotation)
        } else {
            self.rotation.compose(other.rotation)
        };

        Self {
            origin: new_origin,
            rotation: new_rotation,
            reflect_x: new_reflect,
        }
    }

    /// Inverse transform
    pub fn inverse(&self) -> Self {
        // Invert in reverse order: translate⁻¹ → rotate⁻¹ → reflect⁻¹

        let inv_rotation = if self.reflect_x {
            self.rotation  // Reflection inverts the inversion
        } else {
            self.rotation.inverse()
        };

        // Compute inverse origin
        let mut ox = -self.origin.x;
        let mut oy = -self.origin.y;

        // Apply inverse rotation to origin
        let (rx, ry) = match inv_rotation {
            Rotation::R0 => (ox, oy),
            Rotation::R90 => (-oy, ox),
            Rotation::R180 => (-ox, -oy),
            Rotation::R270 => (oy, -ox),
        };
        ox = rx;
        oy = ry;

        // Apply reflect if needed
        if self.reflect_x {
            oy = -oy;
        }

        Self {
            origin: DbCoord::new(ox, oy),
            rotation: inv_rotation,
            reflect_x: self.reflect_x,
        }
    }
}

/// Array replication parameters (AREF in GDSII)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ArrayRef {
    pub columns: u32,
    pub rows: u32,
    pub col_spacing: i64,  // X spacing between columns
    pub row_spacing: i64,  // Y spacing between rows
}

impl ArrayRef {
    pub fn new(columns: u32, rows: u32, col_spacing: i64, row_spacing: i64) -> Self {
        Self { columns, rows, col_spacing, row_spacing }
    }

    /// Total instance count
    pub fn count(&self) -> u32 {
        self.columns * self.rows
    }

    /// Get offset for array element at (col, row)
    pub fn offset(&self, col: u32, row: u32) -> DbCoord {
        DbCoord::new(
            col as i64 * self.col_spacing,
            row as i64 * self.row_spacing,
        )
    }

    /// Iterate all element offsets
    pub fn iter_offsets(&self) -> impl Iterator<Item = DbCoord> + '_ {
        (0..self.rows).flat_map(move |row| {
            (0..self.columns).map(move |col| self.offset(col, row))
        })
    }
}

/// Instance of a cell within another cell
#[derive(Clone, Debug)]
pub struct CellInstance {
    pub cell_id: CellId,
    pub instance_name: Option<String>,
    pub transform: Transform,
    pub array: Option<ArrayRef>,
}

impl CellInstance {
    pub fn new(cell_id: CellId, transform: Transform) -> Self {
        Self {
            cell_id,
            instance_name: None,
            transform,
            array: None,
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.instance_name = Some(name.into());
        self
    }

    pub fn with_array(mut self, array: ArrayRef) -> Self {
        self.array = Some(array);
        self
    }

    /// Total number of instances (1 for single, rows*cols for array)
    pub fn count(&self) -> u32 {
        self.array.map_or(1, |a| a.count())
    }

    /// Iterate all transforms (handles arrays)
    pub fn iter_transforms(&self) -> impl Iterator<Item = Transform> + '_ {
        let base = self.transform;

        // Collect offsets: either just origin, or all array offsets
        let offsets: Vec<DbCoord> = match self.array {
            Some(array) => array.iter_offsets().collect(),
            None => vec![DbCoord::ORIGIN],
        };

        offsets.into_iter().map(move |offset| {
            Transform {
                origin: base.origin + offset,
                rotation: base.rotation,
                reflect_x: base.reflect_x,
            }
        })
    }
}

/// Geometry element on a specific layer
#[derive(Clone, Debug)]
pub struct LayerGeometry {
    pub layer: LayerId,
    pub polygons: Vec<DbPolygon>,
    // Future: paths, text, etc.
}

impl LayerGeometry {
    pub fn new(layer: LayerId) -> Self {
        Self {
            layer,
            polygons: Vec::new(),
        }
    }

    pub fn add_polygon(&mut self, poly: DbPolygon) {
        self.polygons.push(poly);
    }

    pub fn bbox(&self) -> DbBBox {
        let mut result = DbBBox::EMPTY;
        for poly in &self.polygons {
            result = result.union(&poly.bbox());
        }
        result
    }
}

/// A cell definition containing geometry and instances
#[derive(Clone, Debug)]
pub struct Cell {
    pub id: CellId,
    pub name: CellName,

    /// Geometry organized by layer
    pub geometry: HashMap<LayerId, LayerGeometry>,

    /// Instances of other cells
    pub instances: Vec<CellInstance>,

    /// Cached bounding box (None = needs recompute)
    cached_bbox: Option<DbBBox>,
}

impl Cell {
    pub fn new(id: CellId, name: impl Into<CellName>) -> Self {
        Self {
            id,
            name: name.into(),
            geometry: HashMap::new(),
            instances: Vec::new(),
            cached_bbox: None,
        }
    }

    /// Add polygon to a layer
    pub fn add_polygon(&mut self, layer: LayerId, poly: DbPolygon) {
        self.geometry
            .entry(layer)
            .or_insert_with(|| LayerGeometry::new(layer))
            .add_polygon(poly);
        self.cached_bbox = None;
    }

    /// Add a cell instance
    pub fn add_instance(&mut self, instance: CellInstance) {
        self.instances.push(instance);
        self.cached_bbox = None;
    }

    /// Get geometry for a layer
    pub fn get_layer(&self, layer: LayerId) -> Option<&LayerGeometry> {
        self.geometry.get(&layer)
    }

    /// Iterate all layers with geometry
    pub fn layers(&self) -> impl Iterator<Item = LayerId> + '_ {
        self.geometry.keys().copied()
    }

    /// Compute local bounding box (geometry only, not instances)
    pub fn local_bbox(&self) -> DbBBox {
        let mut result = DbBBox::EMPTY;
        for lg in self.geometry.values() {
            result = result.union(&lg.bbox());
        }
        result
    }

    /// Check if cell is leaf (no instances)
    pub fn is_leaf(&self) -> bool {
        self.instances.is_empty()
    }

    /// Count total geometry elements
    pub fn geometry_count(&self) -> usize {
        self.geometry.values().map(|lg| lg.polygons.len()).sum()
    }

    /// Count total instances (including array elements)
    pub fn instance_count(&self) -> u32 {
        self.instances.iter().map(|i| i.count()).sum()
    }

    /// Get polygon by layer and index
    pub fn get_polygon(&self, layer: LayerId, index: usize) -> Option<&DbPolygon> {
        self.geometry.get(&layer)?.polygons.get(index)
    }

    /// Get mutable polygon by layer and index (for editing)
    pub fn get_polygon_mut(&mut self, layer: LayerId, index: usize) -> Option<&mut DbPolygon> {
        self.geometry.get_mut(&layer)?.polygons.get_mut(index)
    }

    /// Remove polygon by layer and index, returning it for undo
    pub fn remove_polygon(&mut self, layer: LayerId, index: usize) -> Option<DbPolygon> {
        let lg = self.geometry.get_mut(&layer)?;
        if index < lg.polygons.len() {
            Some(lg.polygons.remove(index))
        } else {
            None
        }
    }

    /// Insert polygon at a specific index on a layer (for undo of delete)
    pub fn insert_polygon(&mut self, layer: LayerId, index: usize, polygon: DbPolygon) {
        let lg = self.geometry.entry(layer).or_insert_with(|| super::cell::LayerGeometry {
            layer,
            polygons: Vec::new(),
        });
        if index <= lg.polygons.len() {
            lg.polygons.insert(index, polygon);
        } else {
            lg.polygons.push(polygon);
        }
    }

    /// Get all polygons on a layer that intersect a bounding box
    pub fn get_polygons_in_bbox(&self, layer: LayerId, bbox: &DbBBox) -> Vec<&DbPolygon> {
        match self.geometry.get(&layer) {
            Some(lg) => lg.polygons.iter()
                .filter(|p| p.bbox().intersects(bbox))
                .collect(),
            None => Vec::new(),
        }
    }

    /// Get all polygons on all layers that intersect a bounding box
    pub fn get_all_polygons_in_bbox(&self, bbox: &DbBBox) -> Vec<(LayerId, usize, &DbPolygon)> {
        let mut result = Vec::new();
        for (layer_id, lg) in &self.geometry {
            for (idx, polygon) in lg.polygons.iter().enumerate() {
                if polygon.bbox().intersects(bbox) {
                    result.push((*layer_id, idx, polygon));
                }
            }
        }
        result
    }

    /// Find polygon at a specific database coordinate (hit test)
    pub fn hit_test(&self, db_x: i64, db_y: i64) -> Option<(LayerId, usize, &DbPolygon)> {
        let point = DbCoord::new(db_x, db_y);

        // Search all layers (could be optimized with spatial index)
        for (layer_id, lg) in &self.geometry {
            for (idx, polygon) in lg.polygons.iter().enumerate() {
                // Quick bbox test first
                if !polygon.bbox().contains_point(point) {
                    continue;
                }
                // Then point-in-polygon test
                if polygon.contains_point(point) {
                    return Some((*layer_id, idx, polygon));
                }
            }
        }
        None
    }

    /// Find all polygons at a specific point (all layers)
    pub fn hit_test_all(&self, db_x: i64, db_y: i64) -> Vec<(LayerId, usize, &DbPolygon)> {
        let point = DbCoord::new(db_x, db_y);
        let mut result = Vec::new();

        for (layer_id, lg) in &self.geometry {
            for (idx, polygon) in lg.polygons.iter().enumerate() {
                if polygon.bbox().contains_point(point) && polygon.contains_point(point) {
                    result.push((*layer_id, idx, polygon));
                }
            }
        }
        result
    }
}

/// Cell library containing all cell definitions
#[derive(Clone, Debug, Default)]
pub struct CellLibrary {
    cells: HashMap<CellId, Cell>,
    name_to_id: HashMap<CellName, CellId>,
    next_id: CellId,

    /// Library name (from GDSII LIBNAME)
    pub name: String,

    /// Database units per micron
    pub dbu_per_micron: i64,
}

impl CellLibrary {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            cells: HashMap::new(),
            name_to_id: HashMap::new(),
            next_id: 0,
            name: name.into(),
            dbu_per_micron: 1000,  // Default 1nm resolution
        }
    }

    /// Create a new cell and return its ID
    pub fn create_cell(&mut self, name: impl Into<CellName>) -> CellId {
        let name: CellName = name.into();
        let id = self.next_id;
        self.next_id += 1;

        let cell = Cell::new(id, name.clone());
        self.cells.insert(id, cell);
        self.name_to_id.insert(name, id);

        id
    }

    /// Get cell by ID
    pub fn get(&self, id: CellId) -> Option<&Cell> {
        self.cells.get(&id)
    }

    /// Get mutable cell by ID
    pub fn get_mut(&mut self, id: CellId) -> Option<&mut Cell> {
        self.cells.get_mut(&id)
    }

    /// Get cell by name
    pub fn get_by_name(&self, name: &str) -> Option<&Cell> {
        self.name_to_id.get(name).and_then(|id| self.cells.get(id))
    }

    /// Get cell ID by name
    pub fn get_id(&self, name: &str) -> Option<CellId> {
        self.name_to_id.get(name).copied()
    }

    /// Iterate all cells
    pub fn iter(&self) -> impl Iterator<Item = &Cell> {
        self.cells.values()
    }

    /// Number of cells
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Find all top-level cells (not instantiated by any other cell)
    pub fn top_cells(&self) -> Vec<CellId> {
        // Collect all cells that are instantiated
        let mut instantiated: std::collections::HashSet<CellId> = std::collections::HashSet::new();

        for cell in self.cells.values() {
            for inst in &cell.instances {
                instantiated.insert(inst.cell_id);
            }
        }

        // Return cells not in instantiated set
        self.cells
            .keys()
            .filter(|id| !instantiated.contains(id))
            .copied()
            .collect()
    }

    /// Compute hierarchical bounding box for a cell
    /// (includes all instances recursively)
    pub fn hierarchical_bbox(&self, cell_id: CellId) -> DbBBox {
        self.hierarchical_bbox_impl(cell_id, &mut HashMap::new())
    }

    fn hierarchical_bbox_impl(
        &self,
        cell_id: CellId,
        cache: &mut HashMap<CellId, DbBBox>,
    ) -> DbBBox {
        // Check cache
        if let Some(&bbox) = cache.get(&cell_id) {
            return bbox;
        }

        let cell = match self.cells.get(&cell_id) {
            Some(c) => c,
            None => return DbBBox::EMPTY,
        };

        // Start with local geometry
        let mut result = cell.local_bbox();

        // Add transformed instance bboxes
        for inst in &cell.instances {
            let child_bbox = self.hierarchical_bbox_impl(inst.cell_id, cache);

            for transform in inst.iter_transforms() {
                let transformed = transform.apply_bbox(child_bbox);
                result = result.union(&transformed);
            }
        }

        cache.insert(cell_id, result);
        result
    }

    /// Count total flattened geometry (all instances expanded)
    pub fn flattened_geometry_count(&self, cell_id: CellId) -> u64 {
        self.flattened_count_impl(cell_id, &mut HashMap::new())
    }

    fn flattened_count_impl(
        &self,
        cell_id: CellId,
        cache: &mut HashMap<CellId, u64>,
    ) -> u64 {
        if let Some(&count) = cache.get(&cell_id) {
            return count;
        }

        let cell = match self.cells.get(&cell_id) {
            Some(c) => c,
            None => return 0,
        };

        let mut count = cell.geometry_count() as u64;

        for inst in &cell.instances {
            let child_count = self.flattened_count_impl(inst.cell_id, cache);
            count += child_count * inst.count() as u64;
        }

        cache.insert(cell_id, count);
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transform_identity() {
        let t = Transform::IDENTITY;
        let p = DbCoord::new(100, 200);
        assert_eq!(t.apply(p), p);
    }

    #[test]
    fn test_transform_translation() {
        let t = Transform::new(DbCoord::new(50, 30));
        let p = DbCoord::new(100, 200);
        assert_eq!(t.apply(p), DbCoord::new(150, 230));
    }

    #[test]
    fn test_transform_rotation() {
        let p = DbCoord::new(100, 0);

        let r90 = Transform::IDENTITY.with_rotation(Rotation::R90);
        assert_eq!(r90.apply(p), DbCoord::new(0, 100));

        let r180 = Transform::IDENTITY.with_rotation(Rotation::R180);
        assert_eq!(r180.apply(p), DbCoord::new(-100, 0));

        let r270 = Transform::IDENTITY.with_rotation(Rotation::R270);
        assert_eq!(r270.apply(p), DbCoord::new(0, -100));
    }

    #[test]
    fn test_transform_reflect() {
        let t = Transform::IDENTITY.with_reflect_x();
        let p = DbCoord::new(100, 200);
        assert_eq!(t.apply(p), DbCoord::new(100, -200));
    }

    #[test]
    fn test_transform_combined() {
        // Reflect, then rotate 90, then translate
        let t = Transform {
            origin: DbCoord::new(1000, 2000),
            rotation: Rotation::R90,
            reflect_x: true,
        };

        // Point (100, 50):
        // 1. Reflect: (100, -50)
        // 2. Rotate 90 CCW: (50, 100)
        // 3. Translate: (1050, 2100)
        let p = DbCoord::new(100, 50);
        assert_eq!(t.apply(p), DbCoord::new(1050, 2100));
    }

    #[test]
    fn test_cell_instance_positions() {
        // H₀ verification: CellInstance transform correctly positions geometry

        let mut lib = CellLibrary::new("test");

        // Create a simple cell with one polygon
        let child_id = lib.create_cell("child");
        {
            let child = lib.get_mut(child_id).unwrap();
            child.add_polygon(
                LayerId::drawing(1),
                DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            );
        }

        // Create parent with instance at offset
        let parent_id = lib.create_cell("parent");
        {
            let parent = lib.get_mut(parent_id).unwrap();
            parent.add_instance(CellInstance::new(
                child_id,
                Transform::new(DbCoord::new(500, 500)),
            ));
        }

        // Verify hierarchical bbox
        let bbox = lib.hierarchical_bbox(parent_id);
        assert_eq!(bbox.min, DbCoord::new(500, 500));
        assert_eq!(bbox.max, DbCoord::new(600, 600));
    }

    #[test]
    fn test_array_ref() {
        let array = ArrayRef::new(3, 2, 100, 200);

        assert_eq!(array.count(), 6);
        assert_eq!(array.offset(0, 0), DbCoord::new(0, 0));
        assert_eq!(array.offset(1, 0), DbCoord::new(100, 0));
        assert_eq!(array.offset(0, 1), DbCoord::new(0, 200));
        assert_eq!(array.offset(2, 1), DbCoord::new(200, 200));

        let offsets: Vec<_> = array.iter_offsets().collect();
        assert_eq!(offsets.len(), 6);
    }

    #[test]
    fn test_hierarchical_geometry_count() {
        let mut lib = CellLibrary::new("test");

        // Leaf cell with 10 polygons
        let leaf_id = lib.create_cell("leaf");
        {
            let leaf = lib.get_mut(leaf_id).unwrap();
            for i in 0..10 {
                leaf.add_polygon(
                    LayerId::drawing(1),
                    DbPolygon::rect(
                        DbCoord::new(i * 100, 0),
                        DbCoord::new(i * 100 + 50, 50),
                    ),
                );
            }
        }

        // Mid cell with 5 instances of leaf
        let mid_id = lib.create_cell("mid");
        {
            let mid = lib.get_mut(mid_id).unwrap();
            for i in 0..5 {
                mid.add_instance(CellInstance::new(
                    leaf_id,
                    Transform::new(DbCoord::new(0, i * 100)),
                ));
            }
        }

        // Top cell with 3 instances of mid
        let top_id = lib.create_cell("top");
        {
            let top = lib.get_mut(top_id).unwrap();
            for i in 0..3 {
                top.add_instance(CellInstance::new(
                    mid_id,
                    Transform::new(DbCoord::new(i * 1000, 0)),
                ));
            }
        }

        // Flattened count: 10 * 5 * 3 = 150
        assert_eq!(lib.flattened_geometry_count(top_id), 150);
    }

    #[test]
    fn test_top_cells() {
        let mut lib = CellLibrary::new("test");

        let leaf = lib.create_cell("leaf");
        let mid = lib.create_cell("mid");
        let top = lib.create_cell("top");

        lib.get_mut(mid).unwrap().add_instance(
            CellInstance::new(leaf, Transform::IDENTITY)
        );
        lib.get_mut(top).unwrap().add_instance(
            CellInstance::new(mid, Transform::IDENTITY)
        );

        let tops = lib.top_cells();
        assert_eq!(tops.len(), 1);
        assert_eq!(tops[0], top);
    }
}
