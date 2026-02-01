// Semiconductor Geometry Engine
// Part of web_commandlette - layout viewer and DRC visualization
//
// THREE INSIGHTS:
// 1. Sub-Linear DRC - O(log n) via LSH + Bloom filters
// 2. Litho-Aware Cursor - Real-time as-printed contour at 60fps
// 3. Differential Hierarchy - O(1) instance propagation
//
// Architecture:
// - This module: pure compute engine (no UI)
// - commandlette/layout_viewer.rs: UI that consumes this engine

pub mod coord;
pub mod layer;
pub mod polygon;
pub mod cell;
pub mod rtree;
pub mod gdsii_read;
pub mod gdsii_write;
pub mod layer_stack;
pub mod lsh_index;
pub mod bloom_clean;
pub mod violation_nbhd;
pub mod psf_kernel;
pub mod cell_diff;
pub mod instance_tree;
pub mod diff_propagate;
pub mod drc_incremental;
pub mod contour_extract;
pub mod boolean;
pub mod sizing;
pub mod clip;
pub mod edge;
pub mod merge;
pub mod select;
pub mod aerial_image;
pub mod tile_cache;
pub mod litho_cursor;
pub mod lazy_flatten;
pub mod hier_drc;
pub mod net_extract;
pub mod density_check;
pub mod antenna_check;
pub mod via_check;
pub mod erc;
pub mod lvs;
pub mod parasitic_extract;
pub mod probabilistic_drc;

pub use coord::{DbCoord, DbBBox};
pub use layer::{LayerId, LayerDefinition, LayerPurpose, FillPattern, LayerMap};
pub use polygon::{DbPolygon, DbPolygonWithHoles, Winding};
pub use cell::{Cell, CellId, CellInstance, CellLibrary, CellName, Transform, Rotation, ArrayRef};
pub use rtree::{RTree, RTreeElement, RTreeConfig};
pub use gdsii_read::{parse_gdsii, parse_gdsii_file, GdsiiReader};
pub use gdsii_write::{write_gdsii, write_gdsii_file, GdsiiWriter};
pub use layer_stack::{LayerStack, ProcessLayerId, ProcessLayerDef, LayerType, DrcRule, DrcRuleType};
pub use lsh_index::{LshIndex, LshConfig, LshGeometry, LshStats};
pub use bloom_clean::{BloomClean, CleanStatus};
pub use violation_nbhd::{DrcViolation, ViolationNeighborhood, ViolationManager, ViolationSeverity};
pub use psf_kernel::{PsfKernel, PsfParams, ResistModel};
pub use cell_diff::{CellDiff, DiffTracker, PolygonChange, InstanceChange};
pub use instance_tree::{InstanceTree, InstancePathId, InstanceNode, InstancePath};
pub use diff_propagate::{DiffPropagator, PropagatedDiff, BatchPropagator};
pub use drc_incremental::{DrcIncremental, DrcConfig, DrcStats, DrcGeometry};
pub use contour_extract::{ContourExtractor, Contour, ContourPoint};
pub use boolean::{boolean_op, intersect, union, subtract, xor, BoolOp};
pub use sizing::{size_polygon, grow, shrink, SizeConfig, SizeDirection, CornerStyle};
pub use clip::{clip_polygon_to_rect, clip_polygons_to_rect, is_inside_rect, is_outside_rect};
pub use edge::{DbEdge, EdgeOrientation, EdgeType, extract_edges, classify_edges, find_facing_edge_pairs};
pub use merge::{merge_polygons, total_covered_area};
pub use select::{SelectCriteria, select_polygons, select_indices, select_at_point, select_interacting, compute_stats, PolygonStats};
pub use aerial_image::{AerialImage, rasterize_polygons};
pub use tile_cache::{TileCache, TileCacheConfig, TileAddr, TileCacheStats};
pub use litho_cursor::{LithoCursor, LithoCursorConfig, LithoCursorResult};
pub use lazy_flatten::{LazyFlatten, FlattenResult, FlattenedPolygon};
pub use hier_drc::{HierDrc, HierDrcStats, HierViolation, DrcRuleCheck, DrcCheckType, ViolationType, CellCheckResult};
pub use net_extract::{extract_nets, Net, NetId, NetExtractInput, NetExtractResult, ViaDefinition, NetLabel};
pub use density_check::{check_density, generate_fill, DensityConfig, DensityResult, DensityWindow, DensityViolation, DensityViolationType};
pub use antenna_check::{check_antenna, AntennaRule, AntennaViolation, AntennaInput, AntennaResult};
pub use via_check::{check_vias, ViaRule, ViaViolation, ViaViolationType, ViaCheckInput, ViaCheckResult};
pub use erc::{check_erc, ErcInput, ErcResult, ErcViolation, ErcViolationType, ErcSeverity, Port, PortDirection};
pub use lvs::{compare_lvs, LvsInput, LvsResult, LvsMismatch, LvsMismatchType, SchematicNet, LayoutNet};
pub use parasitic_extract::{extract_parasitics, ParasiticInput, ParasiticResult, LayerElectricalProps, SegmentParasitic, CouplingCap};
pub use probabilistic_drc::{ProbabilisticDrc, ProcessVariation, ProbabilisticResult, VariationParam};

// IMPLEMENTED SEEDS (37 of 37):
//
// Foundation (A):
//   A1: coord.rs        - DbCoord, DbBBox (exact i64 arithmetic)
//   A2: polygon.rs      - DbPolygon, DbPolygonWithHoles, Winding
//   A3: layer.rs        - LayerId, LayerDefinition, LayerMap
//   A4: cell.rs         - Cell, CellInstance, CellLibrary, Transform
//   A5: gdsii_read.rs   - GdsiiReader, parse_gdsii (GDSII binary parser)
//   A6: gdsii_write.rs  - GdsiiWriter, write_gdsii (GDSII binary output)
//   A7: rtree.rs        - RTree spatial index (STR bulk loading)
//   A8: layer_stack.rs  - LayerStack, ProcessLayerDef, DrcRule
//
// Insight #1 - Sub-Linear DRC (C):
//   C1: lsh_index.rs       - LshIndex (grid-based LSH, O(log n) candidate pairs)
//   C2: bloom_clean.rs     - BloomClean (zero false negative clean tracking)
//   C3: violation_nbhd.rs  - ViolationManager, ViolationNeighborhood
//   C4: probabilistic_drc.rs - ProbabilisticDrc (variation-aware DRC)
//   C5: drc_incremental.rs - DrcIncremental (full incremental DRC engine)
//
// Insight #2 - Litho-Aware Cursor (D):
//   D1: psf_kernel.rs      - PsfKernel (optical PSF, Gaussian convolution)
//   D2: aerial_image.rs    - AerialImage (polygon rasterization + PSF convolution)
//   D3: tile_cache.rs      - TileCache (LRU-cached aerial image tiles)
//   D4: contour_extract.rs - ContourExtractor (marching squares contour)
//   D5: litho_cursor.rs    - LithoCursor (real-time as-printed contour)
//
// Geometry Operations (B):
//   B1: boolean.rs         - Boolean AND/OR/XOR/SUBTRACT on polygons
//   B2: sizing.rs          - Grow/shrink polygons by offset distance
//   B3: clip.rs            - Sutherland-Hodgman polygon-to-rectangle clipping
//   B4: edge.rs            - Edge extraction, classification, distance computation
//   B5: merge.rs           - Merge overlapping/touching polygons into minimal set
//   B6: select.rs          - Spatial selection, geometric queries, statistics
//
// Insight #3 - Differential Hierarchy (E):
//   E1: cell_diff.rs       - CellDiff, DiffTracker (change tracking)
//   E2: instance_tree.rs   - InstanceTree, InstancePathId (hierarchy traversal)
//   E3: diff_propagate.rs  - DiffPropagator, PropagatedDiff (O(1) propagation)
//   E4: lazy_flatten.rs    - LazyFlatten (on-demand hierarchy flattening)
//   E5: hier_drc.rs        - HierDrc (hierarchy-aware DRC with cell caching)
//
// Integration / Application (F):
//   F1: net_extract.rs      - NetExtract (electrical connectivity extraction)
//   F2: density_check.rs    - DensityCheck (metal density / fill analysis)
//   F3: antenna_check.rs    - AntennaCheck (gate oxide antenna ratio)
//   F4: via_check.rs        - ViaCheck (via enclosure, size, spacing)
//   F5: erc.rs              - ERC (electrical rule checking)
//   F6: lvs.rs              - LVS (layout vs schematic comparison)
//   F7: parasitic_extract.rs - ParasiticExtract (R/C extraction from geometry)
//
// ALL SEEDS IMPLEMENTED
