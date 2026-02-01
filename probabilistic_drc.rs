// Probabilistic DRC
// SEED C4: ProbabilisticDrc - DRC under process variation uncertainty
//
// H₀: ProbabilisticDrc correctly estimates violation probability under variation
//
// THREE INSIGHTS - Insight #1: Sub-Linear DRC (continued)
//
// Standard DRC is binary: pass/fail against fixed rules. But semiconductor
// manufacturing has process variation:
// - CD (critical dimension) varies by ±5-15%
// - Overlay error shifts layers by ±5-30nm
// - Etch bias changes polygon sizes
//
// Probabilistic DRC answers: "What is the probability this spacing violates
// under process variation?"
//
// Algorithm:
// 1. Define process variation model (distributions for each parameter)
// 2. For each DRC check, sample from variation space
// 3. Apply variation to geometry (size change, position shift)
// 4. Run deterministic DRC on varied geometry
// 5. Report violation probability = violations / total_samples
//
// Optimization: For spacing checks between rectilinear polygons,
// the violation probability can often be computed analytically
// (spacing is normally distributed → use error function)

use crate::semiconductor::coord::{DbCoord, DbBBox};
use crate::semiconductor::polygon::DbPolygon;
use crate::semiconductor::layer_stack::DrcRuleType;

/// Process variation model for a single parameter
#[derive(Clone, Debug)]
pub struct VariationParam {
    /// Parameter name
    pub name: String,
    /// Mean value (0 = nominal)
    pub mean: f64,
    /// Standard deviation
    pub sigma: f64,
}

impl VariationParam {
    pub fn new(name: &str, mean: f64, sigma: f64) -> Self {
        Self {
            name: name.to_string(),
            mean,
            sigma,
        }
    }

    /// Sample from this parameter's distribution using Box-Muller transform
    fn sample(&self, u1: f64, u2: f64) -> f64 {
        let z = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
        self.mean + self.sigma * z
    }
}

/// Process variation model
#[derive(Clone, Debug)]
pub struct ProcessVariation {
    /// CD variation (affects polygon sizing)
    pub cd_variation: VariationParam,
    /// Overlay X error (shifts entire layer in X)
    pub overlay_x: VariationParam,
    /// Overlay Y error (shifts entire layer in Y)
    pub overlay_y: VariationParam,
}

impl ProcessVariation {
    /// Create a typical 7nm-class process variation model
    pub fn typical_7nm() -> Self {
        Self {
            cd_variation: VariationParam::new("CD", 0.0, 2.0),  // ±2nm 1σ
            overlay_x: VariationParam::new("OVL_X", 0.0, 5.0),  // ±5nm 1σ
            overlay_y: VariationParam::new("OVL_Y", 0.0, 5.0),  // ±5nm 1σ
        }
    }

    /// Create a typical 28nm-class process variation model
    pub fn typical_28nm() -> Self {
        Self {
            cd_variation: VariationParam::new("CD", 0.0, 5.0),  // ±5nm 1σ
            overlay_x: VariationParam::new("OVL_X", 0.0, 10.0),  // ±10nm 1σ
            overlay_y: VariationParam::new("OVL_Y", 0.0, 10.0),  // ±10nm 1σ
        }
    }

    /// Custom variation model
    pub fn custom(cd_sigma: f64, overlay_sigma: f64) -> Self {
        Self {
            cd_variation: VariationParam::new("CD", 0.0, cd_sigma),
            overlay_x: VariationParam::new("OVL_X", 0.0, overlay_sigma),
            overlay_y: VariationParam::new("OVL_Y", 0.0, overlay_sigma),
        }
    }
}

/// Result of a probabilistic DRC check
#[derive(Clone, Debug)]
pub struct ProbabilisticResult {
    /// Rule type that was checked
    pub rule_type: DrcRuleType,
    /// Nominal spacing (without variation)
    pub nominal_spacing: i64,
    /// Required spacing
    pub required_spacing: i64,
    /// Probability of violation (0.0 = never, 1.0 = always)
    pub violation_probability: f64,
    /// Number of Monte Carlo samples used
    pub samples: u32,
    /// Number of violations observed
    pub violations_observed: u32,
    /// Worst-case spacing seen
    pub worst_spacing: i64,
    /// 3-sigma spacing (statistical minimum)
    pub three_sigma_spacing: i64,
}

impl ProbabilisticResult {
    /// Is this a deterministic pass (probability = 0)?
    pub fn is_pass(&self) -> bool {
        self.violation_probability == 0.0
    }

    /// Is this a deterministic fail (probability = 1)?
    pub fn is_fail(&self) -> bool {
        self.violation_probability >= 1.0
    }

    /// Meets target yield (e.g., 99.7% = 3-sigma)?
    pub fn meets_yield(&self, target_yield: f64) -> bool {
        self.violation_probability <= (1.0 - target_yield)
    }
}

/// Simple LCG pseudo-random number generator for deterministic sampling
struct SimpleRng {
    state: u64,
}

impl SimpleRng {
    fn new(seed: u64) -> Self {
        Self { state: seed.wrapping_add(1) }
    }

    /// Returns a float in (0, 1)
    fn next_f64(&mut self) -> f64 {
        // LCG: Numerical Recipes constants
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        // Convert to (0, 1) range, avoiding exact 0
        let bits = (self.state >> 11) as f64;
        (bits + 0.5) / (1u64 << 53) as f64
    }
}

/// Probabilistic DRC checker
pub struct ProbabilisticDrc {
    /// Process variation model
    pub variation: ProcessVariation,
    /// Number of Monte Carlo samples
    pub num_samples: u32,
    /// Random seed for reproducibility
    pub seed: u64,
}

impl ProbabilisticDrc {
    pub fn new(variation: ProcessVariation, num_samples: u32) -> Self {
        Self {
            variation,
            num_samples,
            seed: 42,
        }
    }

    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Check spacing between two bounding boxes under process variation
    ///
    /// Uses Monte Carlo sampling to estimate violation probability
    pub fn check_spacing_mc(
        &self,
        bbox_a: &DbBBox,
        bbox_b: &DbBBox,
        required_spacing: i64,
    ) -> ProbabilisticResult {
        let nominal_spacing = bbox_min_spacing(bbox_a, bbox_b);

        // Quick check: if nominal spacing is large enough that even
        // worst-case variation can't cause violation, return pass
        let max_variation = 6.0 * (
            self.variation.cd_variation.sigma +
            self.variation.overlay_x.sigma.max(self.variation.overlay_y.sigma)
        );

        if nominal_spacing as f64 > required_spacing as f64 + max_variation {
            return ProbabilisticResult {
                rule_type: DrcRuleType::MinSpacing,
                nominal_spacing,
                required_spacing,
                violation_probability: 0.0,
                samples: 0,
                violations_observed: 0,
                worst_spacing: nominal_spacing,
                three_sigma_spacing: nominal_spacing - (3.0 * max_variation / 6.0).ceil() as i64,
            };
        }

        // Quick check: if nominal already violates, compute how often
        // (could be 100% or less due to variation in favorable direction)

        let mut rng = SimpleRng::new(self.seed);
        let mut violations = 0u32;
        let mut worst_spacing = nominal_spacing;

        for _ in 0..self.num_samples {
            // Sample CD variation for both shapes
            let cd_a = self.variation.cd_variation.sample(rng.next_f64(), rng.next_f64());
            let cd_b = self.variation.cd_variation.sample(rng.next_f64(), rng.next_f64());

            // Sample overlay error
            let ovl_x = self.variation.overlay_x.sample(rng.next_f64(), rng.next_f64());
            let ovl_y = self.variation.overlay_y.sample(rng.next_f64(), rng.next_f64());

            // Apply variation to bboxes:
            // CD variation grows/shrinks each box symmetrically
            // Overlay shifts the second box relative to the first
            let varied_a = DbBBox::from_corners(
                DbCoord::new(
                    bbox_a.min.x - (cd_a / 2.0).round() as i64,
                    bbox_a.min.y - (cd_a / 2.0).round() as i64,
                ),
                DbCoord::new(
                    bbox_a.max.x + (cd_a / 2.0).round() as i64,
                    bbox_a.max.y + (cd_a / 2.0).round() as i64,
                ),
            );

            let varied_b = DbBBox::from_corners(
                DbCoord::new(
                    bbox_b.min.x - (cd_b / 2.0).round() as i64 + ovl_x.round() as i64,
                    bbox_b.min.y - (cd_b / 2.0).round() as i64 + ovl_y.round() as i64,
                ),
                DbCoord::new(
                    bbox_b.max.x + (cd_b / 2.0).round() as i64 + ovl_x.round() as i64,
                    bbox_b.max.y + (cd_b / 2.0).round() as i64 + ovl_y.round() as i64,
                ),
            );

            let spacing = bbox_min_spacing(&varied_a, &varied_b);
            worst_spacing = worst_spacing.min(spacing);

            if spacing < required_spacing {
                violations += 1;
            }
        }

        let probability = violations as f64 / self.num_samples as f64;

        // Estimate 3-sigma spacing analytically
        // Total sigma for spacing: sqrt(cd_a² + cd_b² + ovl²)
        let total_sigma = (
            self.variation.cd_variation.sigma.powi(2) * 2.0 +
            self.variation.overlay_x.sigma.powi(2) +
            self.variation.overlay_y.sigma.powi(2)
        ).sqrt();

        let three_sigma_spacing = nominal_spacing - (3.0 * total_sigma).ceil() as i64;

        ProbabilisticResult {
            rule_type: DrcRuleType::MinSpacing,
            nominal_spacing,
            required_spacing,
            violation_probability: probability,
            samples: self.num_samples,
            violations_observed: violations,
            worst_spacing,
            three_sigma_spacing,
        }
    }

    /// Analytical check for spacing between parallel edges
    ///
    /// When two edges are parallel (common in rectilinear layouts),
    /// the spacing follows a normal distribution and we can compute
    /// the violation probability exactly using the error function.
    pub fn check_spacing_analytical(
        &self,
        nominal_spacing: i64,
        required_spacing: i64,
    ) -> ProbabilisticResult {
        // Total variation sigma for spacing between two shapes:
        // σ_total = sqrt(σ_cd_a² + σ_cd_b² + σ_ovl²)
        // The spacing decreases when CDs grow or overlay shifts shapes together
        let total_sigma = (
            self.variation.cd_variation.sigma.powi(2) * 2.0 +
            self.variation.overlay_x.sigma.powi(2).max(self.variation.overlay_y.sigma.powi(2))
        ).sqrt();

        if total_sigma < 1e-10 {
            // No variation - deterministic result
            let prob = if nominal_spacing < required_spacing { 1.0 } else { 0.0 };
            return ProbabilisticResult {
                rule_type: DrcRuleType::MinSpacing,
                nominal_spacing,
                required_spacing,
                violation_probability: prob,
                samples: 0,
                violations_observed: 0,
                worst_spacing: nominal_spacing,
                three_sigma_spacing: nominal_spacing,
            };
        }

        // Spacing is normally distributed: N(nominal, σ_total²)
        // P(violation) = P(spacing < required) = Φ((required - nominal) / σ_total)
        // where Φ is the standard normal CDF
        let z = (required_spacing as f64 - nominal_spacing as f64) / total_sigma;
        let probability = normal_cdf(z);

        let three_sigma_spacing = nominal_spacing - (3.0 * total_sigma).ceil() as i64;

        ProbabilisticResult {
            rule_type: DrcRuleType::MinSpacing,
            nominal_spacing,
            required_spacing,
            violation_probability: probability,
            samples: 0,
            violations_observed: 0,
            worst_spacing: three_sigma_spacing,
            three_sigma_spacing,
        }
    }
}

/// Compute minimum spacing between two bounding boxes
fn bbox_min_spacing(a: &DbBBox, b: &DbBBox) -> i64 {
    if a.intersects(b) {
        return 0;
    }

    let dx = if a.max.x < b.min.x {
        b.min.x - a.max.x
    } else if b.max.x < a.min.x {
        a.min.x - b.max.x
    } else {
        0
    };

    let dy = if a.max.y < b.min.y {
        b.min.y - a.max.y
    } else if b.max.y < a.min.y {
        a.min.y - b.max.y
    } else {
        0
    };

    dx.max(dy)
}

/// Standard normal CDF approximation (Abramowitz & Stegun 7.1.26)
/// Accurate to ~1.5e-7
fn normal_cdf(x: f64) -> f64 {
    if x < -8.0 { return 0.0; }
    if x > 8.0 { return 1.0; }

    let t = 1.0 / (1.0 + 0.2316419 * x.abs());
    let d = 0.3989422804014327;  // 1/sqrt(2π)

    let poly = t * (0.319381530
        + t * (-0.356563782
            + t * (1.781477937
                + t * (-1.821255978
                    + t * 1.330274429))));

    let cdf = 1.0 - d * (-x * x / 2.0).exp() * poly;

    if x >= 0.0 {
        cdf
    } else {
        1.0 - cdf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normal_cdf() {
        // CDF(0) = 0.5
        assert!((normal_cdf(0.0) - 0.5).abs() < 1e-6);

        // CDF(-inf) ≈ 0
        assert!(normal_cdf(-8.0) < 1e-10);

        // CDF(+inf) ≈ 1
        assert!((normal_cdf(8.0) - 1.0).abs() < 1e-10);

        // CDF(1.96) ≈ 0.975 (97.5th percentile)
        assert!((normal_cdf(1.96) - 0.975).abs() < 0.001);

        // CDF(-1.96) ≈ 0.025
        assert!((normal_cdf(-1.96) - 0.025).abs() < 0.001);

        // CDF(3.0) ≈ 0.99865
        assert!((normal_cdf(3.0) - 0.99865).abs() < 0.001);
    }

    #[test]
    fn test_deterministic_pass() {
        // H₀ verification: shapes far apart should have 0% violation probability

        let variation = ProcessVariation::typical_28nm();
        let checker = ProbabilisticDrc::new(variation, 1000);

        let a = DbBBox::from_corners(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbBBox::from_corners(DbCoord::new(1000, 0), DbCoord::new(1100, 100));

        let result = checker.check_spacing_mc(&a, &b, 200);

        assert!(result.is_pass(), "Far shapes should never violate");
        assert_eq!(result.violation_probability, 0.0);
    }

    #[test]
    fn test_deterministic_fail() {
        // Shapes that overlap should always violate
        let variation = ProcessVariation::typical_28nm();
        let checker = ProbabilisticDrc::new(variation, 1000);

        let a = DbBBox::from_corners(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbBBox::from_corners(DbCoord::new(50, 0), DbCoord::new(150, 100));

        let result = checker.check_spacing_mc(&a, &b, 200);

        assert!(result.violation_probability > 0.99, "Overlapping shapes should always violate 200nm spacing");
    }

    #[test]
    fn test_probabilistic_region() {
        // Shapes at nominal spacing that is close to the required spacing
        // should have intermediate violation probability
        let variation = ProcessVariation::custom(5.0, 10.0);
        let checker = ProbabilisticDrc::new(variation, 10000);

        // Nominal spacing = 200, required = 200
        // With variation, sometimes it will be less, sometimes more
        let a = DbBBox::from_corners(DbCoord::new(0, 0), DbCoord::new(100, 100));
        let b = DbBBox::from_corners(DbCoord::new(300, 0), DbCoord::new(400, 100));

        let result = checker.check_spacing_mc(&a, &b, 200);

        // At nominal = required, probability should be ~0.5
        // (slightly less due to only negative variations causing violation)
        assert!(result.violation_probability > 0.1 && result.violation_probability < 0.9,
            "At nominal=required, probability should be intermediate, got {}",
            result.violation_probability);
    }

    #[test]
    fn test_analytical_vs_mc() {
        // Analytical and MC should give similar results
        let variation = ProcessVariation::custom(5.0, 10.0);
        let checker = ProbabilisticDrc::new(variation, 50000);

        // Nominal spacing = 220, required = 200
        let analytical = checker.check_spacing_analytical(220, 200);
        let mc = checker.check_spacing_mc(
            &DbBBox::from_corners(DbCoord::new(0, 0), DbCoord::new(100, 100)),
            &DbBBox::from_corners(DbCoord::new(320, 0), DbCoord::new(420, 100)),
            200,
        );

        // Both should give similar probabilities (within ~5%)
        let diff = (analytical.violation_probability - mc.violation_probability).abs();
        assert!(diff < 0.05,
            "Analytical ({:.4}) and MC ({:.4}) should agree within 5%, diff={:.4}",
            analytical.violation_probability, mc.violation_probability, diff);
    }

    #[test]
    fn test_yield_target() {
        let variation = ProcessVariation::typical_28nm();
        let checker = ProbabilisticDrc::new(variation, 1000);

        // Shapes with large margin should meet 99.7% yield
        let result = checker.check_spacing_analytical(500, 200);
        assert!(result.meets_yield(0.997), "Large margin should meet 3-sigma yield");

        // Shapes at exact minimum should not meet 3-sigma yield
        let result2 = checker.check_spacing_analytical(200, 200);
        assert!(!result2.meets_yield(0.997), "Nominal=required should not meet 3-sigma yield");
    }

    #[test]
    fn test_variation_param_sampling() {
        let param = VariationParam::new("test", 0.0, 10.0);
        let mut rng = SimpleRng::new(42);

        let mut sum = 0.0;
        let mut sum_sq = 0.0;
        let n = 10000;

        for _ in 0..n {
            let v = param.sample(rng.next_f64(), rng.next_f64());
            sum += v;
            sum_sq += v * v;
        }

        let mean = sum / n as f64;
        let variance = sum_sq / n as f64 - mean * mean;
        let sigma = variance.sqrt();

        // Mean should be close to 0
        assert!(mean.abs() < 1.0, "Mean should be near 0, got {}", mean);

        // Sigma should be close to 10
        assert!((sigma - 10.0).abs() < 1.0, "Sigma should be near 10, got {}", sigma);
    }
}
