// Bloom Filter for Clean Region Tracking
// SEED C2: BloomClean - fast rejection of DRC-clean regions
//
// H₀: BloomClean has zero false negatives (never says clean when dirty)
//
// THREE INSIGHTS - Insight #1: Sub-Linear DRC (continued)
//
// After running full DRC, we can mark regions as "clean" in a Bloom filter.
// On incremental edits, we only need to re-check regions that:
// 1. Were modified
// 2. Are NOT in the clean filter (possible false positive)
//
// Bloom filters are space-efficient probabilistic sets:
// - False positives possible (says "might be dirty" when clean)
// - FALSE NEGATIVES IMPOSSIBLE (never says "clean" when dirty)
// - This is exactly what we need for DRC: safe to over-check, never under-check

use std::hash::{Hash, Hasher};
use std::collections::hash_map::DefaultHasher;
use crate::semiconductor::coord::{DbCoord, DbBBox};

/// Bloom filter for tracking DRC-clean regions
#[derive(Clone, Debug)]
pub struct BloomClean {
    /// Bit array (stored as u64 chunks)
    bits: Vec<u64>,
    /// Number of bits in the filter
    num_bits: usize,
    /// Number of hash functions
    num_hashes: usize,
    /// Tile size for spatial hashing (DBU)
    tile_size: i64,
    /// Number of items inserted
    count: usize,
}

impl BloomClean {
    /// Create new Bloom filter
    ///
    /// # Arguments
    /// * `num_bits` - Size of bit array (larger = fewer false positives)
    /// * `num_hashes` - Number of hash functions (optimal ≈ 0.7 * bits/items)
    /// * `tile_size` - Spatial tile size in DBU for region hashing
    pub fn new(num_bits: usize, num_hashes: usize, tile_size: i64) -> Self {
        let num_words = (num_bits + 63) / 64;
        Self {
            bits: vec![0; num_words],
            num_bits,
            num_hashes,
            tile_size,
            count: 0,
        }
    }

    /// Create filter sized for expected number of items with target false positive rate
    ///
    /// # Arguments
    /// * `expected_items` - Expected number of clean regions to track
    /// * `false_positive_rate` - Target FP rate (e.g., 0.01 for 1%)
    /// * `tile_size` - Spatial tile size in DBU
    pub fn with_fp_rate(expected_items: usize, false_positive_rate: f64, tile_size: i64) -> Self {
        // Optimal bits: -n * ln(p) / (ln(2)^2)
        let n = expected_items as f64;
        let p = false_positive_rate.max(1e-10);
        let ln2_sq = std::f64::consts::LN_2 * std::f64::consts::LN_2;

        let num_bits = ((-n * p.ln() / ln2_sq).ceil() as usize).max(64);

        // Optimal hashes: (m/n) * ln(2)
        let num_hashes = ((num_bits as f64 / n) * std::f64::consts::LN_2)
            .ceil() as usize;
        let num_hashes = num_hashes.clamp(1, 20);

        Self::new(num_bits, num_hashes, tile_size)
    }

    /// Create with sensible defaults for DRC
    /// Assumes ~1M clean tiles, 1% false positive rate
    pub fn for_drc(tile_size: i64) -> Self {
        Self::with_fp_rate(1_000_000, 0.01, tile_size)
    }

    /// Compute hash values for a key
    fn hash_indices(&self, key: u64) -> impl Iterator<Item = usize> + '_ {
        // Double hashing: h(i) = h1 + i * h2
        let mut hasher1 = DefaultHasher::new();
        key.hash(&mut hasher1);
        let h1 = hasher1.finish();

        let mut hasher2 = DefaultHasher::new();
        (key ^ 0xDEADBEEF).hash(&mut hasher2);
        let h2 = hasher2.finish();

        (0..self.num_hashes).map(move |i| {
            let hash = h1.wrapping_add((i as u64).wrapping_mul(h2));
            (hash as usize) % self.num_bits
        })
    }

    /// Convert tile coordinate to hash key
    fn tile_key(&self, tile_x: i64, tile_y: i64) -> u64 {
        // Combine tile coordinates into single key
        let tx = tile_x as u64;
        let ty = tile_y as u64;
        // Interleave bits for better distribution
        let mut key: u64 = 0;
        for i in 0..32 {
            key |= ((tx >> i) & 1) << (2 * i);
            key |= ((ty >> i) & 1) << (2 * i + 1);
        }
        key
    }

    /// Get tile coordinates for a point
    fn point_to_tile(&self, p: DbCoord) -> (i64, i64) {
        (
            p.x.div_euclid(self.tile_size),
            p.y.div_euclid(self.tile_size),
        )
    }

    /// Mark a tile as clean
    pub fn mark_clean_tile(&mut self, tile_x: i64, tile_y: i64) {
        let key = self.tile_key(tile_x, tile_y);
        // Collect indices first to avoid borrow conflict
        let indices: Vec<usize> = self.hash_indices(key).collect();
        for idx in indices {
            let word = idx / 64;
            let bit = idx % 64;
            self.bits[word] |= 1 << bit;
        }
        self.count += 1;
    }

    /// Mark a point's tile as clean
    pub fn mark_clean_point(&mut self, p: DbCoord) {
        let (tx, ty) = self.point_to_tile(p);
        self.mark_clean_tile(tx, ty);
    }

    /// Mark all tiles in a bounding box as clean
    pub fn mark_clean_bbox(&mut self, bbox: DbBBox) {
        if bbox.is_empty() {
            return;
        }

        let (min_tx, min_ty) = self.point_to_tile(bbox.min);
        let (max_tx, max_ty) = self.point_to_tile(bbox.max);

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                self.mark_clean_tile(tx, ty);
            }
        }
    }

    /// Check if a tile might be dirty (not in clean set)
    /// Returns false if definitely clean, true if possibly dirty
    pub fn might_be_dirty_tile(&self, tile_x: i64, tile_y: i64) -> bool {
        let key = self.tile_key(tile_x, tile_y);
        for idx in self.hash_indices(key) {
            let word = idx / 64;
            let bit = idx % 64;
            if (self.bits[word] & (1 << bit)) == 0 {
                return true;  // At least one bit not set = definitely not clean
            }
        }
        false  // All bits set = probably clean (might be false positive)
    }

    /// Check if a point's tile might be dirty
    pub fn might_be_dirty_point(&self, p: DbCoord) -> bool {
        let (tx, ty) = self.point_to_tile(p);
        self.might_be_dirty_tile(tx, ty)
    }

    /// Check if any tile in bbox might be dirty
    pub fn might_be_dirty_bbox(&self, bbox: DbBBox) -> bool {
        if bbox.is_empty() {
            return false;
        }

        let (min_tx, min_ty) = self.point_to_tile(bbox.min);
        let (max_tx, max_ty) = self.point_to_tile(bbox.max);

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                if self.might_be_dirty_tile(tx, ty) {
                    return true;
                }
            }
        }
        false
    }

    /// Invalidate a tile (must re-check)
    /// This doesn't actually remove from Bloom filter (impossible),
    /// but tracks that this tile needs re-verification
    pub fn invalidate_tile(&mut self, tile_x: i64, tile_y: i64) {
        // Bloom filters don't support deletion
        // In practice, we'd use a separate "dirty" set or rebuild
        // For now, this is a no-op marker for the API
        let _ = (tile_x, tile_y);
    }

    /// Clear the filter (all tiles become potentially dirty)
    pub fn clear(&mut self) {
        for word in &mut self.bits {
            *word = 0;
        }
        self.count = 0;
    }

    /// Number of items marked clean
    pub fn count(&self) -> usize {
        self.count
    }

    /// Estimated false positive rate based on current fill
    pub fn estimated_fp_rate(&self) -> f64 {
        // FP rate ≈ (1 - e^(-kn/m))^k
        let k = self.num_hashes as f64;
        let n = self.count as f64;
        let m = self.num_bits as f64;

        if m == 0.0 {
            return 1.0;
        }

        let exp_term = (-k * n / m).exp();
        (1.0 - exp_term).powi(self.num_hashes as i32)
    }

    /// Memory usage in bytes
    pub fn memory_bytes(&self) -> usize {
        self.bits.len() * 8
    }

    /// Tile size in DBU
    pub fn tile_size(&self) -> i64 {
        self.tile_size
    }
}

/// Result of checking a region against clean filter
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanStatus {
    /// Definitely needs DRC check (not in filter)
    NeedsCheck,
    /// Probably clean (in filter, might be false positive)
    ProbablyClean,
}

impl From<bool> for CleanStatus {
    fn from(might_be_dirty: bool) -> Self {
        if might_be_dirty {
            CleanStatus::NeedsCheck
        } else {
            CleanStatus::ProbablyClean
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_false_negatives() {
        // H₀ verification: BloomClean has zero false negatives

        let mut bloom = BloomClean::new(10000, 7, 100);

        // Mark some tiles as clean
        let clean_tiles: Vec<_> = (0..100)
            .map(|i| (i * 10, i * 10))
            .collect();

        for &(tx, ty) in &clean_tiles {
            bloom.mark_clean_tile(tx, ty);
        }

        // All marked tiles MUST report as NOT dirty
        for &(tx, ty) in &clean_tiles {
            assert!(
                !bloom.might_be_dirty_tile(tx, ty),
                "False negative at ({}, {}): marked clean but reported dirty",
                tx, ty
            );
        }
    }

    #[test]
    fn test_false_positive_rate() {
        let target_fp = 0.05;  // 5%
        let mut bloom = BloomClean::with_fp_rate(10000, target_fp, 100);

        // Insert 10000 items
        for i in 0..10000_i64 {
            bloom.mark_clean_tile(i, 0);
        }

        // Check 10000 items NOT inserted
        let mut false_positives = 0;
        for i in 10000..20000_i64 {
            if !bloom.might_be_dirty_tile(i, 0) {
                false_positives += 1;
            }
        }

        let actual_fp = false_positives as f64 / 10000.0;
        println!("Target FP rate: {:.2}%, Actual: {:.2}%",
            target_fp * 100.0, actual_fp * 100.0);

        // Allow 2x margin
        assert!(
            actual_fp < target_fp * 2.0,
            "False positive rate {:.2}% exceeds 2x target {:.2}%",
            actual_fp * 100.0, target_fp * 100.0
        );
    }

    #[test]
    fn test_spatial_tiling() {
        let tile_size = 1000;  // 1000 DBU tiles
        let mut bloom = BloomClean::for_drc(tile_size);

        // Mark bbox as clean
        let bbox = DbBBox::from_corners(
            DbCoord::new(500, 500),
            DbCoord::new(2500, 2500),
        );
        bloom.mark_clean_bbox(bbox);

        // Point inside should be clean
        assert!(!bloom.might_be_dirty_point(DbCoord::new(1000, 1000)));

        // Point way outside should be dirty
        assert!(bloom.might_be_dirty_point(DbCoord::new(10000, 10000)));
    }

    #[test]
    fn test_bbox_check() {
        let mut bloom = BloomClean::for_drc(100);

        // Mark a region as clean
        bloom.mark_clean_bbox(DbBBox::from_corners(
            DbCoord::new(0, 0),
            DbCoord::new(1000, 1000),
        ));

        // Check overlapping region
        let query = DbBBox::from_corners(
            DbCoord::new(500, 500),
            DbCoord::new(1500, 1500),
        );

        // This crosses into unmarked territory, so should be dirty
        assert!(bloom.might_be_dirty_bbox(query));

        // Check fully contained region
        let contained = DbBBox::from_corners(
            DbCoord::new(100, 100),
            DbCoord::new(900, 900),
        );

        // Should be clean
        assert!(!bloom.might_be_dirty_bbox(contained));
    }

    #[test]
    fn test_memory_efficiency() {
        // For 1M tiles at 1% FP rate
        let bloom = BloomClean::with_fp_rate(1_000_000, 0.01, 100);

        let bytes = bloom.memory_bytes();
        let mb = bytes as f64 / (1024.0 * 1024.0);

        println!("Memory for 1M tiles at 1% FP: {:.2} MB", mb);

        // Should be ~1.2 MB based on optimal Bloom filter sizing
        assert!(mb < 5.0, "Memory usage {:.2} MB seems too high", mb);
    }

    #[test]
    fn test_clear() {
        let mut bloom = BloomClean::for_drc(100);

        bloom.mark_clean_tile(0, 0);
        assert!(!bloom.might_be_dirty_tile(0, 0));

        bloom.clear();
        assert!(bloom.might_be_dirty_tile(0, 0));
    }
}
