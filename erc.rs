// Electrical Rule Check
// SEED F5: ERC - Electrical Rule Checking for layout connectivity
//
// H₀: ERC correctly identifies electrical connectivity issues
//
// ERC checks for electrical problems that DRC cannot catch:
// 1. Floating nets (metal not connected to any port)
// 2. Short circuits (unintended connections between different nets)
// 3. Open circuits (expected connections that are missing)
// 4. Multiple drivers on a single net
//
// ERC operates on the extracted net list (from net_extract)
// rather than raw geometry.

use std::collections::{HashMap, HashSet};
use crate::semiconductor::coord::DbBBox;
use crate::semiconductor::layer::LayerId;

/// A port definition (pin on a cell boundary)
#[derive(Clone, Debug)]
pub struct Port {
    /// Port name
    pub name: String,
    /// Port direction
    pub direction: PortDirection,
    /// Net the port should be connected to
    pub net_id: Option<u32>,
    /// Layer the port is on
    pub layer: LayerId,
}

/// Port direction
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortDirection {
    Input,
    Output,
    Inout,
    /// Power supply
    Power,
    /// Ground
    Ground,
}

/// An ERC violation
#[derive(Clone, Debug)]
pub struct ErcViolation {
    /// Type of violation
    pub violation_type: ErcViolationType,
    /// Net ID involved (if applicable)
    pub net_id: Option<u32>,
    /// Description
    pub message: String,
    /// Severity
    pub severity: ErcSeverity,
}

/// Types of ERC violations
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErcViolationType {
    /// Net not connected to any port
    FloatingNet,
    /// Input port with no driver
    UndriveInput,
    /// Multiple output ports driving same net
    MultipleDrivers,
    /// Output port not connected to any load
    UnloadedOutput,
    /// Power/ground net with unexpected connections
    PowerShort,
    /// Net has only one connection (probably a mistake)
    SinglePinNet,
}

/// ERC violation severity
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ErcSeverity {
    Info,
    Warning,
    Error,
}

/// Input for ERC checking
pub struct ErcInput {
    /// Ports defined in the design
    pub ports: Vec<Port>,
    /// Net IDs that exist in the design
    pub net_ids: HashSet<u32>,
    /// Number of connections per net (how many polygons/pins connect to it)
    pub net_connection_count: HashMap<u32, usize>,
    /// Net names (from labels)
    pub net_names: HashMap<u32, String>,
}

/// Result of ERC checking
#[derive(Clone, Debug, Default)]
pub struct ErcResult {
    /// All violations found
    pub violations: Vec<ErcViolation>,
    /// Summary counts
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
}

/// Run ERC checks
pub fn check_erc(input: &ErcInput) -> ErcResult {
    let mut result = ErcResult::default();

    // Build net-to-port mappings
    let mut net_ports: HashMap<u32, Vec<&Port>> = HashMap::new();
    for port in &input.ports {
        if let Some(net_id) = port.net_id {
            net_ports.entry(net_id).or_default().push(port);
        }
    }

    // Check 1: Floating nets (nets with no ports)
    for &net_id in &input.net_ids {
        if !net_ports.contains_key(&net_id) {
            let net_name = input.net_names.get(&net_id)
                .cloned()
                .unwrap_or_else(|| format!("net_{}", net_id));
            result.violations.push(ErcViolation {
                violation_type: ErcViolationType::FloatingNet,
                net_id: Some(net_id),
                message: format!("Net '{}' is not connected to any port", net_name),
                severity: ErcSeverity::Warning,
            });
        }
    }

    // Check 2: Undriven inputs and multiple drivers
    for (&net_id, ports) in &net_ports {
        let net_name = input.net_names.get(&net_id)
            .cloned()
            .unwrap_or_else(|| format!("net_{}", net_id));

        let outputs: Vec<&&Port> = ports.iter()
            .filter(|p| p.direction == PortDirection::Output)
            .collect();
        let inputs: Vec<&&Port> = ports.iter()
            .filter(|p| p.direction == PortDirection::Input)
            .collect();
        let powers: Vec<&&Port> = ports.iter()
            .filter(|p| p.direction == PortDirection::Power || p.direction == PortDirection::Ground)
            .collect();

        // Undriven input: has inputs but no outputs and no power
        if !inputs.is_empty() && outputs.is_empty() && powers.is_empty() {
            // Check for inout ports that could be driving
            let inouts: Vec<&&Port> = ports.iter()
                .filter(|p| p.direction == PortDirection::Inout)
                .collect();
            if inouts.is_empty() {
                result.violations.push(ErcViolation {
                    violation_type: ErcViolationType::UndriveInput,
                    net_id: Some(net_id),
                    message: format!("Net '{}' has {} input(s) but no driver",
                        net_name, inputs.len()),
                    severity: ErcSeverity::Error,
                });
            }
        }

        // Multiple drivers: more than one output on same net
        if outputs.len() > 1 {
            result.violations.push(ErcViolation {
                violation_type: ErcViolationType::MultipleDrivers,
                net_id: Some(net_id),
                message: format!("Net '{}' has {} output drivers",
                    net_name, outputs.len()),
                severity: ErcSeverity::Error,
            });
        }

        // Unloaded output: has output but no inputs
        if !outputs.is_empty() && inputs.is_empty() && powers.is_empty() {
            let inouts: Vec<&&Port> = ports.iter()
                .filter(|p| p.direction == PortDirection::Inout)
                .collect();
            if inouts.is_empty() {
                result.violations.push(ErcViolation {
                    violation_type: ErcViolationType::UnloadedOutput,
                    net_id: Some(net_id),
                    message: format!("Net '{}' has output but no load", net_name),
                    severity: ErcSeverity::Warning,
                });
            }
        }
    }

    // Check 3: Single-pin nets
    for (&net_id, &count) in &input.net_connection_count {
        if count == 1 {
            let net_name = input.net_names.get(&net_id)
                .cloned()
                .unwrap_or_else(|| format!("net_{}", net_id));
            result.violations.push(ErcViolation {
                violation_type: ErcViolationType::SinglePinNet,
                net_id: Some(net_id),
                message: format!("Net '{}' has only one connection", net_name),
                severity: ErcSeverity::Info,
            });
        }
    }

    // Check 4: Power/ground shorts (power net connected to non-power port)
    for (&net_id, ports) in &net_ports {
        let has_power = ports.iter().any(|p|
            p.direction == PortDirection::Power || p.direction == PortDirection::Ground);
        let has_output = ports.iter().any(|p| p.direction == PortDirection::Output);

        if has_power && has_output {
            let net_name = input.net_names.get(&net_id)
                .cloned()
                .unwrap_or_else(|| format!("net_{}", net_id));
            result.violations.push(ErcViolation {
                violation_type: ErcViolationType::PowerShort,
                net_id: Some(net_id),
                message: format!("Net '{}' connects power/ground to output driver", net_name),
                severity: ErcSeverity::Error,
            });
        }
    }

    // Compute summary counts
    for v in &result.violations {
        match v.severity {
            ErcSeverity::Error => result.errors += 1,
            ErcSeverity::Warning => result.warnings += 1,
            ErcSeverity::Info => result.infos += 1,
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_design() {
        // H₀ verification: Properly connected design → no errors

        let input = ErcInput {
            ports: vec![
                Port { name: "OUT".into(), direction: PortDirection::Output, net_id: Some(1), layer: LayerId::new(1, 0) },
                Port { name: "IN".into(), direction: PortDirection::Input, net_id: Some(1), layer: LayerId::new(1, 0) },
            ],
            net_ids: [1].into_iter().collect(),
            net_connection_count: [(1, 2)].into_iter().collect(),
            net_names: [(1, "signal".into())].into_iter().collect(),
        };

        let result = check_erc(&input);
        assert_eq!(result.errors, 0, "Clean design should have no errors");
    }

    #[test]
    fn test_floating_net() {
        let input = ErcInput {
            ports: vec![],
            net_ids: [1].into_iter().collect(),
            net_connection_count: [(1, 3)].into_iter().collect(),
            net_names: [(1, "orphan".into())].into_iter().collect(),
        };

        let result = check_erc(&input);
        let floating: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ErcViolationType::FloatingNet)
            .collect();
        assert_eq!(floating.len(), 1);
    }

    #[test]
    fn test_undriven_input() {
        let input = ErcInput {
            ports: vec![
                Port { name: "IN1".into(), direction: PortDirection::Input, net_id: Some(1), layer: LayerId::new(1, 0) },
                Port { name: "IN2".into(), direction: PortDirection::Input, net_id: Some(1), layer: LayerId::new(1, 0) },
            ],
            net_ids: [1].into_iter().collect(),
            net_connection_count: [(1, 2)].into_iter().collect(),
            net_names: [(1, "no_driver".into())].into_iter().collect(),
        };

        let result = check_erc(&input);
        let undriven: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ErcViolationType::UndriveInput)
            .collect();
        assert_eq!(undriven.len(), 1);
        assert_eq!(undriven[0].severity, ErcSeverity::Error);
    }

    #[test]
    fn test_multiple_drivers() {
        let input = ErcInput {
            ports: vec![
                Port { name: "DRV1".into(), direction: PortDirection::Output, net_id: Some(1), layer: LayerId::new(1, 0) },
                Port { name: "DRV2".into(), direction: PortDirection::Output, net_id: Some(1), layer: LayerId::new(1, 0) },
                Port { name: "LOAD".into(), direction: PortDirection::Input, net_id: Some(1), layer: LayerId::new(1, 0) },
            ],
            net_ids: [1].into_iter().collect(),
            net_connection_count: [(1, 3)].into_iter().collect(),
            net_names: [(1, "bus_contention".into())].into_iter().collect(),
        };

        let result = check_erc(&input);
        let multi: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ErcViolationType::MultipleDrivers)
            .collect();
        assert_eq!(multi.len(), 1);
    }

    #[test]
    fn test_single_pin_net() {
        let input = ErcInput {
            ports: vec![
                Port { name: "LONE".into(), direction: PortDirection::Output, net_id: Some(1), layer: LayerId::new(1, 0) },
            ],
            net_ids: [1].into_iter().collect(),
            net_connection_count: [(1, 1)].into_iter().collect(),
            net_names: [(1, "dangling".into())].into_iter().collect(),
        };

        let result = check_erc(&input);
        let single: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ErcViolationType::SinglePinNet)
            .collect();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].severity, ErcSeverity::Info);
    }

    #[test]
    fn test_power_short() {
        let input = ErcInput {
            ports: vec![
                Port { name: "VDD".into(), direction: PortDirection::Power, net_id: Some(1), layer: LayerId::new(1, 0) },
                Port { name: "DRV".into(), direction: PortDirection::Output, net_id: Some(1), layer: LayerId::new(1, 0) },
            ],
            net_ids: [1].into_iter().collect(),
            net_connection_count: [(1, 2)].into_iter().collect(),
            net_names: [(1, "vdd_shorted".into())].into_iter().collect(),
        };

        let result = check_erc(&input);
        let shorts: Vec<_> = result.violations.iter()
            .filter(|v| v.violation_type == ErcViolationType::PowerShort)
            .collect();
        assert_eq!(shorts.len(), 1);
        assert_eq!(shorts[0].severity, ErcSeverity::Error);
    }

    #[test]
    fn test_empty_design() {
        let input = ErcInput {
            ports: vec![],
            net_ids: HashSet::new(),
            net_connection_count: HashMap::new(),
            net_names: HashMap::new(),
        };

        let result = check_erc(&input);
        assert!(result.violations.is_empty());
    }
}
