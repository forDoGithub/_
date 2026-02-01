// Semiconductor Layer System
// SEED A3: LayerId, LayerDefinition - GDSII layer identification and display
//
// H₀: LayerId uniquely identifies GDSII layer+datatype combination
//
// Semiconductor processes have 50-100+ layers with complex relationships
// Each layer has a number (0-65535) and datatype (0-65535) per GDSII spec

use std::fmt;

/// GDSII Layer identifier - (layer_number, datatype) pair
///
/// In GDSII format:
/// - layer_number: 0-65535, identifies the mask layer (metal1, poly, diffusion, etc.)
/// - datatype: 0-65535, sub-classification (drawing, pin, label, blockage, etc.)
///
/// The combination (layer, datatype) uniquely identifies a geometry class
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
#[repr(C)]
pub struct LayerId {
    pub number: u16,
    pub datatype: u16,
}

impl LayerId {
    #[inline]
    pub const fn new(number: u16, datatype: u16) -> Self {
        Self { number, datatype }
    }

    /// Create layer with datatype 0 (common default)
    #[inline]
    pub const fn drawing(number: u16) -> Self {
        Self { number, datatype: 0 }
    }

    /// Pack into u32 for use as hash key or array index
    #[inline]
    pub const fn as_u32(self) -> u32 {
        ((self.number as u32) << 16) | (self.datatype as u32)
    }

    /// Unpack from u32
    #[inline]
    pub const fn from_u32(packed: u32) -> Self {
        Self {
            number: (packed >> 16) as u16,
            datatype: (packed & 0xFFFF) as u16,
        }
    }
}

impl fmt::Display for LayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.number, self.datatype)
    }
}

/// Layer purpose classification
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LayerPurpose {
    #[default]
    Drawing,    // Actual mask geometry
    Pin,        // Connection points / ports
    Label,      // Text annotations
    Boundary,   // Cell boundaries
    Blockage,   // Routing/placement blockage
    Via,        // Inter-layer connections
    Net,        // Connectivity information
    Device,     // Device recognition layer
    Marker,     // DRC waiver markers
    Other,      // Unclassified
}

/// Fill pattern for layer rendering
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FillPattern {
    #[default]
    Solid,
    Hollow,         // Outline only
    Crosshatch,     // X pattern
    DiagonalUp,     // / lines
    DiagonalDown,   // \ lines
    Horizontal,     // - lines
    Vertical,       // | lines
    Dots,           // Stipple pattern
}

/// Complete layer definition for visualization
#[derive(Clone, Debug)]
pub struct LayerDefinition {
    pub id: LayerId,
    pub name: String,
    pub purpose: LayerPurpose,

    // Display properties
    pub color: [f32; 4],        // RGBA, premultiplied alpha
    pub fill: FillPattern,
    pub outline_width: f32,     // 0 = no outline
    pub visible: bool,
    pub selectable: bool,

    // Layer relationships
    pub z_order: i32,           // Drawing order (higher = on top)
}

impl LayerDefinition {
    /// Create a new layer definition with sensible defaults
    pub fn new(id: LayerId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            purpose: LayerPurpose::Drawing,
            color: Self::default_color_for_layer(id.number),
            fill: FillPattern::Solid,
            outline_width: 0.0,
            visible: true,
            selectable: true,
            z_order: id.number as i32,
        }
    }

    /// Generate a deterministic color from layer number
    /// Uses golden ratio for perceptually distinct colors
    fn default_color_for_layer(layer: u16) -> [f32; 4] {
        const PHI: f64 = 1.618033988749895;
        const GOLDEN_ANGLE: f64 = 2.39996322972865332; // 2π/φ²

        let hue = ((layer as f64) * GOLDEN_ANGLE) % (2.0 * std::f64::consts::PI);

        // HSV to RGB with S=0.7, V=0.9 for visible, saturated colors
        let (r, g, b) = hsv_to_rgb(hue, 0.7, 0.9);

        [r as f32, g as f32, b as f32, 0.7] // Semi-transparent
    }

    /// Create common semiconductor layer definitions
    pub fn standard_cmos_layers() -> Vec<Self> {
        vec![
            Self::new(LayerId::drawing(1), "NWELL").with_color([0.8, 0.7, 0.5, 0.5]),
            Self::new(LayerId::drawing(2), "PWELL").with_color([0.5, 0.7, 0.8, 0.5]),
            Self::new(LayerId::drawing(3), "DIFF").with_color([0.2, 0.8, 0.2, 0.7]),
            Self::new(LayerId::drawing(4), "POLY").with_color([0.9, 0.2, 0.2, 0.8]),
            Self::new(LayerId::drawing(5), "NIMP").with_color([0.9, 0.9, 0.2, 0.5]),
            Self::new(LayerId::drawing(6), "PIMP").with_color([0.9, 0.5, 0.9, 0.5]),
            Self::new(LayerId::drawing(7), "CONT").with_color([0.3, 0.3, 0.3, 0.9]),
            Self::new(LayerId::drawing(8), "M1").with_color([0.2, 0.5, 0.9, 0.8]),
            Self::new(LayerId::drawing(9), "VIA1").with_color([0.4, 0.4, 0.4, 0.9]),
            Self::new(LayerId::drawing(10), "M2").with_color([0.9, 0.5, 0.2, 0.8]),
            Self::new(LayerId::drawing(11), "VIA2").with_color([0.5, 0.5, 0.5, 0.9]),
            Self::new(LayerId::drawing(12), "M3").with_color([0.2, 0.9, 0.5, 0.8]),
        ]
    }

    /// Builder: set color
    pub fn with_color(mut self, color: [f32; 4]) -> Self {
        self.color = color;
        self
    }

    /// Builder: set fill pattern
    pub fn with_fill(mut self, fill: FillPattern) -> Self {
        self.fill = fill;
        self
    }

    /// Builder: set purpose
    pub fn with_purpose(mut self, purpose: LayerPurpose) -> Self {
        self.purpose = purpose;
        self
    }
}

/// HSV to RGB conversion (H in radians, S and V in [0,1])
fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    let h_deg = h * 180.0 / std::f64::consts::PI;
    let h_norm = ((h_deg % 360.0) + 360.0) % 360.0;

    let c = v * s;
    let x = c * (1.0 - ((h_norm / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;

    let (r, g, b) = match h_norm as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    (r + m, g + m, b + m)
}

/// Layer map for quick lookup
#[derive(Clone, Debug, Default)]
pub struct LayerMap {
    layers: std::collections::HashMap<LayerId, LayerDefinition>,
    by_name: std::collections::HashMap<String, LayerId>,
}

impl LayerMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create with standard CMOS layers
    pub fn standard_cmos() -> Self {
        let mut map = Self::new();
        for layer in LayerDefinition::standard_cmos_layers() {
            map.insert(layer);
        }
        map
    }

    /// Insert a layer definition
    pub fn insert(&mut self, def: LayerDefinition) {
        self.by_name.insert(def.name.clone(), def.id);
        self.layers.insert(def.id, def);
    }

    /// Get layer by ID
    pub fn get(&self, id: LayerId) -> Option<&LayerDefinition> {
        self.layers.get(&id)
    }

    /// Get layer by name
    pub fn get_by_name(&self, name: &str) -> Option<&LayerDefinition> {
        self.by_name.get(name).and_then(|id| self.layers.get(id))
    }

    /// Get mutable reference
    pub fn get_mut(&mut self, id: LayerId) -> Option<&mut LayerDefinition> {
        self.layers.get_mut(&id)
    }

    /// Iterate all layers in z-order
    pub fn iter_z_ordered(&self) -> impl Iterator<Item = &LayerDefinition> {
        let mut layers: Vec<_> = self.layers.values().collect();
        layers.sort_by_key(|l| l.z_order);
        layers.into_iter()
    }

    /// All layer IDs
    pub fn layer_ids(&self) -> impl Iterator<Item = LayerId> + '_ {
        self.layers.keys().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layer_id_uniqueness() {
        // H₀ verification: LayerId uniquely identifies layer+datatype
        let a = LayerId::new(10, 0);
        let b = LayerId::new(10, 1);
        let c = LayerId::new(11, 0);
        let d = LayerId::new(10, 0);

        assert_ne!(a, b); // Same layer, different datatype
        assert_ne!(a, c); // Different layer
        assert_eq!(a, d); // Same layer and datatype
    }

    #[test]
    fn test_layer_id_packing() {
        let id = LayerId::new(255, 128);
        let packed = id.as_u32();
        let unpacked = LayerId::from_u32(packed);

        assert_eq!(id, unpacked);
    }

    #[test]
    fn test_layer_id_max_values() {
        let id = LayerId::new(65535, 65535);
        let packed = id.as_u32();
        let unpacked = LayerId::from_u32(packed);

        assert_eq!(id, unpacked);
        assert_eq!(packed, 0xFFFFFFFF);
    }

    #[test]
    fn test_layer_map() {
        let map = LayerMap::standard_cmos();

        // Can look up by ID
        let m1 = map.get(LayerId::drawing(8));
        assert!(m1.is_some());
        assert_eq!(m1.unwrap().name, "M1");

        // Can look up by name
        let poly = map.get_by_name("POLY");
        assert!(poly.is_some());
        assert_eq!(poly.unwrap().id, LayerId::drawing(4));
    }

    #[test]
    fn test_default_colors_distinct() {
        // Verify that adjacent layers get distinct colors
        let colors: Vec<_> = (0..20)
            .map(|i| LayerDefinition::default_color_for_layer(i))
            .collect();

        // Check no two adjacent colors are too similar
        for i in 0..colors.len() - 1 {
            let c1 = colors[i];
            let c2 = colors[i + 1];

            let diff = (c1[0] - c2[0]).abs()
                + (c1[1] - c2[1]).abs()
                + (c1[2] - c2[2]).abs();

            assert!(diff > 0.3, "Layers {} and {} too similar", i, i + 1);
        }
    }
}
