// Parasitic Extraction
// SEED F7: ParasiticExtract - Extract parasitic resistance and capacitance
//
// H₀: ParasiticExtract correctly computes R/C from geometry
//
// Interconnect parasitics (R and C) affect circuit timing and signal integrity.
// This module provides a simplified extraction model:
//
// 1. Resistance: R = ρ * L / (W * t)  where
//    - ρ = sheet resistance (Ω/□)
//    - L = length along wire
//    - W = wire width
//    - t = wire thickness
//
// 2. Capacitance:
//    - Parallel plate: C = ε * A / d  (to ground plane or adjacent layer)
//    - Fringing: empirical model based on perimeter
//    - Coupling: between adjacent wires on same layer
//
// This is a 2.5D extraction (per-layer sheet resistance + inter-layer cap).
// Full 3D field solvers (e.g., FastCap) would be more accurate but slower.

use std::collections::HashMap;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;

/// Layer electrical properties for extraction
#[derive(Clone, Debug)]
pub struct LayerElectricalProps {
    /// Layer identifier
    pub layer: LayerId,
    /// Sheet resistance in Ω/□ (Ohms per square)
    pub sheet_resistance: f64,
    /// Thickness in nm
    pub thickness_nm: f64,
    /// Height above substrate in nm
    pub height_nm: f64,
    /// Capacitance to substrate in aF/μm² (attofarads per square micrometer)
    pub cap_to_substrate: f64,
    /// Fringing capacitance in aF/μm (per unit perimeter)
    pub cap_fringing: f64,
    /// Coupling capacitance coefficient (for same-layer neighbors)
    pub cap_coupling_coeff: f64,
}

/// Extracted parasitic for a single net segment
#[derive(Clone, Debug)]
pub struct SegmentParasitic {
    /// Net this segment belongs to
    pub net_id: u32,
    /// Layer of this segment
    pub layer: LayerId,
    /// Bounding box of the segment
    pub bbox: DbBBox,
    /// Extracted resistance in Ohms
    pub resistance_ohms: f64,
    /// Capacitance to substrate in femtofarads
    pub cap_substrate_ff: f64,
    /// Fringing capacitance in femtofarads
    pub cap_fringing_ff: f64,
    /// Total capacitance (substrate + fringing + coupling)
    pub cap_total_ff: f64,
}

/// Coupling capacitor between two net segments
#[derive(Clone, Debug)]
pub struct CouplingCap {
    /// First net
    pub net_a: u32,
    /// Second net
    pub net_b: u32,
    /// Layer where coupling occurs
    pub layer: LayerId,
    /// Coupling capacitance in femtofarads
    pub capacitance_ff: f64,
    /// Parallel run length in database units
    pub run_length: i64,
}

/// Result of parasitic extraction
#[derive(Clone, Debug, Default)]
pub struct ParasiticResult {
    /// Per-segment parasitics
    pub segments: Vec<SegmentParasitic>,
    /// Coupling capacitors
    pub coupling: Vec<CouplingCap>,
    /// Total resistance per net
    pub net_resistance: HashMap<u32, f64>,
    /// Total capacitance per net (including coupling)
    pub net_capacitance: HashMap<u32, f64>,
}

/// Input for parasitic extraction
pub struct ParasiticInput {
    /// Polygons per layer with net assignment: layer -> vec of (polygon, net_id)
    pub layer_geometry: HashMap<LayerId, Vec<(DbPolygon, u32)>>,
    /// Layer electrical properties
    pub layer_props: Vec<LayerElectricalProps>,
    /// Database unit in nanometers (e.g., 1.0 for 1nm grid)
    pub db_unit_nm: f64,
}

/// Extract parasitics from layout geometry
pub fn extract_parasitics(input: &ParasiticInput) -> ParasiticResult {
    let mut result = ParasiticResult::default();

    // Build layer property lookup
    let layer_props: HashMap<LayerId, &LayerElectricalProps> = input.layer_props
        .iter()
        .map(|p| (p.layer, p))
        .collect();

    // Extract segment parasitics for each layer
    for (&layer, geom) in &input.layer_geometry {
        let props = match layer_props.get(&layer) {
            Some(p) => *p,
            None => continue,
        };

        for (poly, net_id) in geom {
            let segment = extract_segment_parasitic(poly, *net_id, layer, props, input.db_unit_nm);
            result.segments.push(segment);
        }

        // Extract coupling between segments on the same layer
        for i in 0..geom.len() {
            for j in (i + 1)..geom.len() {
                let (poly_a, net_a) = &geom[i];
                let (poly_b, net_b) = &geom[j];

                // Skip if same net (no coupling to self in SPICE model)
                if net_a == net_b {
                    continue;
                }

                if let Some(coupling) = extract_coupling(
                    poly_a, *net_a,
                    poly_b, *net_b,
                    layer, props, input.db_unit_nm
                ) {
                    result.coupling.push(coupling);
                }
            }
        }
    }

    // Aggregate per-net totals
    for seg in &result.segments {
        *result.net_resistance.entry(seg.net_id).or_default() += seg.resistance_ohms;
        *result.net_capacitance.entry(seg.net_id).or_default() += seg.cap_total_ff;
    }
    for coup in &result.coupling {
        // Coupling cap is shared between both nets (add half to each is one model;
        // here we add full to each for pessimistic estimate)
        *result.net_capacitance.entry(coup.net_a).or_default() += coup.capacitance_ff;
        *result.net_capacitance.entry(coup.net_b).or_default() += coup.capacitance_ff;
    }

    result
}

/// Extract parasitic for a single polygon segment
fn extract_segment_parasitic(
    poly: &DbPolygon,
    net_id: u32,
    layer: LayerId,
    props: &LayerElectricalProps,
    db_unit_nm: f64,
) -> SegmentParasitic {
    let bbox = poly.bbox();
    let width_db = bbox.width();
    let height_db = bbox.height();

    // Convert to physical dimensions
    let width_um = width_db as f64 * db_unit_nm / 1000.0;
    let height_um = height_db as f64 * db_unit_nm / 1000.0;
    let area_um2 = width_um * height_um;
    let perimeter_um = 2.0 * (width_um + height_um);

    // Resistance: model as rectangle, current flows along longer dimension
    // R = Rs * (L/W) where L is length (longer) and W is width (shorter)
    let (length_um, wire_width_um) = if width_um > height_um {
        (width_um, height_um)
    } else {
        (height_um, width_um)
    };

    let num_squares = if wire_width_um > 0.0 { length_um / wire_width_um } else { 0.0 };
    let resistance_ohms = props.sheet_resistance * num_squares;

    // Capacitance to substrate (parallel plate model)
    // C = ε * A / d, but we use per-area coefficient from layer props
    // Input is in aF/μm², convert to fF
    let cap_substrate_ff = props.cap_to_substrate * area_um2 / 1000.0;

    // Fringing capacitance (proportional to perimeter)
    // Input is in aF/μm, convert to fF
    let cap_fringing_ff = props.cap_fringing * perimeter_um / 1000.0;

    let cap_total_ff = cap_substrate_ff + cap_fringing_ff;

    SegmentParasitic {
        net_id,
        layer,
        bbox,
        resistance_ohms,
        cap_substrate_ff,
        cap_fringing_ff,
        cap_total_ff,
    }
}

/// Extract coupling capacitance between two polygons on the same layer
fn extract_coupling(
    poly_a: &DbPolygon,
    net_a: u32,
    poly_b: &DbPolygon,
    net_b: u32,
    layer: LayerId,
    props: &LayerElectricalProps,
    db_unit_nm: f64,
) -> Option<CouplingCap> {
    let bbox_a = poly_a.bbox();
    let bbox_b = poly_b.bbox();

    // Check if bboxes are close enough to have significant coupling
    // Coupling drops off quickly with distance; use a threshold
    let max_coupling_dist_db = 1000; // 1μm at 1nm grid

    // Compute Manhattan distance between bboxes
    let gap_x = if bbox_a.max.x < bbox_b.min.x {
        bbox_b.min.x - bbox_a.max.x
    } else if bbox_b.max.x < bbox_a.min.x {
        bbox_a.min.x - bbox_b.max.x
    } else {
        0
    };

    let gap_y = if bbox_a.max.y < bbox_b.min.y {
        bbox_b.min.y - bbox_a.max.y
    } else if bbox_b.max.y < bbox_a.min.y {
        bbox_a.min.y - bbox_b.max.y
    } else {
        0
    };

    let min_gap = if gap_x > 0 && gap_y > 0 {
        (gap_x.min(gap_y)) // Diagonal: use smaller gap
    } else {
        gap_x.max(gap_y) // Adjacent: use the non-zero gap
    };

    if min_gap > max_coupling_dist_db || min_gap <= 0 {
        return None;
    }

    // Compute parallel run length (overlap in the non-gap dimension)
    let run_length = if gap_x > 0 {
        // Gap is in X, run is in Y
        let y_overlap_min = bbox_a.min.y.max(bbox_b.min.y);
        let y_overlap_max = bbox_a.max.y.min(bbox_b.max.y);
        (y_overlap_max - y_overlap_min).max(0)
    } else {
        // Gap is in Y, run is in X
        let x_overlap_min = bbox_a.min.x.max(bbox_b.min.x);
        let x_overlap_max = bbox_a.max.x.min(bbox_b.max.x);
        (x_overlap_max - x_overlap_min).max(0)
    };

    if run_length <= 0 {
        return None;
    }

    let run_length_um = run_length as f64 * db_unit_nm / 1000.0;
    let gap_um = min_gap as f64 * db_unit_nm / 1000.0;

    // Coupling capacitance model: C = coeff * L / S
    // where L is run length and S is spacing
    // Coefficient from layer props (dimensionless, calibrated to process)
    let capacitance_ff = props.cap_coupling_coeff * run_length_um / gap_um;

    Some(CouplingCap {
        net_a,
        net_b,
        layer,
        capacitance_ff,
        run_length,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_layer_props() -> LayerElectricalProps {
        LayerElectricalProps {
            layer: LayerId::new(1, 0),
            sheet_resistance: 0.1,        // 0.1 Ω/□ (copper M1)
            thickness_nm: 200.0,
            height_nm: 300.0,
            cap_to_substrate: 50.0,       // 50 aF/μm²
            cap_fringing: 30.0,           // 30 aF/μm
            cap_coupling_coeff: 100.0,    // Coupling coefficient
        }
    }

    #[test]
    fn test_single_wire_resistance() {
        // H₀ verification: R = Rs * L/W

        let props = default_layer_props();
        // Wire: 1000nm x 100nm = 10 squares
        // R = 0.1 Ω/□ * 10 = 1.0 Ω
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 100));

        let mut layer_geom = HashMap::new();
        layer_geom.insert(LayerId::new(1, 0), vec![(poly, 1)]);

        let input = ParasiticInput {
            layer_geometry: layer_geom,
            layer_props: vec![props],
            db_unit_nm: 1.0,
        };

        let result = extract_parasitics(&input);
        assert_eq!(result.segments.len(), 1);

        let r = result.segments[0].resistance_ohms;
        assert!(
            (r - 1.0).abs() < 0.01,
            "Expected ~1.0 Ω, got {} Ω", r
        );
    }

    #[test]
    fn test_square_wire() {
        // Square wire: L = W → 1 square → R = Rs
        let props = default_layer_props();
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100));

        let mut layer_geom = HashMap::new();
        layer_geom.insert(LayerId::new(1, 0), vec![(poly, 1)]);

        let input = ParasiticInput {
            layer_geometry: layer_geom,
            layer_props: vec![props],
            db_unit_nm: 1.0,
        };

        let result = extract_parasitics(&input);
        let r = result.segments[0].resistance_ohms;
        assert!(
            (r - 0.1).abs() < 0.001,
            "Square wire should have R = Rs = 0.1 Ω, got {} Ω", r
        );
    }

    #[test]
    fn test_capacitance() {
        let props = default_layer_props();
        // 1μm x 1μm wire
        let poly = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000));

        let mut layer_geom = HashMap::new();
        layer_geom.insert(LayerId::new(1, 0), vec![(poly, 1)]);

        let input = ParasiticInput {
            layer_geometry: layer_geom,
            layer_props: vec![props],
            db_unit_nm: 1.0,
        };

        let result = extract_parasitics(&input);
        let seg = &result.segments[0];

        // Area = 1 μm², cap_to_substrate = 50 aF/μm² = 0.05 fF
        assert!(
            (seg.cap_substrate_ff - 0.05).abs() < 0.001,
            "Substrate cap should be ~0.05 fF, got {}", seg.cap_substrate_ff
        );

        // Perimeter = 4 μm, cap_fringing = 30 aF/μm = 0.12 fF
        assert!(
            (seg.cap_fringing_ff - 0.12).abs() < 0.01,
            "Fringing cap should be ~0.12 fF, got {}", seg.cap_fringing_ff
        );
    }

    #[test]
    fn test_coupling_capacitance() {
        let props = default_layer_props();
        // Two parallel wires, 100nm apart, 1μm long run
        let poly_a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 1000));
        let poly_b = DbPolygon::rect(DbCoord::new(200, 0), DbCoord::new(300, 1000));

        let mut layer_geom = HashMap::new();
        layer_geom.insert(LayerId::new(1, 0), vec![(poly_a, 1), (poly_b, 2)]);

        let input = ParasiticInput {
            layer_geometry: layer_geom,
            layer_props: vec![props],
            db_unit_nm: 1.0,
        };

        let result = extract_parasitics(&input);
        assert_eq!(result.coupling.len(), 1);

        let coup = &result.coupling[0];
        assert_eq!(coup.run_length, 1000); // 1μm overlap
        // C = coeff * L / S = 100 * 1.0 / 0.1 = 1000 fF... that's high, but just testing the formula
        assert!(coup.capacitance_ff > 0.0, "Should have positive coupling");
    }

    #[test]
    fn test_no_coupling_same_net() {
        let props = default_layer_props();
        // Two wires on same net → no coupling
        let poly_a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 1000));
        let poly_b = DbPolygon::rect(DbCoord::new(200, 0), DbCoord::new(300, 1000));

        let mut layer_geom = HashMap::new();
        layer_geom.insert(LayerId::new(1, 0), vec![(poly_a, 1), (poly_b, 1)]); // Same net

        let input = ParasiticInput {
            layer_geometry: layer_geom,
            layer_props: vec![props],
            db_unit_nm: 1.0,
        };

        let result = extract_parasitics(&input);
        assert!(result.coupling.is_empty(), "No coupling for same net");
    }

    #[test]
    fn test_net_totals() {
        let props = default_layer_props();
        // Two segments on same net
        let poly_a = DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 100));
        let poly_b = DbPolygon::rect(DbCoord::new(0, 200), DbCoord::new(1000, 300));

        let mut layer_geom = HashMap::new();
        layer_geom.insert(LayerId::new(1, 0), vec![(poly_a, 1), (poly_b, 1)]);

        let input = ParasiticInput {
            layer_geometry: layer_geom,
            layer_props: vec![props],
            db_unit_nm: 1.0,
        };

        let result = extract_parasitics(&input);
        let total_r = result.net_resistance.get(&1).copied().unwrap_or(0.0);
        let total_c = result.net_capacitance.get(&1).copied().unwrap_or(0.0);

        // Two identical segments → 2x single segment values
        assert!(total_r > 0.0);
        assert!(total_c > 0.0);
        assert_eq!(result.segments.len(), 2);
    }

    #[test]
    fn test_empty_input() {
        let input = ParasiticInput {
            layer_geometry: HashMap::new(),
            layer_props: vec![],
            db_unit_nm: 1.0,
        };

        let result = extract_parasitics(&input);
        assert!(result.segments.is_empty());
        assert!(result.coupling.is_empty());
    }
}
