// Semiconductor Process Layer Stack
// SEED A8: LayerStack, DrcRule - process technology definition
//
// H₀: LayerStack correctly models vertical relationships and DRC rules
//
// A semiconductor process has a specific layer stack:
// - Substrate → Wells → Diffusion → Poly → Contact → Metal1 → Via1 → Metal2 → ...
// - Each layer has design rules: minimum width, spacing, enclosure
// - DRC rules depend on layer relationships (same layer, inter-layer)
//
// This is NOT just GDSII layer numbers - it's the physical process:
// - GDSII layer 10 might be M1 in one process, M2 in another
// - Process layers have physical properties (thickness, resistance)
// - DRC rules are per-process, not per-GDSII

use std::collections::HashMap;
use crate::semiconductor::layer::LayerId;

/// Physical layer in the process stack
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct ProcessLayerId(pub u16);

impl ProcessLayerId {
    pub const SUBSTRATE: Self = Self(0);
    pub const NWELL: Self = Self(1);
    pub const PWELL: Self = Self(2);
    pub const DIFF: Self = Self(3);
    pub const POLY: Self = Self(4);
    pub const CONTACT: Self = Self(5);
    pub const METAL1: Self = Self(10);
    pub const VIA1: Self = Self(11);
    pub const METAL2: Self = Self(12);
    pub const VIA2: Self = Self(13);
    pub const METAL3: Self = Self(14);

    /// Create from GDS layer number
    pub fn from_gds_layer(layer: u16) -> Self {
        Self(layer)
    }

    /// Get GDS layer number
    pub fn gds_layer(&self) -> u16 {
        self.0
    }
}

/// Layer type in process
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayerType {
    Substrate,      // Base silicon
    Well,           // N-well or P-well implant
    Implant,        // Dopant implant
    Diffusion,      // Active/diffusion region
    Poly,           // Polysilicon gate
    Contact,        // Contact to substrate/poly
    Metal,          // Metal routing layer
    Via,            // Inter-metal via
    Passivation,    // Top passivation
    Marker,         // DRC marker (not physical)
}

/// Physical properties of a process layer
#[derive(Clone, Debug)]
pub struct ProcessLayerDef {
    pub id: ProcessLayerId,
    pub name: String,
    pub layer_type: LayerType,

    /// Z position in stack (nm from substrate)
    pub z_bottom: i64,
    pub z_top: i64,

    /// Electrical properties
    pub sheet_resistance: f64,  // Ohms/square (0 for insulating)
    pub capacitance: f64,       // fF/um² to substrate

    /// GDSII layer mappings (may have multiple datatypes)
    pub gds_layers: Vec<LayerId>,
}

impl ProcessLayerDef {
    pub fn new(id: ProcessLayerId, name: impl Into<String>, layer_type: LayerType) -> Self {
        Self {
            id,
            name: name.into(),
            layer_type,
            z_bottom: 0,
            z_top: 0,
            sheet_resistance: 0.0,
            capacitance: 0.0,
            gds_layers: Vec::new(),
        }
    }

    pub fn with_z(mut self, bottom: i64, top: i64) -> Self {
        self.z_bottom = bottom;
        self.z_top = top;
        self
    }

    pub fn with_resistance(mut self, rs: f64) -> Self {
        self.sheet_resistance = rs;
        self
    }

    pub fn with_gds_layer(mut self, layer: LayerId) -> Self {
        self.gds_layers.push(layer);
        self
    }

    pub fn thickness(&self) -> i64 {
        self.z_top - self.z_bottom
    }
}

/// DRC rule type
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum DrcRuleType {
    /// Minimum width of shapes on layer
    MinWidth,
    /// Minimum spacing between shapes on same layer
    MinSpacing,
    /// Minimum area of shapes
    MinArea,
    /// Minimum enclosure of layer A by layer B
    MinEnclosure,
    /// Minimum extension of layer A beyond layer B
    MinExtension,
    /// Minimum overlap between layers A and B
    MinOverlap,
    /// Exact width (for specific patterns)
    ExactWidth,
    /// Maximum width
    MaxWidth,
}

/// A single DRC rule
#[derive(Clone, Debug)]
pub struct DrcRule {
    pub name: String,
    pub rule_type: DrcRuleType,

    /// Primary layer this rule applies to
    pub layer: ProcessLayerId,
    /// Secondary layer (for inter-layer rules)
    pub layer2: Option<ProcessLayerId>,

    /// Rule value in DBU (nanometers)
    pub value: i64,

    /// Optional condition (e.g., "width > 100nm")
    pub condition: Option<String>,

    /// Rule is fatal (must fix) vs warning
    pub is_fatal: bool,
}

impl DrcRule {
    pub fn min_width(layer: ProcessLayerId, value: i64) -> Self {
        Self {
            name: format!("{:?}.MinWidth", layer),
            rule_type: DrcRuleType::MinWidth,
            layer,
            layer2: None,
            value,
            condition: None,
            is_fatal: true,
        }
    }

    pub fn min_spacing(layer: ProcessLayerId, value: i64) -> Self {
        Self {
            name: format!("{:?}.MinSpacing", layer),
            rule_type: DrcRuleType::MinSpacing,
            layer,
            layer2: None,
            value,
            condition: None,
            is_fatal: true,
        }
    }

    pub fn min_enclosure(inner: ProcessLayerId, outer: ProcessLayerId, value: i64) -> Self {
        Self {
            name: format!("{:?}.Enclosure.{:?}", inner, outer),
            rule_type: DrcRuleType::MinEnclosure,
            layer: inner,
            layer2: Some(outer),
            value,
            condition: None,
            is_fatal: true,
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub fn with_condition(mut self, cond: impl Into<String>) -> Self {
        self.condition = Some(cond.into());
        self
    }

    pub fn as_warning(mut self) -> Self {
        self.is_fatal = false;
        self
    }
}

/// Complete process technology definition
#[derive(Clone, Debug, Default)]
pub struct LayerStack {
    /// Process name
    pub name: String,

    /// Technology node (in nm)
    pub node_nm: u32,

    /// DBU per micron (typically 1000 for 1nm grid)
    pub dbu_per_micron: i64,

    /// Layer definitions indexed by ProcessLayerId
    layers: HashMap<ProcessLayerId, ProcessLayerDef>,

    /// GDSII to process layer mapping
    gds_to_process: HashMap<LayerId, ProcessLayerId>,

    /// DRC rules
    rules: Vec<DrcRule>,

    /// Layer ordering (bottom to top)
    layer_order: Vec<ProcessLayerId>,
}

impl LayerStack {
    pub fn new(name: impl Into<String>, node_nm: u32) -> Self {
        Self {
            name: name.into(),
            node_nm,
            dbu_per_micron: 1000,
            layers: HashMap::new(),
            gds_to_process: HashMap::new(),
            rules: Vec::new(),
            layer_order: Vec::new(),
        }
    }

    /// Add a process layer
    pub fn add_layer(&mut self, def: ProcessLayerDef) {
        let id = def.id;

        // Update GDS mapping
        for &gds_layer in &def.gds_layers {
            self.gds_to_process.insert(gds_layer, id);
        }

        // Insert layer
        self.layers.insert(id, def);

        // Update ordering (insert by z_bottom)
        if let Some(layer) = self.layers.get(&id) {
            let z = layer.z_bottom;
            let pos = self.layer_order
                .iter()
                .position(|&lid| {
                    self.layers.get(&lid).map_or(true, |l| l.z_bottom > z)
                })
                .unwrap_or(self.layer_order.len());
            self.layer_order.insert(pos, id);
        }
    }

    /// Add a DRC rule
    pub fn add_rule(&mut self, rule: DrcRule) {
        self.rules.push(rule);
    }

    /// Get layer by process ID
    pub fn get_layer(&self, id: ProcessLayerId) -> Option<&ProcessLayerDef> {
        self.layers.get(&id)
    }

    /// Get process layer for GDSII layer
    pub fn gds_to_process(&self, gds: LayerId) -> Option<ProcessLayerId> {
        self.gds_to_process.get(&gds).copied()
    }

    /// Get all rules for a layer
    pub fn rules_for_layer(&self, layer: ProcessLayerId) -> Vec<&DrcRule> {
        self.rules
            .iter()
            .filter(|r| r.layer == layer || r.layer2 == Some(layer))
            .collect()
    }

    /// Get specific rule types for a layer
    pub fn get_rule(&self, layer: ProcessLayerId, rule_type: DrcRuleType) -> Option<&DrcRule> {
        self.rules
            .iter()
            .find(|r| r.layer == layer && r.rule_type == rule_type)
    }

    /// All rules
    pub fn rules(&self) -> &[DrcRule] {
        &self.rules
    }

    /// Layers in z-order (bottom to top)
    pub fn layers_z_ordered(&self) -> impl Iterator<Item = &ProcessLayerDef> {
        self.layer_order
            .iter()
            .filter_map(|id| self.layers.get(id))
    }

    /// Get metal layers only
    pub fn metal_layers(&self) -> impl Iterator<Item = &ProcessLayerDef> {
        self.layers
            .values()
            .filter(|l| l.layer_type == LayerType::Metal)
    }

    /// Get via layers only
    pub fn via_layers(&self) -> impl Iterator<Item = &ProcessLayerDef> {
        self.layers
            .values()
            .filter(|l| l.layer_type == LayerType::Via)
    }

    /// Create a simple 3-metal CMOS process for testing
    pub fn simple_cmos_3m() -> Self {
        let mut stack = Self::new("SimpleCMOS_3M", 180);

        // Add layers with approximate z positions (in nm)
        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::NWELL, "NWELL", LayerType::Well)
                .with_z(0, 1000)
                .with_gds_layer(LayerId::drawing(1))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::DIFF, "DIFF", LayerType::Diffusion)
                .with_z(0, 50)
                .with_gds_layer(LayerId::drawing(3))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::POLY, "POLY", LayerType::Poly)
                .with_z(50, 200)
                .with_resistance(10.0)
                .with_gds_layer(LayerId::drawing(4))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::CONTACT, "CONT", LayerType::Contact)
                .with_z(200, 500)
                .with_gds_layer(LayerId::drawing(7))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::METAL1, "M1", LayerType::Metal)
                .with_z(500, 800)
                .with_resistance(0.08)
                .with_gds_layer(LayerId::drawing(8))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::VIA1, "VIA1", LayerType::Via)
                .with_z(800, 1200)
                .with_gds_layer(LayerId::drawing(9))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::METAL2, "M2", LayerType::Metal)
                .with_z(1200, 1600)
                .with_resistance(0.08)
                .with_gds_layer(LayerId::drawing(10))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::VIA2, "VIA2", LayerType::Via)
                .with_z(1600, 2200)
                .with_gds_layer(LayerId::drawing(11))
        );

        stack.add_layer(
            ProcessLayerDef::new(ProcessLayerId::METAL3, "M3", LayerType::Metal)
                .with_z(2200, 2800)
                .with_resistance(0.04)
                .with_gds_layer(LayerId::drawing(12))
        );

        // Add basic DRC rules (180nm-ish rules)
        // Poly rules
        stack.add_rule(DrcRule::min_width(ProcessLayerId::POLY, 180).with_name("POLY.W.1"));
        stack.add_rule(DrcRule::min_spacing(ProcessLayerId::POLY, 240).with_name("POLY.S.1"));

        // M1 rules
        stack.add_rule(DrcRule::min_width(ProcessLayerId::METAL1, 200).with_name("M1.W.1"));
        stack.add_rule(DrcRule::min_spacing(ProcessLayerId::METAL1, 200).with_name("M1.S.1"));

        // M2 rules
        stack.add_rule(DrcRule::min_width(ProcessLayerId::METAL2, 280).with_name("M2.W.1"));
        stack.add_rule(DrcRule::min_spacing(ProcessLayerId::METAL2, 280).with_name("M2.S.1"));

        // M3 rules (thicker metal)
        stack.add_rule(DrcRule::min_width(ProcessLayerId::METAL3, 400).with_name("M3.W.1"));
        stack.add_rule(DrcRule::min_spacing(ProcessLayerId::METAL3, 400).with_name("M3.S.1"));

        // Contact enclosure by M1
        stack.add_rule(
            DrcRule::min_enclosure(ProcessLayerId::CONTACT, ProcessLayerId::METAL1, 50)
                .with_name("CONT.E.M1")
        );

        // Via1 enclosure by M1 and M2
        stack.add_rule(
            DrcRule::min_enclosure(ProcessLayerId::VIA1, ProcessLayerId::METAL1, 50)
                .with_name("VIA1.E.M1")
        );
        stack.add_rule(
            DrcRule::min_enclosure(ProcessLayerId::VIA1, ProcessLayerId::METAL2, 50)
                .with_name("VIA1.E.M2")
        );

        stack
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layer_stack_construction() {
        let stack = LayerStack::simple_cmos_3m();

        assert_eq!(stack.name, "SimpleCMOS_3M");
        assert_eq!(stack.node_nm, 180);
    }

    #[test]
    fn test_gds_mapping() {
        let stack = LayerStack::simple_cmos_3m();

        // M1 is on GDS layer 8
        let process_layer = stack.gds_to_process(LayerId::drawing(8));
        assert_eq!(process_layer, Some(ProcessLayerId::METAL1));

        // Unknown layer
        let unknown = stack.gds_to_process(LayerId::drawing(99));
        assert!(unknown.is_none());
    }

    #[test]
    fn test_layer_z_ordering() {
        // H₀ verification: LayerStack correctly models vertical relationships

        let stack = LayerStack::simple_cmos_3m();

        let z_order: Vec<_> = stack.layers_z_ordered().collect();

        // Verify ordering: NWELL/DIFF < POLY < CONTACT < M1 < VIA1 < M2 < VIA2 < M3
        let mut prev_z = i64::MIN;
        for layer in z_order {
            assert!(
                layer.z_bottom >= prev_z,
                "Layer {} at z={} should be above {}",
                layer.name, layer.z_bottom, prev_z
            );
            prev_z = layer.z_bottom;
        }
    }

    #[test]
    fn test_drc_rules() {
        // H₀ verification: DRC rules are correctly stored and queried

        let stack = LayerStack::simple_cmos_3m();

        // Get M1 width rule
        let m1_width = stack.get_rule(ProcessLayerId::METAL1, DrcRuleType::MinWidth);
        assert!(m1_width.is_some());
        assert_eq!(m1_width.unwrap().value, 200);

        // Get all M1 rules
        let m1_rules = stack.rules_for_layer(ProcessLayerId::METAL1);
        assert!(m1_rules.len() >= 2);  // At least width and spacing

        // Contact should have enclosure rule
        let cont_rules = stack.rules_for_layer(ProcessLayerId::CONTACT);
        let has_enclosure = cont_rules
            .iter()
            .any(|r| r.rule_type == DrcRuleType::MinEnclosure);
        assert!(has_enclosure);
    }

    #[test]
    fn test_metal_layer_iteration() {
        let stack = LayerStack::simple_cmos_3m();

        let metals: Vec<_> = stack.metal_layers().collect();
        assert_eq!(metals.len(), 3);  // M1, M2, M3

        for metal in metals {
            assert_eq!(metal.layer_type, LayerType::Metal);
        }
    }
}
