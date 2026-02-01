// GDSII Stream Format Reader
// SEED A5: GdsiiReader - parse GDSII binary files into CellLibrary
//
// H₀: GdsiiReader correctly parses GDSII record types and constructs CellLibrary
//
// GDSII II is the industry-standard format for IC layout exchange.
// Binary stream with variable-length records:
//   [2 bytes: record length]
//   [1 byte: record type]
//   [1 byte: data type]
//   [N bytes: data]
//
// Key record types:
//   HEADER (0x00) - File version
//   BGNLIB (0x01) - Library start
//   LIBNAME (0x02) - Library name
//   UNITS (0x03) - DBU scaling
//   BGNSTR (0x05) - Cell/structure start
//   STRNAME (0x06) - Cell name
//   BOUNDARY (0x08) - Polygon
//   PATH (0x09) - Centerline path
//   SREF (0x0A) - Structure reference (instance)
//   AREF (0x0B) - Array reference
//   XY (0x10) - Coordinate data
//   LAYER (0x0D) - Layer number
//   DATATYPE (0x0E) - Datatype number

use std::collections::HashMap;
use std::io::{self, Read, BufReader};

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::layer::LayerId;
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::cell::{
    Cell, CellId, CellInstance, CellLibrary, Transform, Rotation, ArrayRef,
};

/// GDSII record types
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RecordType {
    Header = 0x00,
    BgnLib = 0x01,
    LibName = 0x02,
    Units = 0x03,
    EndLib = 0x04,
    BgnStr = 0x05,
    StrName = 0x06,
    EndStr = 0x07,
    Boundary = 0x08,
    Path = 0x09,
    SRef = 0x0A,
    ARef = 0x0B,
    Text = 0x0C,
    Layer = 0x0D,
    DataType = 0x0E,
    Width = 0x0F,
    Xy = 0x10,
    EndEl = 0x11,
    SName = 0x12,
    ColRow = 0x13,
    // Transform records
    STrans = 0x1A,
    Mag = 0x1B,
    Angle = 0x1C,
    // Additional records
    PathType = 0x21,
    // Unknown/other
    Unknown = 0xFF,
}

impl From<u8> for RecordType {
    fn from(b: u8) -> Self {
        match b {
            0x00 => RecordType::Header,
            0x01 => RecordType::BgnLib,
            0x02 => RecordType::LibName,
            0x03 => RecordType::Units,
            0x04 => RecordType::EndLib,
            0x05 => RecordType::BgnStr,
            0x06 => RecordType::StrName,
            0x07 => RecordType::EndStr,
            0x08 => RecordType::Boundary,
            0x09 => RecordType::Path,
            0x0A => RecordType::SRef,
            0x0B => RecordType::ARef,
            0x0C => RecordType::Text,
            0x0D => RecordType::Layer,
            0x0E => RecordType::DataType,
            0x0F => RecordType::Width,
            0x10 => RecordType::Xy,
            0x11 => RecordType::EndEl,
            0x12 => RecordType::SName,
            0x13 => RecordType::ColRow,
            0x1A => RecordType::STrans,
            0x1B => RecordType::Mag,
            0x1C => RecordType::Angle,
            0x21 => RecordType::PathType,
            _ => RecordType::Unknown,
        }
    }
}

/// GDSII data types
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DataType {
    NoData = 0x00,
    BitArray = 0x01,
    Int16 = 0x02,
    Int32 = 0x03,
    Real4 = 0x04,
    Real8 = 0x05,
    AsciiString = 0x06,
}

impl From<u8> for DataType {
    fn from(b: u8) -> Self {
        match b {
            0x00 => DataType::NoData,
            0x01 => DataType::BitArray,
            0x02 => DataType::Int16,
            0x03 => DataType::Int32,
            0x04 => DataType::Real4,
            0x05 => DataType::Real8,
            0x06 => DataType::AsciiString,
            _ => DataType::NoData,
        }
    }
}

/// A single GDSII record
#[derive(Clone, Debug)]
pub struct GdsiiRecord {
    pub record_type: RecordType,
    pub data_type: DataType,
    pub data: Vec<u8>,
}

impl GdsiiRecord {
    /// Parse data as array of i16
    pub fn as_i16_array(&self) -> Vec<i16> {
        self.data
            .chunks_exact(2)
            .map(|c| i16::from_be_bytes([c[0], c[1]]))
            .collect()
    }

    /// Parse data as array of i32
    pub fn as_i32_array(&self) -> Vec<i32> {
        self.data
            .chunks_exact(4)
            .map(|c| i32::from_be_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    }

    /// Parse data as GDSII 8-byte real (not IEEE!)
    /// GDSII uses excess-64 notation: value = mantissa * 16^(exponent-64)
    pub fn as_real8_array(&self) -> Vec<f64> {
        self.data
            .chunks_exact(8)
            .map(|c| gdsii_real8_to_f64(c.try_into().unwrap()))
            .collect()
    }

    /// Parse data as ASCII string (null-padded)
    pub fn as_string(&self) -> String {
        let s: String = self.data.iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as char)
            .collect();
        s.trim().to_string()
    }
}

/// Convert GDSII 8-byte real to IEEE f64
/// GDSII format: [sign(1) exponent(7)] [mantissa(56)]
/// Value = mantissa * 16^(exponent - 64)
fn gdsii_real8_to_f64(bytes: [u8; 8]) -> f64 {
    if bytes == [0; 8] {
        return 0.0;
    }

    let sign = if bytes[0] & 0x80 != 0 { -1.0 } else { 1.0 };
    let exponent = (bytes[0] & 0x7F) as i32 - 64;

    // Mantissa is a fraction: 0.XXXXXX where X is the 56 bits
    let mut mantissa: u64 = 0;
    for &b in &bytes[1..] {
        mantissa = (mantissa << 8) | (b as u64);
    }

    // Convert to fraction (divide by 2^56)
    let frac = mantissa as f64 / (1u64 << 56) as f64;

    // Apply exponent (base 16)
    sign * frac * 16.0_f64.powi(exponent)
}

/// GDSII file reader
pub struct GdsiiReader<R: Read> {
    reader: BufReader<R>,
    buffer: Vec<u8>,
}

impl<R: Read> GdsiiReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader: BufReader::new(reader),
            buffer: vec![0; 65536],  // Max record size
        }
    }

    /// Read a single record
    fn read_record(&mut self) -> io::Result<Option<GdsiiRecord>> {
        // Read 4-byte header
        let mut header = [0u8; 4];
        match self.reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        }

        let length = u16::from_be_bytes([header[0], header[1]]) as usize;
        let record_type = RecordType::from(header[2]);
        let data_type = DataType::from(header[3]);

        if length < 4 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid record length",
            ));
        }

        let data_len = length - 4;
        let data = if data_len > 0 {
            self.buffer.resize(data_len, 0);
            self.reader.read_exact(&mut self.buffer[..data_len])?;
            self.buffer[..data_len].to_vec()
        } else {
            Vec::new()
        };

        Ok(Some(GdsiiRecord {
            record_type,
            data_type,
            data,
        }))
    }

    /// Parse entire file into CellLibrary
    pub fn read_library(&mut self) -> io::Result<CellLibrary> {
        let mut lib = CellLibrary::new("unnamed");
        let mut cell_name_to_id: HashMap<String, CellId> = HashMap::new();

        // Pending cell data during parsing
        let mut current_cell: Option<CellId> = None;
        let mut current_layer: u16 = 0;
        let mut current_datatype: u16 = 0;

        // Element being built
        let mut element_type: Option<RecordType> = None;
        let mut element_xy: Vec<DbCoord> = Vec::new();
        let mut element_sname: Option<String> = None;
        let mut element_strans: u16 = 0;
        let mut element_mag: f64 = 1.0;
        let mut element_angle: f64 = 0.0;
        let mut element_cols: u32 = 1;
        let mut element_rows: u32 = 1;

        while let Some(record) = self.read_record()? {
            match record.record_type {
                RecordType::LibName => {
                    lib.name = record.as_string();
                }

                RecordType::Units => {
                    // UNITS record: [user_unit, db_unit_in_meters]
                    let reals = record.as_real8_array();
                    if reals.len() >= 2 {
                        // db_unit_in_meters, user_unit_in_db
                        let db_unit_m = reals[1];
                        // Typically db_unit = 1e-9 (1nm) or 5e-10 (0.5nm)
                        // dbu_per_micron = 1e-6 / db_unit_m
                        lib.dbu_per_micron = (1e-6 / db_unit_m).round() as i64;
                    }
                }

                RecordType::BgnStr => {
                    // Start of new cell - will get name in STRNAME
                }

                RecordType::StrName => {
                    let name = record.as_string();
                    let id = lib.create_cell(name.clone());
                    cell_name_to_id.insert(name, id);
                    current_cell = Some(id);
                }

                RecordType::EndStr => {
                    current_cell = None;
                }

                RecordType::Boundary => {
                    element_type = Some(RecordType::Boundary);
                    element_xy.clear();
                }

                RecordType::Path => {
                    element_type = Some(RecordType::Path);
                    element_xy.clear();
                }

                RecordType::SRef => {
                    element_type = Some(RecordType::SRef);
                    element_xy.clear();
                    element_sname = None;
                    element_strans = 0;
                    element_mag = 1.0;
                    element_angle = 0.0;
                }

                RecordType::ARef => {
                    element_type = Some(RecordType::ARef);
                    element_xy.clear();
                    element_sname = None;
                    element_strans = 0;
                    element_mag = 1.0;
                    element_angle = 0.0;
                    element_cols = 1;
                    element_rows = 1;
                }

                RecordType::Layer => {
                    let ints = record.as_i16_array();
                    if !ints.is_empty() {
                        current_layer = ints[0] as u16;
                    }
                }

                RecordType::DataType => {
                    let ints = record.as_i16_array();
                    if !ints.is_empty() {
                        current_datatype = ints[0] as u16;
                    }
                }

                RecordType::Xy => {
                    let coords = record.as_i32_array();
                    element_xy = coords
                        .chunks_exact(2)
                        .map(|c| DbCoord::new(c[0] as i64, c[1] as i64))
                        .collect();
                }

                RecordType::SName => {
                    element_sname = Some(record.as_string());
                }

                RecordType::ColRow => {
                    let ints = record.as_i16_array();
                    if ints.len() >= 2 {
                        element_cols = ints[0] as u32;
                        element_rows = ints[1] as u32;
                    }
                }

                RecordType::STrans => {
                    let ints = record.as_i16_array();
                    if !ints.is_empty() {
                        element_strans = ints[0] as u16;
                    }
                }

                RecordType::Mag => {
                    let reals = record.as_real8_array();
                    if !reals.is_empty() {
                        element_mag = reals[0];
                    }
                }

                RecordType::Angle => {
                    let reals = record.as_real8_array();
                    if !reals.is_empty() {
                        element_angle = reals[0];
                    }
                }

                RecordType::EndEl => {
                    // Finalize current element
                    if let (Some(cell_id), Some(etype)) = (current_cell, element_type) {
                        // Pre-compute ref_id BEFORE borrowing cell (for SRef/ARef)
                        let ref_id_opt = if matches!(etype, RecordType::SRef | RecordType::ARef) {
                            element_sname.as_ref().map(|sname| {
                                if let Some(&existing_id) = cell_name_to_id.get(sname) {
                                    existing_id
                                } else {
                                    // Forward reference - create placeholder
                                    let id = lib.create_cell(sname.clone());
                                    cell_name_to_id.insert(sname.clone(), id);
                                    id
                                }
                            })
                        } else {
                            None
                        };

                        if let Some(cell) = lib.get_mut(cell_id) {
                            match etype {
                                RecordType::Boundary => {
                                    // GDSII boundary has closing vertex (first == last)
                                    // Remove duplicate closing vertex if present
                                    let mut verts = element_xy.clone();
                                    if verts.len() > 1 && verts.first() == verts.last() {
                                        verts.pop();
                                    }
                                    if verts.len() >= 3 {
                                        let poly = DbPolygon::new(verts);
                                        cell.add_polygon(
                                            LayerId::new(current_layer, current_datatype),
                                            poly,
                                        );
                                    }
                                }

                                RecordType::SRef | RecordType::ARef => {
                                    if let Some(ref_id) = ref_id_opt {

                                        let origin = element_xy.first()
                                            .copied()
                                            .unwrap_or(DbCoord::ORIGIN);

                                        let transform = Transform {
                                            origin,
                                            rotation: angle_to_rotation(element_angle),
                                            reflect_x: (element_strans & 0x8000) != 0,
                                        };

                                        let mut inst = CellInstance::new(ref_id, transform);

                                        // Handle AREF array
                                        if etype == RecordType::ARef
                                            && element_xy.len() >= 3
                                            && element_cols > 1
                                            || element_rows > 1
                                        {
                                            // XY contains: [origin, col_end, row_end]
                                            // Spacing = (end - origin) / count
                                            let col_end = element_xy.get(1)
                                                .copied()
                                                .unwrap_or(origin);
                                            let row_end = element_xy.get(2)
                                                .copied()
                                                .unwrap_or(origin);

                                            let col_spacing = if element_cols > 1 {
                                                (col_end.x - origin.x) / (element_cols as i64)
                                            } else {
                                                0
                                            };
                                            let row_spacing = if element_rows > 1 {
                                                (row_end.y - origin.y) / (element_rows as i64)
                                            } else {
                                                0
                                            };

                                            inst = inst.with_array(ArrayRef::new(
                                                element_cols,
                                                element_rows,
                                                col_spacing,
                                                row_spacing,
                                            ));
                                        }

                                        cell.add_instance(inst);
                                    }
                                }

                                _ => {}
                            }
                        }
                    }
                    element_type = None;
                }

                RecordType::EndLib => {
                    break;
                }

                _ => {
                    // Skip unknown records
                }
            }
        }

        Ok(lib)
    }
}

/// Convert angle in degrees to Rotation enum (snap to 90 degree increments)
fn angle_to_rotation(angle: f64) -> Rotation {
    let normalized = ((angle % 360.0) + 360.0) % 360.0;
    if normalized < 45.0 || normalized >= 315.0 {
        Rotation::R0
    } else if normalized < 135.0 {
        Rotation::R90
    } else if normalized < 225.0 {
        Rotation::R180
    } else {
        Rotation::R270
    }
}

/// Parse GDSII from bytes
pub fn parse_gdsii(data: &[u8]) -> io::Result<CellLibrary> {
    let mut reader = GdsiiReader::new(std::io::Cursor::new(data));
    reader.read_library()
}

/// Parse GDSII from file
pub fn parse_gdsii_file(path: &std::path::Path) -> io::Result<CellLibrary> {
    let file = std::fs::File::open(path)?;
    let mut reader = GdsiiReader::new(file);
    reader.read_library()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gdsii_real8_conversion() {
        // Test zero
        assert_eq!(gdsii_real8_to_f64([0; 8]), 0.0);

        // Test 1.0 in GDSII format
        // 1.0 = 0.0625 * 16^1 = 0x41 0x10 0x00 0x00 0x00 0x00 0x00 0x00
        let one = [0x41, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        let result = gdsii_real8_to_f64(one);
        assert!((result - 1.0).abs() < 1e-10, "Expected 1.0, got {}", result);

        // Test 1e-6 (1 micron in meters) - common GDSII unit
        // This is approximately 0x3C 0x10 0xC6 0xF7 0xA0 0xB5 0xED 0x8D
        let micron = [0x3C, 0x10, 0xC6, 0xF7, 0xA0, 0xB5, 0xED, 0x8D];
        let result = gdsii_real8_to_f64(micron);
        assert!(
            (result - 1e-6).abs() < 1e-15,
            "Expected 1e-6, got {}",
            result
        );
    }

    #[test]
    fn test_angle_to_rotation() {
        assert_eq!(angle_to_rotation(0.0), Rotation::R0);
        assert_eq!(angle_to_rotation(90.0), Rotation::R90);
        assert_eq!(angle_to_rotation(180.0), Rotation::R180);
        assert_eq!(angle_to_rotation(270.0), Rotation::R270);
        assert_eq!(angle_to_rotation(360.0), Rotation::R0);
        assert_eq!(angle_to_rotation(-90.0), Rotation::R270);
    }

    #[test]
    fn test_parse_minimal_gdsii() {
        // Minimal valid GDSII file structure
        let mut gds_data = Vec::new();

        // HEADER record (version 600)
        gds_data.extend_from_slice(&[0x00, 0x06, 0x00, 0x02, 0x02, 0x58]);

        // BGNLIB record (12 i16s for dates)
        gds_data.extend_from_slice(&[0x00, 0x1C, 0x01, 0x02]);
        for _ in 0..12 {
            gds_data.extend_from_slice(&[0x00, 0x00]);
        }

        // LIBNAME record
        let libname = b"TESTLIB\0";
        let libname_len = 4 + libname.len();
        gds_data.push((libname_len >> 8) as u8);
        gds_data.push(libname_len as u8);
        gds_data.extend_from_slice(&[0x02, 0x06]);
        gds_data.extend_from_slice(libname);

        // UNITS record (2 real8s)
        gds_data.extend_from_slice(&[0x00, 0x14, 0x03, 0x05]);
        // User unit = 0.001 (1 DBU = 1nm display)
        gds_data.extend_from_slice(&[0x3E, 0x41, 0x89, 0x37, 0x4B, 0xC6, 0xA7, 0xF0]);
        // DB unit = 1e-9 (1nm)
        gds_data.extend_from_slice(&[0x38, 0x22, 0x1E, 0x19, 0xE0, 0xC9, 0xBA, 0xB2]);

        // BGNSTR record (12 i16s for dates)
        gds_data.extend_from_slice(&[0x00, 0x1C, 0x05, 0x02]);
        for _ in 0..12 {
            gds_data.extend_from_slice(&[0x00, 0x00]);
        }

        // STRNAME record
        let strname = b"TOPCELL\0";
        let strname_len = 4 + strname.len();
        gds_data.push((strname_len >> 8) as u8);
        gds_data.push(strname_len as u8);
        gds_data.extend_from_slice(&[0x06, 0x06]);
        gds_data.extend_from_slice(strname);

        // BOUNDARY element
        gds_data.extend_from_slice(&[0x00, 0x04, 0x08, 0x00]);  // BOUNDARY
        gds_data.extend_from_slice(&[0x00, 0x06, 0x0D, 0x02, 0x00, 0x01]);  // LAYER 1
        gds_data.extend_from_slice(&[0x00, 0x06, 0x0E, 0x02, 0x00, 0x00]);  // DATATYPE 0

        // XY record: 5 vertices for a square (closed)
        gds_data.extend_from_slice(&[0x00, 0x2C, 0x10, 0x03]);  // XY, 40 bytes
        // (0,0), (1000,0), (1000,1000), (0,1000), (0,0)
        for (x, y) in [(0i32, 0i32), (1000, 0), (1000, 1000), (0, 1000), (0, 0)] {
            gds_data.extend_from_slice(&x.to_be_bytes());
            gds_data.extend_from_slice(&y.to_be_bytes());
        }

        gds_data.extend_from_slice(&[0x00, 0x04, 0x11, 0x00]);  // ENDEL

        gds_data.extend_from_slice(&[0x00, 0x04, 0x07, 0x00]);  // ENDSTR
        gds_data.extend_from_slice(&[0x00, 0x04, 0x04, 0x00]);  // ENDLIB

        // Parse it
        let lib = parse_gdsii(&gds_data).expect("Failed to parse GDSII");

        // H₀ verification
        assert_eq!(lib.name, "TESTLIB");
        assert_eq!(lib.len(), 1);

        let cell = lib.get_by_name("TOPCELL").expect("Cell not found");
        assert_eq!(cell.geometry_count(), 1);

        let layer_geom = cell.get_layer(LayerId::new(1, 0)).expect("Layer not found");
        assert_eq!(layer_geom.polygons.len(), 1);

        let poly = &layer_geom.polygons[0];
        assert_eq!(poly.len(), 4);  // Closing vertex removed
        assert_eq!(poly.area(), 1_000_000);  // 1000 * 1000
    }
}
