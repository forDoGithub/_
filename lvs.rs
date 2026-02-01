// Layout vs Schematic
// SEED F6: LVS - Compare extracted layout netlist to schematic netlist
//
// H₀: LVS correctly identifies mismatches between layout and schematic
//
// LVS is the final verification step before tapeout:
// 1. Extract netlist from layout (using net_extract)
// 2. Compare to reference schematic netlist
// 3. Report any differences (extra nets, missing nets, misconnections)
//
// This is a simplified LVS that compares net connectivity rather than
// full device extraction. Full LVS would also extract transistor W/L,
// resistors, capacitors, etc.

use std::collections::{HashMap, HashSet};

/// A schematic net for comparison
#[derive(Clone, Debug)]
pub struct SchematicNet {
    /// Net name
    pub name: String,
    /// Instance pins connected to this net: (instance_name, pin_name)
    pub connections: Vec<(String, String)>,
}

/// A layout net for comparison
#[derive(Clone, Debug)]
pub struct LayoutNet {
    /// Net ID from extraction
    pub id: u32,
    /// Net name (if labeled)
    pub name: Option<String>,
    /// Instance pins connected: (instance_name, pin_name)
    pub connections: Vec<(String, String)>,
}

/// An LVS mismatch
#[derive(Clone, Debug)]
pub struct LvsMismatch {
    /// Type of mismatch
    pub mismatch_type: LvsMismatchType,
    /// Net name in schematic (if applicable)
    pub schematic_net: Option<String>,
    /// Net id in layout (if applicable)
    pub layout_net_id: Option<u32>,
    /// Description
    pub message: String,
}

/// Types of LVS mismatches
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LvsMismatchType {
    /// Net exists in schematic but not in layout
    MissingNet,
    /// Net exists in layout but not in schematic
    ExtraNet,
    /// Net connections differ between schematic and layout
    ConnectionMismatch,
    /// Instance exists in schematic but not in layout
    MissingInstance,
    /// Instance exists in layout but not in schematic
    ExtraInstance,
    /// Nets are swapped (A connects to B's pins and vice versa)
    SwappedNets,
}

/// Input for LVS comparison
pub struct LvsInput {
    /// Schematic nets
    pub schematic_nets: Vec<SchematicNet>,
    /// Layout nets
    pub layout_nets: Vec<LayoutNet>,
    /// Schematic instances
    pub schematic_instances: HashSet<String>,
    /// Layout instances
    pub layout_instances: HashSet<String>,
}

/// Result of LVS comparison
#[derive(Clone, Debug, Default)]
pub struct LvsResult {
    /// All mismatches found
    pub mismatches: Vec<LvsMismatch>,
    /// Whether layout and schematic match
    pub matches: bool,
    /// Number of matched nets
    pub matched_nets: usize,
    /// Total schematic nets
    pub schematic_net_count: usize,
    /// Total layout nets
    pub layout_net_count: usize,
}

/// Run LVS comparison
pub fn compare_lvs(input: &LvsInput) -> LvsResult {
    let mut result = LvsResult {
        schematic_net_count: input.schematic_nets.len(),
        layout_net_count: input.layout_nets.len(),
        ..Default::default()
    };

    // Check for missing/extra instances
    for inst in &input.schematic_instances {
        if !input.layout_instances.contains(inst) {
            result.mismatches.push(LvsMismatch {
                mismatch_type: LvsMismatchType::MissingInstance,
                schematic_net: None,
                layout_net_id: None,
                message: format!("Instance '{}' exists in schematic but not in layout", inst),
            });
        }
    }
    for inst in &input.layout_instances {
        if !input.schematic_instances.contains(inst) {
            result.mismatches.push(LvsMismatch {
                mismatch_type: LvsMismatchType::ExtraInstance,
                schematic_net: None,
                layout_net_id: None,
                message: format!("Instance '{}' exists in layout but not in schematic", inst),
            });
        }
    }

    // Build connection sets for comparison
    // Schematic: name -> set of (inst, pin) connections
    let mut schem_by_name: HashMap<&str, HashSet<(&str, &str)>> = HashMap::new();
    for net in &input.schematic_nets {
        let conns: HashSet<(&str, &str)> = net.connections.iter()
            .map(|(i, p)| (i.as_str(), p.as_str()))
            .collect();
        schem_by_name.insert(&net.name, conns);
    }

    // Layout: try to match by name first, then by connection signature
    let mut layout_by_name: HashMap<&str, &LayoutNet> = HashMap::new();
    let mut layout_unnamed: Vec<&LayoutNet> = Vec::new();
    for net in &input.layout_nets {
        if let Some(ref name) = net.name {
            layout_by_name.insert(name, net);
        } else {
            layout_unnamed.push(net);
        }
    }

    // Track which schematic nets have been matched
    let mut matched_schem_nets: HashSet<&str> = HashSet::new();
    let mut matched_layout_ids: HashSet<u32> = HashSet::new();

    // Match by name
    for schem_net in &input.schematic_nets {
        if let Some(layout_net) = layout_by_name.get(schem_net.name.as_str()) {
            // Compare connections
            let schem_conns: HashSet<(&str, &str)> = schem_net.connections.iter()
                .map(|(i, p)| (i.as_str(), p.as_str()))
                .collect();
            let layout_conns: HashSet<(&str, &str)> = layout_net.connections.iter()
                .map(|(i, p)| (i.as_str(), p.as_str()))
                .collect();

            if schem_conns == layout_conns {
                result.matched_nets += 1;
                matched_schem_nets.insert(&schem_net.name);
                matched_layout_ids.insert(layout_net.id);
            } else {
                // Connection mismatch
                let missing: Vec<_> = schem_conns.difference(&layout_conns).collect();
                let extra: Vec<_> = layout_conns.difference(&schem_conns).collect();

                result.mismatches.push(LvsMismatch {
                    mismatch_type: LvsMismatchType::ConnectionMismatch,
                    schematic_net: Some(schem_net.name.clone()),
                    layout_net_id: Some(layout_net.id),
                    message: format!(
                        "Net '{}': missing {} connections, {} extra connections",
                        schem_net.name, missing.len(), extra.len()
                    ),
                });
                matched_schem_nets.insert(&schem_net.name);
                matched_layout_ids.insert(layout_net.id);
            }
        }
    }

    // Try to match unnamed layout nets by connection signature
    for layout_net in &layout_unnamed {
        let layout_conns: HashSet<(&str, &str)> = layout_net.connections.iter()
            .map(|(i, p)| (i.as_str(), p.as_str()))
            .collect();

        let mut found_match = false;
        for schem_net in &input.schematic_nets {
            if matched_schem_nets.contains(schem_net.name.as_str()) {
                continue;
            }
            let schem_conns: HashSet<(&str, &str)> = schem_net.connections.iter()
                .map(|(i, p)| (i.as_str(), p.as_str()))
                .collect();

            if schem_conns == layout_conns {
                result.matched_nets += 1;
                matched_schem_nets.insert(&schem_net.name);
                matched_layout_ids.insert(layout_net.id);
                found_match = true;
                break;
            }
        }

        if !found_match {
            result.mismatches.push(LvsMismatch {
                mismatch_type: LvsMismatchType::ExtraNet,
                schematic_net: None,
                layout_net_id: Some(layout_net.id),
                message: format!("Layout net {} has no matching schematic net", layout_net.id),
            });
        }
    }

    // Check for unmatched schematic nets
    for schem_net in &input.schematic_nets {
        if !matched_schem_nets.contains(schem_net.name.as_str()) {
            result.mismatches.push(LvsMismatch {
                mismatch_type: LvsMismatchType::MissingNet,
                schematic_net: Some(schem_net.name.clone()),
                layout_net_id: None,
                message: format!("Schematic net '{}' not found in layout", schem_net.name),
            });
        }
    }

    // Check for unmatched named layout nets
    for (name, layout_net) in &layout_by_name {
        if !matched_layout_ids.contains(&layout_net.id) {
            result.mismatches.push(LvsMismatch {
                mismatch_type: LvsMismatchType::ExtraNet,
                schematic_net: None,
                layout_net_id: Some(layout_net.id),
                message: format!("Layout net '{}' (id {}) not found in schematic", name, layout_net.id),
            });
        }
    }

    result.matches = result.mismatches.is_empty();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_matching_netlists() {
        // H₀ verification: Identical netlists → match

        let input = LvsInput {
            schematic_nets: vec![
                SchematicNet {
                    name: "VDD".into(),
                    connections: vec![("I1".into(), "VDD".into()), ("I2".into(), "VDD".into())],
                },
                SchematicNet {
                    name: "OUT".into(),
                    connections: vec![("I1".into(), "Y".into()), ("I2".into(), "A".into())],
                },
            ],
            layout_nets: vec![
                LayoutNet {
                    id: 1,
                    name: Some("VDD".into()),
                    connections: vec![("I1".into(), "VDD".into()), ("I2".into(), "VDD".into())],
                },
                LayoutNet {
                    id: 2,
                    name: Some("OUT".into()),
                    connections: vec![("I1".into(), "Y".into()), ("I2".into(), "A".into())],
                },
            ],
            schematic_instances: ["I1", "I2"].into_iter().map(String::from).collect(),
            layout_instances: ["I1", "I2"].into_iter().map(String::from).collect(),
        };

        let result = compare_lvs(&input);
        assert!(result.matches, "Identical netlists should match");
        assert_eq!(result.matched_nets, 2);
        assert!(result.mismatches.is_empty());
    }

    #[test]
    fn test_missing_net() {
        let input = LvsInput {
            schematic_nets: vec![
                SchematicNet {
                    name: "SIG".into(),
                    connections: vec![("I1".into(), "A".into())],
                },
            ],
            layout_nets: vec![], // No nets in layout
            schematic_instances: ["I1"].into_iter().map(String::from).collect(),
            layout_instances: ["I1"].into_iter().map(String::from).collect(),
        };

        let result = compare_lvs(&input);
        assert!(!result.matches);
        let missing: Vec<_> = result.mismatches.iter()
            .filter(|m| m.mismatch_type == LvsMismatchType::MissingNet)
            .collect();
        assert_eq!(missing.len(), 1);
    }

    #[test]
    fn test_extra_net() {
        let input = LvsInput {
            schematic_nets: vec![],
            layout_nets: vec![
                LayoutNet {
                    id: 1,
                    name: Some("EXTRA".into()),
                    connections: vec![("I1".into(), "X".into())],
                },
            ],
            schematic_instances: ["I1"].into_iter().map(String::from).collect(),
            layout_instances: ["I1"].into_iter().map(String::from).collect(),
        };

        let result = compare_lvs(&input);
        assert!(!result.matches);
        let extra: Vec<_> = result.mismatches.iter()
            .filter(|m| m.mismatch_type == LvsMismatchType::ExtraNet)
            .collect();
        assert_eq!(extra.len(), 1);
    }

    #[test]
    fn test_connection_mismatch() {
        let input = LvsInput {
            schematic_nets: vec![
                SchematicNet {
                    name: "NET".into(),
                    connections: vec![("I1".into(), "A".into()), ("I2".into(), "B".into())],
                },
            ],
            layout_nets: vec![
                LayoutNet {
                    id: 1,
                    name: Some("NET".into()),
                    connections: vec![("I1".into(), "A".into()), ("I3".into(), "C".into())], // Different!
                },
            ],
            schematic_instances: ["I1", "I2", "I3"].into_iter().map(String::from).collect(),
            layout_instances: ["I1", "I2", "I3"].into_iter().map(String::from).collect(),
        };

        let result = compare_lvs(&input);
        assert!(!result.matches);
        let mismatch: Vec<_> = result.mismatches.iter()
            .filter(|m| m.mismatch_type == LvsMismatchType::ConnectionMismatch)
            .collect();
        assert_eq!(mismatch.len(), 1);
    }

    #[test]
    fn test_missing_instance() {
        let input = LvsInput {
            schematic_nets: vec![],
            layout_nets: vec![],
            schematic_instances: ["I1", "I2"].into_iter().map(String::from).collect(),
            layout_instances: ["I1"].into_iter().map(String::from).collect(), // Missing I2
        };

        let result = compare_lvs(&input);
        assert!(!result.matches);
        let missing: Vec<_> = result.mismatches.iter()
            .filter(|m| m.mismatch_type == LvsMismatchType::MissingInstance)
            .collect();
        assert_eq!(missing.len(), 1);
        assert!(missing[0].message.contains("I2"));
    }

    #[test]
    fn test_unnamed_layout_net_matches() {
        // Unnamed layout net can match by connection signature

        let input = LvsInput {
            schematic_nets: vec![
                SchematicNet {
                    name: "INTERNAL".into(),
                    connections: vec![("I1".into(), "Y".into()), ("I2".into(), "A".into())],
                },
            ],
            layout_nets: vec![
                LayoutNet {
                    id: 42,
                    name: None, // Unnamed
                    connections: vec![("I1".into(), "Y".into()), ("I2".into(), "A".into())],
                },
            ],
            schematic_instances: ["I1", "I2"].into_iter().map(String::from).collect(),
            layout_instances: ["I1", "I2"].into_iter().map(String::from).collect(),
        };

        let result = compare_lvs(&input);
        assert!(result.matches, "Unnamed net with matching connections should match");
        assert_eq!(result.matched_nets, 1);
    }

    #[test]
    fn test_empty_netlists() {
        let input = LvsInput {
            schematic_nets: vec![],
            layout_nets: vec![],
            schematic_instances: HashSet::new(),
            layout_instances: HashSet::new(),
        };

        let result = compare_lvs(&input);
        assert!(result.matches);
        assert_eq!(result.matched_nets, 0);
    }
}
