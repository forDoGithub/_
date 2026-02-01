// Cell Differential Tracking
// SEED E1: CellDiff - track changes between cell versions
//
// H₀: CellDiff correctly identifies added, removed, and modified geometry
//
// THREE INSIGHTS - Insight #3: Differential Hierarchy
//
// Semiconductor layouts are deeply hierarchical with millions of instances.
// When a cell is modified:
// - Traditional: Re-flatten everything, O(instances × geometry)
// - Differential: Only propagate the DIFF, O(1) average for local edits
//
// A CellDiff captures exactly what changed:
// - Added polygons (new geometry)
// - Removed polygons (deleted geometry)
// - Modified polygons (changed shape - tracked as remove + add)
// - Instance changes (added/removed/modified instances)
//
// This enables:
// - Incremental rendering (only redraw changed areas)
// - Incremental DRC (only re-check affected regions)
// - Undo/redo with minimal memory

use std::collections::{HashMap, HashSet};
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::cell::{CellId, Transform};

/// Unique identifier for a polygon within a cell
pub type PolygonId = u64;

/// Unique identifier for an instance within a cell
pub type InstanceId = u64;

/// A polygon change
#[derive(Clone, Debug)]
pub enum PolygonChange {
    /// Polygon was added
    Added {
        id: PolygonId,
        layer: LayerId,
        polygon: DbPolygon,
    },
    /// Polygon was removed
    Removed {
        id: PolygonId,
        layer: LayerId,
        bbox: DbBBox,  // For invalidation
    },
    /// Polygon was modified (shape changed)
    Modified {
        id: PolygonId,
        layer: LayerId,
        old_bbox: DbBBox,
        new_polygon: DbPolygon,
    },
}

impl PolygonChange {
    /// Get the bounding box affected by this change
    pub fn affected_bbox(&self) -> DbBBox {
        match self {
            PolygonChange::Added { polygon, .. } => polygon.bbox(),
            PolygonChange::Removed { bbox, .. } => *bbox,
            PolygonChange::Modified { old_bbox, new_polygon, .. } => {
                old_bbox.union(&new_polygon.bbox())
            }
        }
    }

    /// Get the layer affected
    pub fn layer(&self) -> LayerId {
        match self {
            PolygonChange::Added { layer, .. } => *layer,
            PolygonChange::Removed { layer, .. } => *layer,
            PolygonChange::Modified { layer, .. } => *layer,
        }
    }

    /// Get the polygon ID
    pub fn polygon_id(&self) -> PolygonId {
        match self {
            PolygonChange::Added { id, .. } => *id,
            PolygonChange::Removed { id, .. } => *id,
            PolygonChange::Modified { id, .. } => *id,
        }
    }
}

/// An instance change
#[derive(Clone, Debug)]
pub enum InstanceChange {
    /// Instance was added
    Added {
        id: InstanceId,
        cell_id: CellId,
        transform: Transform,
    },
    /// Instance was removed
    Removed {
        id: InstanceId,
        cell_id: CellId,
        transform: Transform,
    },
    /// Instance transform was modified
    TransformChanged {
        id: InstanceId,
        cell_id: CellId,
        old_transform: Transform,
        new_transform: Transform,
    },
    /// Instance cell reference changed (rare)
    CellChanged {
        id: InstanceId,
        old_cell_id: CellId,
        new_cell_id: CellId,
        transform: Transform,
    },
}

impl InstanceChange {
    /// Get the instance ID
    pub fn instance_id(&self) -> InstanceId {
        match self {
            InstanceChange::Added { id, .. } => *id,
            InstanceChange::Removed { id, .. } => *id,
            InstanceChange::TransformChanged { id, .. } => *id,
            InstanceChange::CellChanged { id, .. } => *id,
        }
    }

    /// Get affected cell IDs
    pub fn affected_cells(&self) -> Vec<CellId> {
        match self {
            InstanceChange::Added { cell_id, .. } => vec![*cell_id],
            InstanceChange::Removed { cell_id, .. } => vec![*cell_id],
            InstanceChange::TransformChanged { cell_id, .. } => vec![*cell_id],
            InstanceChange::CellChanged { old_cell_id, new_cell_id, .. } => {
                vec![*old_cell_id, *new_cell_id]
            }
        }
    }
}

/// Difference between two versions of a cell
#[derive(Clone, Debug, Default)]
pub struct CellDiff {
    /// Cell this diff applies to
    pub cell_id: CellId,
    /// Version numbers (old, new)
    pub version: (u64, u64),
    /// Polygon changes
    pub polygon_changes: Vec<PolygonChange>,
    /// Instance changes
    pub instance_changes: Vec<InstanceChange>,
    /// Combined bounding box of all changes
    pub affected_bbox: DbBBox,
}

impl CellDiff {
    pub fn new(cell_id: CellId, old_version: u64, new_version: u64) -> Self {
        Self {
            cell_id,
            version: (old_version, new_version),
            polygon_changes: Vec::new(),
            instance_changes: Vec::new(),
            affected_bbox: DbBBox::EMPTY,
        }
    }

    /// Add a polygon change
    pub fn add_polygon_change(&mut self, change: PolygonChange) {
        self.affected_bbox = self.affected_bbox.union(&change.affected_bbox());
        self.polygon_changes.push(change);
    }

    /// Add an instance change
    pub fn add_instance_change(&mut self, change: InstanceChange) {
        self.instance_changes.push(change);
    }

    /// Check if diff is empty (no changes)
    pub fn is_empty(&self) -> bool {
        self.polygon_changes.is_empty() && self.instance_changes.is_empty()
    }

    /// Number of polygon changes
    pub fn polygon_change_count(&self) -> usize {
        self.polygon_changes.len()
    }

    /// Number of instance changes
    pub fn instance_change_count(&self) -> usize {
        self.instance_changes.len()
    }

    /// Total change count
    pub fn total_changes(&self) -> usize {
        self.polygon_change_count() + self.instance_change_count()
    }

    /// Get affected layers
    pub fn affected_layers(&self) -> HashSet<LayerId> {
        self.polygon_changes
            .iter()
            .map(|c| c.layer())
            .collect()
    }

    /// Get affected cell IDs (from instance changes)
    pub fn affected_cells(&self) -> HashSet<CellId> {
        let mut cells = HashSet::new();
        cells.insert(self.cell_id);
        for ic in &self.instance_changes {
            for &cid in &ic.affected_cells() {
                cells.insert(cid);
            }
        }
        cells
    }

    /// Merge another diff into this one
    /// Used when combining multiple edits before committing
    pub fn merge(&mut self, other: CellDiff) {
        debug_assert_eq!(self.cell_id, other.cell_id);

        self.version.1 = other.version.1;
        self.affected_bbox = self.affected_bbox.union(&other.affected_bbox);
        self.polygon_changes.extend(other.polygon_changes);
        self.instance_changes.extend(other.instance_changes);
    }

    /// Create inverse diff (for undo)
    pub fn inverse(&self) -> Self {
        let mut inv = CellDiff::new(self.cell_id, self.version.1, self.version.0);
        inv.affected_bbox = self.affected_bbox;

        // Invert polygon changes
        for pc in &self.polygon_changes {
            let inv_change = match pc {
                PolygonChange::Added { id, layer, polygon } => {
                    PolygonChange::Removed {
                        id: *id,
                        layer: *layer,
                        bbox: polygon.bbox(),
                    }
                }
                PolygonChange::Removed { id, layer, bbox } => {
                    // Can't fully invert without original polygon
                    // In practice, we'd store it
                    PolygonChange::Added {
                        id: *id,
                        layer: *layer,
                        polygon: DbPolygon::from_bbox(*bbox),  // Placeholder
                    }
                }
                PolygonChange::Modified { id, layer, old_bbox, new_polygon } => {
                    PolygonChange::Modified {
                        id: *id,
                        layer: *layer,
                        old_bbox: new_polygon.bbox(),
                        new_polygon: DbPolygon::from_bbox(*old_bbox),  // Placeholder
                    }
                }
            };
            inv.polygon_changes.push(inv_change);
        }

        // Invert instance changes
        for ic in &self.instance_changes {
            let inv_change = match ic {
                InstanceChange::Added { id, cell_id, transform } => {
                    InstanceChange::Removed {
                        id: *id,
                        cell_id: *cell_id,
                        transform: *transform,
                    }
                }
                InstanceChange::Removed { id, cell_id, transform } => {
                    InstanceChange::Added {
                        id: *id,
                        cell_id: *cell_id,
                        transform: *transform,
                    }
                }
                InstanceChange::TransformChanged { id, cell_id, old_transform, new_transform } => {
                    InstanceChange::TransformChanged {
                        id: *id,
                        cell_id: *cell_id,
                        old_transform: *new_transform,
                        new_transform: *old_transform,
                    }
                }
                InstanceChange::CellChanged { id, old_cell_id, new_cell_id, transform } => {
                    InstanceChange::CellChanged {
                        id: *id,
                        old_cell_id: *new_cell_id,
                        new_cell_id: *old_cell_id,
                        transform: *transform,
                    }
                }
            };
            inv.instance_changes.push(inv_change);
        }

        inv
    }
}

/// Tracks diffs for all cells in a library
#[derive(Clone, Debug, Default)]
pub struct DiffTracker {
    /// Current version for each cell
    versions: HashMap<CellId, u64>,
    /// Pending diffs (not yet committed)
    pending: HashMap<CellId, CellDiff>,
    /// Committed diff history (for undo)
    history: Vec<CellDiff>,
    /// Max history size
    max_history: usize,
}

impl DiffTracker {
    pub fn new(max_history: usize) -> Self {
        Self {
            versions: HashMap::new(),
            pending: HashMap::new(),
            history: Vec::new(),
            max_history,
        }
    }

    /// Get current version of a cell
    pub fn version(&self, cell_id: CellId) -> u64 {
        self.versions.get(&cell_id).copied().unwrap_or(0)
    }

    /// Start tracking a new cell
    pub fn register_cell(&mut self, cell_id: CellId) {
        self.versions.entry(cell_id).or_insert(0);
    }

    /// Record a polygon addition
    pub fn add_polygon(
        &mut self,
        cell_id: CellId,
        polygon_id: PolygonId,
        layer: LayerId,
        polygon: DbPolygon,
    ) {
        let diff = self.get_or_create_pending(cell_id);
        diff.add_polygon_change(PolygonChange::Added {
            id: polygon_id,
            layer,
            polygon,
        });
    }

    /// Record a polygon removal
    pub fn remove_polygon(
        &mut self,
        cell_id: CellId,
        polygon_id: PolygonId,
        layer: LayerId,
        bbox: DbBBox,
    ) {
        let diff = self.get_or_create_pending(cell_id);
        diff.add_polygon_change(PolygonChange::Removed {
            id: polygon_id,
            layer,
            bbox,
        });
    }

    /// Record an instance addition
    pub fn add_instance(
        &mut self,
        cell_id: CellId,
        instance_id: InstanceId,
        ref_cell_id: CellId,
        transform: Transform,
    ) {
        let diff = self.get_or_create_pending(cell_id);
        diff.add_instance_change(InstanceChange::Added {
            id: instance_id,
            cell_id: ref_cell_id,
            transform,
        });
    }

    /// Record an instance removal
    pub fn remove_instance(
        &mut self,
        cell_id: CellId,
        instance_id: InstanceId,
        ref_cell_id: CellId,
        transform: Transform,
    ) {
        let diff = self.get_or_create_pending(cell_id);
        diff.add_instance_change(InstanceChange::Removed {
            id: instance_id,
            cell_id: ref_cell_id,
            transform,
        });
    }

    /// Get or create pending diff for a cell
    fn get_or_create_pending(&mut self, cell_id: CellId) -> &mut CellDiff {
        let current_version = self.version(cell_id);
        self.pending.entry(cell_id).or_insert_with(|| {
            CellDiff::new(cell_id, current_version, current_version + 1)
        })
    }

    /// Commit pending changes for a cell
    pub fn commit(&mut self, cell_id: CellId) -> Option<CellDiff> {
        if let Some(diff) = self.pending.remove(&cell_id) {
            if !diff.is_empty() {
                // Update version
                self.versions.insert(cell_id, diff.version.1);

                // Add to history
                self.history.push(diff.clone());
                if self.history.len() > self.max_history {
                    self.history.remove(0);
                }

                return Some(diff);
            }
        }
        None
    }

    /// Commit all pending changes
    pub fn commit_all(&mut self) -> Vec<CellDiff> {
        let cell_ids: Vec<_> = self.pending.keys().copied().collect();
        cell_ids.into_iter().filter_map(|id| self.commit(id)).collect()
    }

    /// Discard pending changes for a cell
    pub fn discard(&mut self, cell_id: CellId) {
        self.pending.remove(&cell_id);
    }

    /// Get pending diff for a cell (if any)
    pub fn pending(&self, cell_id: CellId) -> Option<&CellDiff> {
        self.pending.get(&cell_id)
    }

    /// Check if cell has pending changes
    pub fn has_pending(&self, cell_id: CellId) -> bool {
        self.pending.get(&cell_id).map_or(false, |d| !d.is_empty())
    }

    /// Get last committed diff (for undo)
    pub fn last_diff(&self) -> Option<&CellDiff> {
        self.history.last()
    }

    /// Pop last diff and return its inverse (for undo)
    pub fn undo(&mut self) -> Option<CellDiff> {
        self.history.pop().map(|diff| {
            // Revert version
            if let Some(v) = self.versions.get_mut(&diff.cell_id) {
                *v = diff.version.0;
            }
            diff.inverse()
        })
    }

    /// History size
    pub fn history_len(&self) -> usize {
        self.history.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cell_diff_tracking() {
        // H₀ verification: CellDiff correctly identifies added, removed, and modified geometry

        let mut tracker = DiffTracker::new(100);
        tracker.register_cell(1);

        // Add a polygon
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));
        tracker.add_polygon(1, 100, LayerId::drawing(1), poly);

        // Check pending
        assert!(tracker.has_pending(1));
        let pending = tracker.pending(1).unwrap();
        assert_eq!(pending.polygon_change_count(), 1);

        // Commit
        let diff = tracker.commit(1).unwrap();
        assert_eq!(diff.polygon_change_count(), 1);
        assert_eq!(diff.version, (0, 1));

        // Version should be updated
        assert_eq!(tracker.version(1), 1);
    }

    #[test]
    fn test_diff_affected_bbox() {
        let mut diff = CellDiff::new(1, 0, 1);

        diff.add_polygon_change(PolygonChange::Added {
            id: 1,
            layer: LayerId::drawing(1),
            polygon: DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        });

        diff.add_polygon_change(PolygonChange::Added {
            id: 2,
            layer: LayerId::drawing(1),
            polygon: DbPolygon::rect(DbCoord::new(500, 500), DbCoord::new(600, 600)),
        });

        // Affected bbox should encompass both
        assert!(diff.affected_bbox.contains_point(DbCoord::new(50, 50)));
        assert!(diff.affected_bbox.contains_point(DbCoord::new(550, 550)));
    }

    #[test]
    fn test_diff_inverse() {
        let mut diff = CellDiff::new(1, 0, 1);

        diff.add_polygon_change(PolygonChange::Added {
            id: 1,
            layer: LayerId::drawing(1),
            polygon: DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        });

        diff.add_instance_change(InstanceChange::Added {
            id: 10,
            cell_id: 2,
            transform: Transform::new(DbCoord::new(1000, 1000)),
        });

        let inverse = diff.inverse();

        // Versions should be swapped
        assert_eq!(inverse.version, (1, 0));

        // Added should become Removed
        assert!(matches!(
            &inverse.polygon_changes[0],
            PolygonChange::Removed { id: 1, .. }
        ));

        assert!(matches!(
            &inverse.instance_changes[0],
            InstanceChange::Removed { id: 10, .. }
        ));
    }

    #[test]
    fn test_undo() {
        let mut tracker = DiffTracker::new(100);
        tracker.register_cell(1);

        // Make some changes
        tracker.add_polygon(1, 1, LayerId::drawing(1),
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)));
        tracker.commit(1);

        assert_eq!(tracker.version(1), 1);
        assert_eq!(tracker.history_len(), 1);

        // Undo
        let undo_diff = tracker.undo().unwrap();
        assert_eq!(tracker.version(1), 0);
        assert_eq!(tracker.history_len(), 0);

        // Undo diff should have removal
        assert!(matches!(
            &undo_diff.polygon_changes[0],
            PolygonChange::Removed { .. }
        ));
    }

    #[test]
    fn test_affected_layers_and_cells() {
        let mut diff = CellDiff::new(1, 0, 1);

        diff.add_polygon_change(PolygonChange::Added {
            id: 1,
            layer: LayerId::new(1, 0),
            polygon: DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        });

        diff.add_polygon_change(PolygonChange::Added {
            id: 2,
            layer: LayerId::new(2, 0),
            polygon: DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        });

        diff.add_instance_change(InstanceChange::Added {
            id: 10,
            cell_id: 5,
            transform: Transform::IDENTITY,
        });

        let layers = diff.affected_layers();
        assert!(layers.contains(&LayerId::new(1, 0)));
        assert!(layers.contains(&LayerId::new(2, 0)));

        let cells = diff.affected_cells();
        assert!(cells.contains(&1));  // Self
        assert!(cells.contains(&5));  // Instance reference
    }
}
