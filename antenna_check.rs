// Antenna Rule Check
// SEED F3: AntennaCheck - gate oxide antenna ratio checking
//
// H₀: AntennaCheck correctly identifies antenna ratio violations
//
// During plasma etching, charge accumulates on metal interconnects.
// If a metal wire connected to a gate oxide is too large relative to
// the gate area, the accumulated charge can damage the oxide.
//
// The "antenna ratio" = (metal area connected to gate) / (gate area)
// Foundries specify maximum allowed ratios per metal layer.
//
// Strategy:
// 1. For each gate polygon, trace connectivity upward through vias
// 2. At each metal layer, accumulate connected metal area
// 3. Check ratio against layer-specific limits
// 4. Diodes connected to the net discharge the antenna — subtract their area

use std::collections::HashMap;
use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;

/// Antenna rule for a specific layer
#[derive(Clone, Debug)]
pub struct AntennaRule {
    /// Metal layer being checked
    pub metal_layer: LayerId,
    /// Gate layer (typically poly)
    pub gate_layer: LayerId,
    /// Maximum allowed antenna ratio
    pub max_ratio: f64,
    /// Optional: diode layer that provides discharge path
    pub diode_layer: Option<LayerId>,
    /// Diode reduction factor (area of diode that counts as gate area equivalent)
    pub diode_factor: f64,
}

/// An antenna violation
#[derive(Clone, Debug)]
pub struct AntennaViolation {
    /// The rule that was violated
    pub rule_index: usize,
    /// Metal layer where violation occurs
    pub metal_layer: LayerId,
    /// Gate polygon index
    pub gate_index: usize,
    /// Computed antenna ratio
    pub ratio: f64,
    /// Maximum allowed ratio
    pub max_ratio: f64,
    /// Metal area contributing to antenna
    pub metal_area: f64,
    /// Gate area
    pub gate_area: f64,
    /// Location (bbox of the offending metal)
    pub location: DbBBox,
}

/// Input for antenna checking
pub struct AntennaInput {
    /// Polygons per layer
    pub layers: HashMap<LayerId, Vec<DbPolygon>>,
    /// Connectivity: maps (layer, poly_index) to net_id
    pub connectivity: HashMap<(LayerId, usize), u32>,
}

/// Result of antenna checking
#[derive(Clone, Debug)]
pub struct AntennaResult {
    /// All violations found
    pub violations: Vec<AntennaViolation>,
    /// Per-net antenna ratios for each metal layer
    pub net_ratios: HashMap<u32, Vec<(LayerId, f64)>>,
    /// Number of nets checked
    pub nets_checked: usize,
}

/// Run antenna rule checks
pub fn check_antenna(
    input: &AntennaInput,
    rules: &[AntennaRule],
) -> AntennaResult {
    let mut violations = Vec::new();
    let mut net_ratios: HashMap<u32, Vec<(LayerId, f64)>> = HashMap::new();

    // Group gate polygons by net
    // For each rule, find all gates and their nets
    let mut nets_with_gates: HashMap<u32, Vec<(usize, /*rule_idx*/ usize)>> = HashMap::new();

    for (rule_idx, rule) in rules.iter().enumerate() {
        if let Some(gate_polys) = input.layers.get(&rule.gate_layer) {
            for (gi, _gate) in gate_polys.iter().enumerate() {
                if let Some(&net_id) = input.connectivity.get(&(rule.gate_layer, gi)) {
                    nets_with_gates.entry(net_id).or_default().push((gi, rule_idx));
                }
            }
        }
    }

    let nets_checked = nets_with_gates.len();

    // For each net that has gates, compute antenna ratios
    for (&net_id, gate_entries) in &nets_with_gates {
        for &(gate_idx, rule_idx) in gate_entries {
            let rule = &rules[rule_idx];
            let gate_polys = &input.layers[&rule.gate_layer];
            let gate_area = gate_polys[gate_idx].area().unsigned_abs() as f64;

            if gate_area <= 0.0 {
                continue;
            }

            // Compute metal area on the rule's metal layer connected to this net
            let metal_area = compute_net_layer_area(
                &input.layers,
                &input.connectivity,
                net_id,
                rule.metal_layer,
            );

            // Subtract diode contribution if applicable
            let diode_reduction = if let Some(diode_layer) = rule.diode_layer {
                let diode_area = compute_net_layer_area(
                    &input.layers,
                    &input.connectivity,
                    net_id,
                    diode_layer,
                );
                diode_area * rule.diode_factor
            } else {
                0.0
            };

            let effective_gate_area = gate_area + diode_reduction;
            let ratio = if effective_gate_area > 0.0 {
                metal_area / effective_gate_area
            } else {
                0.0
            };

            net_ratios.entry(net_id).or_default().push((rule.metal_layer, ratio));

            if ratio > rule.max_ratio {
                // Find the bbox of the metal causing the violation
                let metal_bbox = compute_net_layer_bbox(
                    &input.layers,
                    &input.connectivity,
                    net_id,
                    rule.metal_layer,
                );

                violations.push(AntennaViolation {
                    rule_index: rule_idx,
                    metal_layer: rule.metal_layer,
                    gate_index: gate_idx,
                    ratio,
                    max_ratio: rule.max_ratio,
                    metal_area,
                    gate_area,
                    location: metal_bbox,
                });
            }
        }
    }

    AntennaResult {
        violations,
        net_ratios,
        nets_checked,
    }
}

/// Compute total area of polygons on a specific layer belonging to a net
fn compute_net_layer_area(
    layers: &HashMap<LayerId, Vec<DbPolygon>>,
    connectivity: &HashMap<(LayerId, usize), u32>,
    net_id: u32,
    layer: LayerId,
) -> f64 {
    let polys = match layers.get(&layer) {
        Some(p) => p,
        None => return 0.0,
    };

    let mut total = 0.0;
    for (i, poly) in polys.iter().enumerate() {
        if connectivity.get(&(layer, i)) == Some(&net_id) {
            total += poly.area().unsigned_abs() as f64;
        }
    }
    total
}

/// Compute bbox of polygons on a specific layer belonging to a net
fn compute_net_layer_bbox(
    layers: &HashMap<LayerId, Vec<DbPolygon>>,
    connectivity: &HashMap<(LayerId, usize), u32>,
    net_id: u32,
    layer: LayerId,
) -> DbBBox {
    let polys = match layers.get(&layer) {
        Some(p) => p,
        None => return DbBBox::EMPTY,
    };

    let mut bbox = DbBBox::EMPTY;
    for (i, poly) in polys.iter().enumerate() {
        if connectivity.get(&(layer, i)) == Some(&net_id) {
            bbox = bbox.union(&poly.bbox());
        }
    }
    bbox
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_antenna() {
        // H₀ verification: Small metal area / gate area → no violation

        let mut layers = HashMap::new();
        // Gate: 100x100 = 10000 area
        layers.insert(LayerId::new(5, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        ]);
        // Metal: 200x100 = 20000 area (ratio = 2.0, limit = 100.0)
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(200, 100)),
        ]);

        let mut connectivity = HashMap::new();
        connectivity.insert((LayerId::new(5, 0), 0), 1); // net 1
        connectivity.insert((LayerId::new(1, 0), 0), 1); // net 1

        let input = AntennaInput { layers, connectivity };
        let rules = vec![AntennaRule {
            metal_layer: LayerId::new(1, 0),
            gate_layer: LayerId::new(5, 0),
            max_ratio: 100.0,
            diode_layer: None,
            diode_factor: 0.0,
        }];

        let result = check_antenna(&input, &rules);
        assert!(result.violations.is_empty(), "Small ratio should have no violations");
        assert_eq!(result.nets_checked, 1);
    }

    #[test]
    fn test_antenna_violation() {
        // Large metal / small gate → violation

        let mut layers = HashMap::new();
        // Gate: 10x10 = 100 area
        layers.insert(LayerId::new(5, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(10, 10)),
        ]);
        // Metal: 1000x1000 = 1000000 area (ratio = 10000, limit = 100)
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000)),
        ]);

        let mut connectivity = HashMap::new();
        connectivity.insert((LayerId::new(5, 0), 0), 1);
        connectivity.insert((LayerId::new(1, 0), 0), 1);

        let input = AntennaInput { layers, connectivity };
        let rules = vec![AntennaRule {
            metal_layer: LayerId::new(1, 0),
            gate_layer: LayerId::new(5, 0),
            max_ratio: 100.0,
            diode_layer: None,
            diode_factor: 0.0,
        }];

        let result = check_antenna(&input, &rules);
        assert_eq!(result.violations.len(), 1);
        assert!(result.violations[0].ratio > 100.0);
    }

    #[test]
    fn test_diode_reduction() {
        // Diode reduces effective antenna ratio

        let mut layers = HashMap::new();
        // Gate: 10x10 = 100 area
        layers.insert(LayerId::new(5, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(10, 10)),
        ]);
        // Metal: 500x500 = 250000 area (ratio without diode = 2500, limit = 100)
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(500, 500)),
        ]);
        // Diode: 100x100 = 10000 area (factor 1.0 → effective gate = 100 + 10000 = 10100)
        // Ratio with diode: 250000 / 10100 ≈ 24.75, well under 100
        layers.insert(LayerId::new(20, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
        ]);

        let mut connectivity = HashMap::new();
        connectivity.insert((LayerId::new(5, 0), 0), 1);
        connectivity.insert((LayerId::new(1, 0), 0), 1);
        connectivity.insert((LayerId::new(20, 0), 0), 1);

        let input = AntennaInput { layers, connectivity };
        let rules = vec![AntennaRule {
            metal_layer: LayerId::new(1, 0),
            gate_layer: LayerId::new(5, 0),
            max_ratio: 100.0,
            diode_layer: Some(LayerId::new(20, 0)),
            diode_factor: 1.0,
        }];

        let result = check_antenna(&input, &rules);
        assert!(result.violations.is_empty(),
            "Diode should reduce ratio below limit");
    }

    #[test]
    fn test_multiple_nets() {
        // Two nets, only one has a violation

        let mut layers = HashMap::new();
        // Two gates
        layers.insert(LayerId::new(5, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),     // net 1: gate area 10000
            DbPolygon::rect(DbCoord::new(500, 0), DbCoord::new(510, 10)),     // net 2: gate area 100
        ]);
        // Two metals
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(200, 100)),     // net 1: 20000 (ratio 2.0)
            DbPolygon::rect(DbCoord::new(500, 0), DbCoord::new(1500, 100)),  // net 2: 100000 (ratio 1000)
        ]);

        let mut connectivity = HashMap::new();
        connectivity.insert((LayerId::new(5, 0), 0), 1);
        connectivity.insert((LayerId::new(1, 0), 0), 1);
        connectivity.insert((LayerId::new(5, 0), 1), 2);
        connectivity.insert((LayerId::new(1, 0), 1), 2);

        let input = AntennaInput { layers, connectivity };
        let rules = vec![AntennaRule {
            metal_layer: LayerId::new(1, 0),
            gate_layer: LayerId::new(5, 0),
            max_ratio: 100.0,
            diode_layer: None,
            diode_factor: 0.0,
        }];

        let result = check_antenna(&input, &rules);
        assert_eq!(result.nets_checked, 2);
        assert_eq!(result.violations.len(), 1, "Only net 2 should violate");
    }

    #[test]
    fn test_no_gate_no_check() {
        // Metal with no gate connection → nothing to check

        let mut layers = HashMap::new();
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(10000, 10000)),
        ]);

        let mut connectivity = HashMap::new();
        connectivity.insert((LayerId::new(1, 0), 0), 1);

        let input = AntennaInput { layers, connectivity };
        let rules = vec![AntennaRule {
            metal_layer: LayerId::new(1, 0),
            gate_layer: LayerId::new(5, 0),
            max_ratio: 100.0,
            diode_layer: None,
            diode_factor: 0.0,
        }];

        let result = check_antenna(&input, &rules);
        assert!(result.violations.is_empty());
        assert_eq!(result.nets_checked, 0, "No nets with gates to check");
    }

    #[test]
    fn test_multiple_metal_on_same_net() {
        // Multiple metal polygons on same net contribute to total area

        let mut layers = HashMap::new();
        // Gate: 10x10 = 100
        layers.insert(LayerId::new(5, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(10, 10)),
        ]);
        // Three metals on same net: each 200x200 = 40000, total = 120000
        // Ratio = 120000/100 = 1200, limit = 1000
        layers.insert(LayerId::new(1, 0), vec![
            DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(200, 200)),
            DbPolygon::rect(DbCoord::new(300, 0), DbCoord::new(500, 200)),
            DbPolygon::rect(DbCoord::new(600, 0), DbCoord::new(800, 200)),
        ]);

        let mut connectivity = HashMap::new();
        connectivity.insert((LayerId::new(5, 0), 0), 1);
        connectivity.insert((LayerId::new(1, 0), 0), 1);
        connectivity.insert((LayerId::new(1, 0), 1), 1);
        connectivity.insert((LayerId::new(1, 0), 2), 1);

        let input = AntennaInput { layers, connectivity };
        let rules = vec![AntennaRule {
            metal_layer: LayerId::new(1, 0),
            gate_layer: LayerId::new(5, 0),
            max_ratio: 1000.0,
            diode_layer: None,
            diode_factor: 0.0,
        }];

        let result = check_antenna(&input, &rules);
        assert_eq!(result.violations.len(), 1);
        assert!(
            (result.violations[0].ratio - 1200.0).abs() < 1.0,
            "Ratio should be ~1200, got {}",
            result.violations[0].ratio
        );
    }

    #[test]
    fn test_empty_input() {
        let input = AntennaInput {
            layers: HashMap::new(),
            connectivity: HashMap::new(),
        };
        let rules = vec![AntennaRule {
            metal_layer: LayerId::new(1, 0),
            gate_layer: LayerId::new(5, 0),
            max_ratio: 100.0,
            diode_layer: None,
            diode_factor: 0.0,
        }];

        let result = check_antenna(&input, &rules);
        assert!(result.violations.is_empty());
        assert_eq!(result.nets_checked, 0);
    }
}
