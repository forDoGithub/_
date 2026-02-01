// Semiconductor Coordinate System - Fixed-Point Integer Geometry
// SEED A1: DbCoord, DbBBox - exact integer arithmetic for nanometer precision
//
// H₀: DbCoord arithmetic is exact for i64 range
//
// Semiconductor layouts use integer coordinates in database units (DBU)
// 1 DBU typically = 1nm or 0.5nm, enabling exact edge alignment
// NO FLOATING POINT - lithography requires exact edge placement

use std::ops::{Add, Sub, Mul, Neg};
use std::cmp::{min, max};

/// Database unit coordinate - integer nanometers for exact representation
///
/// i64 range: ±9.2 × 10^18 nm = ±9.2 × 10^9 meters
/// This covers any conceivable chip size (300mm wafer = 3 × 10^8 nm)
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[repr(C)]
pub struct DbCoord {
    pub x: i64,
    pub y: i64,
}

impl DbCoord {
    #[inline]
    pub const fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }

    pub const ORIGIN: Self = Self { x: 0, y: 0 };
    pub const MIN: Self = Self { x: i64::MIN, y: i64::MIN };
    pub const MAX: Self = Self { x: i64::MAX, y: i64::MAX };

    /// Convert from microns (common in GDSII)
    /// dbu_per_micron typically 1000 (1nm resolution) or 2000 (0.5nm)
    #[inline]
    pub fn from_microns(x: f64, y: f64, dbu_per_micron: i64) -> Self {
        Self {
            x: (x * dbu_per_micron as f64).round() as i64,
            y: (y * dbu_per_micron as f64).round() as i64,
        }
    }

    /// Convert to microns for display
    #[inline]
    pub fn to_microns(self, dbu_per_micron: i64) -> (f64, f64) {
        (
            self.x as f64 / dbu_per_micron as f64,
            self.y as f64 / dbu_per_micron as f64,
        )
    }

    /// Manhattan distance (L1 norm) - exact, no overflow for reasonable coords
    #[inline]
    pub fn manhattan_distance(self, other: Self) -> i64 {
        (self.x - other.x).abs() + (self.y - other.y).abs()
    }

    /// Squared Euclidean distance - exact, returns i128 to avoid overflow
    #[inline]
    pub fn distance_squared(self, other: Self) -> i128 {
        let dx = (self.x - other.x) as i128;
        let dy = (self.y - other.y) as i128;
        dx * dx + dy * dy
    }

    /// Euclidean distance - integer approximation (floor of actual distance)
    /// Uses floating point internally for sqrt, returns i64
    #[inline]
    pub fn euclidean_distance(self, other: Self) -> i64 {
        let dist_sq = self.distance_squared(other);
        (dist_sq as f64).sqrt() as i64
    }

    /// Cross product (2D) - returns i128 to avoid overflow
    /// Useful for determining point orientation
    #[inline]
    pub fn cross(self, other: Self) -> i128 {
        (self.x as i128) * (other.y as i128) - (self.y as i128) * (other.x as i128)
    }

    /// Dot product - returns i128 to avoid overflow
    #[inline]
    pub fn dot(self, other: Self) -> i128 {
        (self.x as i128) * (other.x as i128) + (self.y as i128) * (other.y as i128)
    }

    /// Component-wise minimum
    #[inline]
    pub fn min_components(self, other: Self) -> Self {
        Self {
            x: min(self.x, other.x),
            y: min(self.y, other.y),
        }
    }

    /// Component-wise maximum
    #[inline]
    pub fn max_components(self, other: Self) -> Self {
        Self {
            x: max(self.x, other.x),
            y: max(self.y, other.y),
        }
    }
}

impl Add for DbCoord {
    type Output = Self;
    #[inline]
    fn add(self, other: Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
        }
    }
}

impl Sub for DbCoord {
    type Output = Self;
    #[inline]
    fn sub(self, other: Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
        }
    }
}

impl Mul<i64> for DbCoord {
    type Output = Self;
    #[inline]
    fn mul(self, scalar: i64) -> Self {
        Self {
            x: self.x * scalar,
            y: self.y * scalar,
        }
    }
}

impl Neg for DbCoord {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self {
            x: -self.x,
            y: -self.y,
        }
    }
}

/// Axis-aligned bounding box in DBU
///
/// Invariant: min.x <= max.x && min.y <= max.y (for non-empty boxes)
/// Empty box represented by min > max
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct DbBBox {
    pub min: DbCoord,
    pub max: DbCoord,
}

impl DbBBox {
    /// Create bbox with explicit min/max (caller ensures min <= max)
    #[inline]
    pub const fn new(min: DbCoord, max: DbCoord) -> Self {
        Self { min, max }
    }

    /// Create bbox from two arbitrary corners
    #[inline]
    pub fn from_corners(a: DbCoord, b: DbCoord) -> Self {
        Self {
            min: a.min_components(b),
            max: a.max_components(b),
        }
    }

    /// Create bbox from center and half-extents
    #[inline]
    pub fn from_center_extents(center: DbCoord, half_x: i64, half_y: i64) -> Self {
        Self {
            min: DbCoord::new(center.x - half_x, center.y - half_y),
            max: DbCoord::new(center.x + half_x, center.y + half_y),
        }
    }

    /// Empty bbox (will be identity for union operations)
    pub const EMPTY: Self = Self {
        min: DbCoord::MAX,
        max: DbCoord::MIN,
    };

    /// Infinite bbox (contains everything)
    pub const INFINITE: Self = Self {
        min: DbCoord::MIN,
        max: DbCoord::MAX,
    };

    /// Check if bbox is empty (invalid)
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y
    }

    /// Width in DBU
    #[inline]
    pub fn width(&self) -> i64 {
        if self.is_empty() { 0 } else { self.max.x - self.min.x }
    }

    /// Height in DBU
    #[inline]
    pub fn height(&self) -> i64 {
        if self.is_empty() { 0 } else { self.max.y - self.min.y }
    }

    /// Area in DBU² - returns i128 to avoid overflow
    #[inline]
    pub fn area(&self) -> i128 {
        if self.is_empty() {
            0
        } else {
            self.width() as i128 * self.height() as i128
        }
    }

    /// Perimeter in DBU - returns i128 to avoid overflow
    #[inline]
    pub fn perimeter(&self) -> i128 {
        if self.is_empty() {
            0
        } else {
            2 * (self.width() as i128 + self.height() as i128)
        }
    }

    /// Center point
    #[inline]
    pub fn center(&self) -> DbCoord {
        DbCoord::new(
            (self.min.x + self.max.x) / 2,
            (self.min.y + self.max.y) / 2,
        )
    }

    /// Check if point is inside (inclusive)
    #[inline]
    pub fn contains_point(&self, p: DbCoord) -> bool {
        p.x >= self.min.x && p.x <= self.max.x &&
        p.y >= self.min.y && p.y <= self.max.y
    }

    /// Check if this bbox fully contains another
    #[inline]
    pub fn contains_bbox(&self, other: &Self) -> bool {
        if other.is_empty() { return true; }
        if self.is_empty() { return false; }
        self.min.x <= other.min.x && self.max.x >= other.max.x &&
        self.min.y <= other.min.y && self.max.y >= other.max.y
    }

    /// Check if two bboxes intersect
    #[inline]
    pub fn intersects(&self, other: &Self) -> bool {
        if self.is_empty() || other.is_empty() { return false; }
        self.min.x <= other.max.x && self.max.x >= other.min.x &&
        self.min.y <= other.max.y && self.max.y >= other.min.y
    }

    /// Compute intersection of two bboxes
    #[inline]
    pub fn intersection(&self, other: &Self) -> Self {
        Self {
            min: self.min.max_components(other.min),
            max: self.max.min_components(other.max),
        }
        // Result may be empty if no intersection
    }

    /// Compute union of two bboxes
    #[inline]
    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() { return *other; }
        if other.is_empty() { return *self; }
        Self {
            min: self.min.min_components(other.min),
            max: self.max.max_components(other.max),
        }
    }

    /// Expand bbox to include a point
    #[inline]
    pub fn expand_to_point(&self, p: DbCoord) -> Self {
        if self.is_empty() {
            Self { min: p, max: p }
        } else {
            Self {
                min: self.min.min_components(p),
                max: self.max.max_components(p),
            }
        }
    }

    /// Expand bbox by a margin on all sides
    #[inline]
    pub fn expand_by(&self, margin: i64) -> Self {
        if self.is_empty() { return *self; }
        Self {
            min: DbCoord::new(self.min.x - margin, self.min.y - margin),
            max: DbCoord::new(self.max.x + margin, self.max.y + margin),
        }
    }

    /// Shrink bbox by a margin on all sides (may become empty)
    #[inline]
    pub fn shrink_by(&self, margin: i64) -> Self {
        if self.is_empty() { return *self; }
        Self {
            min: DbCoord::new(self.min.x + margin, self.min.y + margin),
            max: DbCoord::new(self.max.x - margin, self.max.y - margin),
        }
    }

    /// Minimum distance from point to bbox (0 if inside)
    #[inline]
    pub fn distance_to_point(&self, p: DbCoord) -> i64 {
        if self.is_empty() { return i64::MAX; }

        let dx = if p.x < self.min.x {
            self.min.x - p.x
        } else if p.x > self.max.x {
            p.x - self.max.x
        } else {
            0
        };

        let dy = if p.y < self.min.y {
            self.min.y - p.y
        } else if p.y > self.max.y {
            p.y - self.max.y
        } else {
            0
        };

        // Manhattan distance to nearest corner/edge
        dx + dy
    }

    /// Squared distance to point (for Euclidean comparisons)
    #[inline]
    pub fn distance_squared_to_point(&self, p: DbCoord) -> i128 {
        if self.is_empty() { return i128::MAX; }

        let dx = if p.x < self.min.x {
            (self.min.x - p.x) as i128
        } else if p.x > self.max.x {
            (p.x - self.max.x) as i128
        } else {
            0
        };

        let dy = if p.y < self.min.y {
            (self.min.y - p.y) as i128
        } else if p.y > self.max.y {
            (p.y - self.max.y) as i128
        } else {
            0
        };

        dx * dx + dy * dy
    }
}

impl Default for DbBBox {
    fn default() -> Self {
        Self::EMPTY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_coord_arithmetic() {
        let a = DbCoord::new(100, 200);
        let b = DbCoord::new(30, 40);

        assert_eq!(a + b, DbCoord::new(130, 240));
        assert_eq!(a - b, DbCoord::new(70, 160));
        assert_eq!(a * 2, DbCoord::new(200, 400));
        assert_eq!(-a, DbCoord::new(-100, -200));
    }

    #[test]
    fn test_coord_exact_for_i64_range() {
        // H₀ verification: arithmetic is exact
        let large = DbCoord::new(i64::MAX / 2, i64::MAX / 2);
        let small = DbCoord::new(1, 1);

        // Addition doesn't overflow for reasonable values
        let sum = large + small;
        assert_eq!(sum.x, i64::MAX / 2 + 1);

        // Cross product uses i128, handles large values
        let a = DbCoord::new(1_000_000_000, 0);
        let b = DbCoord::new(0, 1_000_000_000);
        let cross = a.cross(b);
        assert_eq!(cross, 1_000_000_000_i128 * 1_000_000_000_i128);
    }

    #[test]
    fn test_bbox_operations() {
        let bbox = DbBBox::from_corners(
            DbCoord::new(0, 0),
            DbCoord::new(100, 200),
        );

        assert_eq!(bbox.width(), 100);
        assert_eq!(bbox.height(), 200);
        assert_eq!(bbox.area(), 20000);
        assert!(bbox.contains_point(DbCoord::new(50, 100)));
        assert!(!bbox.contains_point(DbCoord::new(150, 100)));
    }

    #[test]
    fn test_bbox_intersection() {
        let a = DbBBox::from_corners(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbBBox::from_corners(DbCoord::new(50, 50), DbCoord::new(150, 150));

        assert!(a.intersects(&b));

        let isect = a.intersection(&b);
        assert_eq!(isect.min, DbCoord::new(50, 50));
        assert_eq!(isect.max, DbCoord::new(100, 100));
    }

    #[test]
    fn test_bbox_union() {
        let a = DbBBox::from_corners(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbBBox::from_corners(DbCoord::new(50, 50), DbCoord::new(150, 150));

        let union = a.union(&b);
        assert_eq!(union.min, DbCoord::new(0, 0));
        assert_eq!(union.max, DbCoord::new(150, 150));
    }

    #[test]
    fn test_bbox_empty() {
        let empty = DbBBox::EMPTY;
        assert!(empty.is_empty());
        assert_eq!(empty.area(), 0);

        // Union with empty returns other
        let bbox = DbBBox::from_corners(DbCoord::new(0, 0), DbCoord::new(100, 100));
        assert_eq!(empty.union(&bbox), bbox);
        assert_eq!(bbox.union(&empty), bbox);
    }

    #[test]
    fn test_micron_conversion() {
        let dbu_per_um = 1000; // 1nm resolution
        let coord = DbCoord::from_microns(1.5, 2.5, dbu_per_um);

        assert_eq!(coord.x, 1500);
        assert_eq!(coord.y, 2500);

        let (x_um, y_um) = coord.to_microns(dbu_per_um);
        assert!((x_um - 1.5).abs() < 1e-10);
        assert!((y_um - 2.5).abs() < 1e-10);
    }
}
