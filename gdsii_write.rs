// GDSII Stream Format Writer
// SEED A6: GdsiiWriter - write CellLibrary to GDSII binary format
//
// H₀: GdsiiWriter produces valid GDSII files readable by industry tools
//
// GDSII output is the inverse of gdsii_read.rs.
// Same binary format:
//   [2 bytes: record length]
//   [1 byte: record type]
//   [1 byte: data type]
//   [N bytes: data]
//
// Key constraints:
// - Record length includes 4-byte header
// - Strings must be even-length (null-padded)
// - Polygons must be closed (first == last vertex)
// - Coordinates are i32, not i64 (must check overflow)

use std::io::{self, Write, BufWriter};

use crate::semiconductor::coord::DbCoord;
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::cell::{Cell, CellId, CellLibrary, CellInstance, Transform, Rotation};
use crate::semiconductor::gdsii_read::{RecordType, DataType};

/// GDSII file writer
pub struct GdsiiWriter<W: Write> {
    writer: BufWriter<W>,
}

impl<W: Write> GdsiiWriter<W> {
    pub fn new(writer: W) -> Self {
        Self {
            writer: BufWriter::new(writer),
        }
    }

    /// Write a record with no data
    fn write_record_nodata(&mut self, record_type: RecordType) -> io::Result<()> {
        let header = [0x00, 0x04, record_type as u8, DataType::NoData as u8];
        self.writer.write_all(&header)
    }

    /// Write a record with i16 array data
    fn write_record_i16(&mut self, record_type: RecordType, data: &[i16]) -> io::Result<()> {
        let data_len = data.len() * 2;
        let total_len = (4 + data_len) as u16;

        self.writer.write_all(&total_len.to_be_bytes())?;
        self.writer.write_all(&[record_type as u8, DataType::Int16 as u8])?;

        for &val in data {
            self.writer.write_all(&val.to_be_bytes())?;
        }

        Ok(())
    }

    /// Write a record with i32 array data
    fn write_record_i32(&mut self, record_type: RecordType, data: &[i32]) -> io::Result<()> {
        let data_len = data.len() * 4;
        let total_len = (4 + data_len) as u16;

        self.writer.write_all(&total_len.to_be_bytes())?;
        self.writer.write_all(&[record_type as u8, DataType::Int32 as u8])?;

        for &val in data {
            self.writer.write_all(&val.to_be_bytes())?;
        }

        Ok(())
    }

    /// Write a record with GDSII real8 data
    fn write_record_real8(&mut self, record_type: RecordType, data: &[f64]) -> io::Result<()> {
        let data_len = data.len() * 8;
        let total_len = (4 + data_len) as u16;

        self.writer.write_all(&total_len.to_be_bytes())?;
        self.writer.write_all(&[record_type as u8, DataType::Real8 as u8])?;

        for &val in data {
            self.writer.write_all(&f64_to_gdsii_real8(val))?;
        }

        Ok(())
    }

    /// Write a record with string data (null-padded to even length)
    fn write_record_string(&mut self, record_type: RecordType, s: &str) -> io::Result<()> {
        let mut bytes: Vec<u8> = s.bytes().collect();
        // Ensure even length
        if bytes.len() % 2 != 0 {
            bytes.push(0);
        }
        if bytes.is_empty() {
            bytes.push(0);
            bytes.push(0);
        }

        let total_len = (4 + bytes.len()) as u16;

        self.writer.write_all(&total_len.to_be_bytes())?;
        self.writer.write_all(&[record_type as u8, DataType::AsciiString as u8])?;
        self.writer.write_all(&bytes)?;

        Ok(())
    }

    /// Write timestamp (12 i16s: mod/access times)
    fn write_timestamp(&mut self, record_type: RecordType) -> io::Result<()> {
        // Use fixed timestamp: 2024-01-01 00:00:00
        let times: [i16; 12] = [
            2024, 1, 1, 0, 0, 0,  // Modification time
            2024, 1, 1, 0, 0, 0,  // Access time
        ];
        self.write_record_i16(record_type, &times)
    }

    /// Write XY coordinates
    fn write_xy(&mut self, coords: &[DbCoord]) -> io::Result<()> {
        let mut i32_coords: Vec<i32> = Vec::with_capacity(coords.len() * 2);

        for c in coords {
            // Check for i32 overflow
            if c.x > i32::MAX as i64 || c.x < i32::MIN as i64 ||
               c.y > i32::MAX as i64 || c.y < i32::MIN as i64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Coordinate ({}, {}) exceeds i32 range", c.x, c.y),
                ));
            }
            i32_coords.push(c.x as i32);
            i32_coords.push(c.y as i32);
        }

        self.write_record_i32(RecordType::Xy, &i32_coords)
    }

    /// Write entire library
    pub fn write_library(&mut self, lib: &CellLibrary) -> io::Result<()> {
        // HEADER (version 600)
        self.write_record_i16(RecordType::Header, &[600])?;

        // BGNLIB
        self.write_timestamp(RecordType::BgnLib)?;

        // LIBNAME
        self.write_record_string(RecordType::LibName, &lib.name)?;

        // UNITS: user_unit, db_unit_in_meters
        let dbu_per_micron = lib.dbu_per_micron.max(1) as f64;
        let db_unit_m = 1e-6 / dbu_per_micron;
        let user_unit = 1.0 / dbu_per_micron;  // DBU per user unit
        self.write_record_real8(RecordType::Units, &[user_unit, db_unit_m])?;

        // Write all cells
        for cell in lib.iter() {
            self.write_cell(cell, lib)?;
        }

        // ENDLIB
        self.write_record_nodata(RecordType::EndLib)?;

        self.writer.flush()
    }

    /// Write a single cell
    fn write_cell(&mut self, cell: &Cell, lib: &CellLibrary) -> io::Result<()> {
        // BGNSTR
        self.write_timestamp(RecordType::BgnStr)?;

        // STRNAME
        self.write_record_string(RecordType::StrName, &cell.name)?;

        // Write all geometry
        for (layer_id, layer_geom) in &cell.geometry {
            for polygon in &layer_geom.polygons {
                self.write_boundary(*layer_id, &polygon.vertices())?;
            }
        }

        // Write all instances
        for instance in &cell.instances {
            self.write_instance(instance, lib)?;
        }

        // ENDSTR
        self.write_record_nodata(RecordType::EndStr)
    }

    /// Write a BOUNDARY element
    fn write_boundary(&mut self, layer_id: LayerId, vertices: &[DbCoord]) -> io::Result<()> {
        if vertices.len() < 3 {
            return Ok(());  // Skip degenerate polygons
        }

        // BOUNDARY
        self.write_record_nodata(RecordType::Boundary)?;

        // LAYER
        self.write_record_i16(RecordType::Layer, &[layer_id.number as i16])?;

        // DATATYPE
        self.write_record_i16(RecordType::DataType, &[layer_id.datatype as i16])?;

        // XY (must be closed: first == last)
        let mut closed = vertices.to_vec();
        if closed.first() != closed.last() {
            closed.push(closed[0]);
        }
        self.write_xy(&closed)?;

        // ENDEL
        self.write_record_nodata(RecordType::EndEl)
    }

    /// Write an SREF or AREF element
    fn write_instance(&mut self, inst: &CellInstance, lib: &CellLibrary) -> io::Result<()> {
        let cell_name: String = lib.get(inst.cell_id)
            .map(|c| c.name.to_string())
            .unwrap_or_else(|| format!("CELL_{}", inst.cell_id));

        let is_array = inst.array.is_some();

        // SREF or AREF
        if is_array {
            self.write_record_nodata(RecordType::ARef)?;
        } else {
            self.write_record_nodata(RecordType::SRef)?;
        }

        // SNAME
        self.write_record_string(RecordType::SName, &cell_name)?;

        // STRANS (if needed)
        let strans = compute_strans(&inst.transform);
        if strans != 0 {
            self.write_record_i16(RecordType::STrans, &[strans as i16])?;
        }

        // ANGLE (if not R0)
        let angle = rotation_to_angle(inst.transform.rotation);
        if angle.abs() > 0.001 {
            self.write_record_real8(RecordType::Angle, &[angle])?;
        }

        // COLROW (for AREF)
        if let Some(ref arr) = inst.array {
            self.write_record_i16(RecordType::ColRow, &[arr.columns as i16, arr.rows as i16])?;
        }

        // XY
        let origin = inst.transform.origin;
        if let Some(ref arr) = inst.array {
            // AREF needs 3 points: origin, col_end, row_end
            let col_end = DbCoord::new(
                origin.x + arr.col_spacing * arr.columns as i64,
                origin.y,
            );
            let row_end = DbCoord::new(
                origin.x,
                origin.y + arr.row_spacing * arr.rows as i64,
            );
            self.write_xy(&[origin, col_end, row_end])?;
        } else {
            self.write_xy(&[origin])?;
        }

        // ENDEL
        self.write_record_nodata(RecordType::EndEl)
    }
}

/// Convert f64 to GDSII 8-byte real format
/// GDSII format: [sign(1) exponent(7)] [mantissa(56)]
/// Value = mantissa * 16^(exponent - 64) where 1/16 <= mantissa < 1
fn f64_to_gdsii_real8(value: f64) -> [u8; 8] {
    if value == 0.0 {
        return [0; 8];
    }

    let sign = if value < 0.0 { 0x80u8 } else { 0x00u8 };
    let abs_val = value.abs();

    // Find exponent such that 1/16 <= mantissa < 1
    // mantissa = abs_val / 16^(exp - 64)
    // We need: 1/16 <= abs_val / 16^(exp-64) < 1
    // Which means: abs_val < 16^(exp-64) and abs_val >= 16^(exp-65)
    // So: log16(abs_val) < exp-64 and log16(abs_val) >= exp-65
    // Therefore: exp = floor(log16(abs_val)) + 65
    let log16 = abs_val.log2() / 4.0;  // log16(x) = log2(x)/4
    let mut exp = (log16.floor() as i32) + 65;

    // Clamp exponent to valid range
    exp = exp.clamp(0, 127);

    // Compute mantissa: should be in [1/16, 1)
    let mut mantissa_f = abs_val / 16.0_f64.powi(exp - 64);

    // Adjust if out of range (can happen at boundaries)
    while mantissa_f >= 1.0 && exp < 127 {
        exp += 1;
        mantissa_f /= 16.0;
    }
    while mantissa_f < 1.0 / 16.0 && exp > 0 {
        exp -= 1;
        mantissa_f *= 16.0;
    }

    // Convert mantissa to 56-bit integer (multiply by 2^56)
    let mantissa = (mantissa_f * (1u64 << 56) as f64) as u64;

    let mut bytes = [0u8; 8];
    bytes[0] = sign | (exp as u8 & 0x7F);
    bytes[1] = ((mantissa >> 48) & 0xFF) as u8;
    bytes[2] = ((mantissa >> 40) & 0xFF) as u8;
    bytes[3] = ((mantissa >> 32) & 0xFF) as u8;
    bytes[4] = ((mantissa >> 24) & 0xFF) as u8;
    bytes[5] = ((mantissa >> 16) & 0xFF) as u8;
    bytes[6] = ((mantissa >> 8) & 0xFF) as u8;
    bytes[7] = (mantissa & 0xFF) as u8;

    bytes
}

/// Compute STRANS bitfield from transform
fn compute_strans(transform: &Transform) -> u16 {
    let mut strans = 0u16;
    if transform.reflect_x {
        strans |= 0x8000;
    }
    strans
}

/// Convert Rotation to degrees
fn rotation_to_angle(rotation: Rotation) -> f64 {
    match rotation {
        Rotation::R0 => 0.0,
        Rotation::R90 => 90.0,
        Rotation::R180 => 180.0,
        Rotation::R270 => 270.0,
    }
}

/// Write library to bytes
pub fn write_gdsii(lib: &CellLibrary) -> io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    {
        let mut writer = GdsiiWriter::new(&mut buffer);
        writer.write_library(lib)?;
    }
    Ok(buffer)
}

/// Write library to file
pub fn write_gdsii_file(lib: &CellLibrary, path: &std::path::Path) -> io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut writer = GdsiiWriter::new(file);
    writer.write_library(lib)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semiconductor::polygon::DbPolygon;
    use crate::semiconductor::gdsii_read::parse_gdsii;

    #[test]
    fn test_f64_to_gdsii_real8_zero() {
        let bytes = f64_to_gdsii_real8(0.0);
        assert_eq!(bytes, [0; 8]);
    }

    #[test]
    fn test_f64_to_gdsii_real8_one() {
        let bytes = f64_to_gdsii_real8(1.0);
        // 1.0 = 0.0625 * 16^1 => exp=65 (0x41), mantissa = 0.0625 = 1/16 = 2^52/2^56
        assert_eq!(bytes[0], 0x41);
        // First nibble of mantissa should be 0x1 (representing 1/16)
        assert_eq!(bytes[1] >> 4, 1);
    }

    #[test]
    fn test_roundtrip_simple_library() {
        // H₀ verification: write and re-read produces equivalent library

        // Create a simple library
        let mut lib = CellLibrary::new("ROUNDTRIP_TEST");
        lib.dbu_per_micron = 1000;

        let cell_id = lib.create_cell("TESTCELL");
        if let Some(cell) = lib.get_mut(cell_id) {
            cell.add_polygon(
                LayerId::new(1, 0),
                DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(1000, 1000)),
            );
            cell.add_polygon(
                LayerId::new(2, 0),
                DbPolygon::rect(DbCoord::new(500, 500), DbCoord::new(1500, 1500)),
            );
        }

        // Write to bytes
        let gds_bytes = write_gdsii(&lib).expect("Failed to write GDSII");

        // Read back
        let lib2 = parse_gdsii(&gds_bytes).expect("Failed to parse GDSII");

        // Verify
        assert_eq!(lib2.name, "ROUNDTRIP_TEST");
        assert_eq!(lib2.len(), 1);

        let cell2 = lib2.get_by_name("TESTCELL").expect("Cell not found");
        assert_eq!(cell2.geometry_count(), 2);

        // Check layer 1
        let layer1 = cell2.get_layer(LayerId::new(1, 0)).expect("Layer 1 not found");
        assert_eq!(layer1.polygons.len(), 1);
        assert_eq!(layer1.polygons[0].area(), 1_000_000);

        // Check layer 2
        let layer2 = cell2.get_layer(LayerId::new(2, 0)).expect("Layer 2 not found");
        assert_eq!(layer2.polygons.len(), 1);
        assert_eq!(layer2.polygons[0].area(), 1_000_000);
    }

    #[test]
    fn test_roundtrip_with_instances() {
        let mut lib = CellLibrary::new("INST_TEST");
        lib.dbu_per_micron = 1000;

        // Create leaf cell
        let leaf_id = lib.create_cell("LEAF");
        if let Some(leaf) = lib.get_mut(leaf_id) {
            leaf.add_polygon(
                LayerId::new(1, 0),
                DbPolygon::rect(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            );
        }

        // Create top cell with instances
        let top_id = lib.create_cell("TOP");
        if let Some(top) = lib.get_mut(top_id) {
            top.add_instance(CellInstance::new(
                leaf_id,
                Transform::new(DbCoord::new(0, 0)),
            ));
            top.add_instance(CellInstance::new(
                leaf_id,
                Transform::new(DbCoord::new(200, 0)),
            ));
        }

        // Roundtrip
        let gds_bytes = write_gdsii(&lib).expect("Write failed");
        let lib2 = parse_gdsii(&gds_bytes).expect("Parse failed");

        // Note: may have extra cells due to forward reference handling in parser
        // The important thing is TOP and LEAF exist with correct content
        assert!(lib2.len() >= 2);

        let top2 = lib2.get_by_name("TOP").expect("TOP not found");
        assert_eq!(top2.instances.len(), 2);

        let leaf2 = lib2.get_by_name("LEAF").expect("LEAF not found");
        assert_eq!(leaf2.geometry_count(), 1);
    }

    #[test]
    fn test_strans_computation() {
        let t1 = Transform::new(DbCoord::ORIGIN);
        assert_eq!(compute_strans(&t1), 0);

        let t2 = Transform {
            origin: DbCoord::ORIGIN,
            rotation: Rotation::R0,
            reflect_x: true,
        };
        assert_eq!(compute_strans(&t2), 0x8000);
    }

    #[test]
    fn test_rotation_to_angle() {
        assert_eq!(rotation_to_angle(Rotation::R0), 0.0);
        assert_eq!(rotation_to_angle(Rotation::R90), 90.0);
        assert_eq!(rotation_to_angle(Rotation::R180), 180.0);
        assert_eq!(rotation_to_angle(Rotation::R270), 270.0);
    }
}
