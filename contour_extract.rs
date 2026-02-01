// Contour Extraction from Aerial Image
// SEED D4: ContourExtract - marching squares for lithography contours
//
// H₀: ContourExtract produces closed contours at threshold crossings
//
// THREE INSIGHTS - Insight #2: Litho-Aware Cursor (continued)
//
// After computing the aerial image (PSF convolution), we need to extract
// the printed contour - the boundary where intensity equals the resist threshold.
//
// Marching Squares algorithm:
// 1. For each 2x2 cell of pixels, determine which corners are above/below threshold
// 2. This gives 16 cases (4 bits), each with a known edge pattern
// 3. Interpolate edge crossings for sub-pixel accuracy
// 4. Connect edges into continuous contours

use crate::semiconductor::coord::{DbCoord, DbBBox};

/// A point on a contour (sub-pixel precision)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContourPoint {
    pub x: f64,
    pub y: f64,
}

impl ContourPoint {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Convert to DbCoord (with rounding)
    pub fn to_db_coord(&self, pixel_size: f64) -> DbCoord {
        DbCoord::new(
            (self.x * pixel_size).round() as i64,
            (self.y * pixel_size).round() as i64,
        )
    }

    /// Distance to another point
    pub fn distance(&self, other: &Self) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

/// A single closed contour
#[derive(Clone, Debug)]
pub struct Contour {
    pub points: Vec<ContourPoint>,
    pub is_hole: bool,  // True if this is a hole (CW winding)
}

impl Contour {
    pub fn new() -> Self {
        Self {
            points: Vec::new(),
            is_hole: false,
        }
    }

    /// Add a point to the contour
    pub fn push(&mut self, point: ContourPoint) {
        self.points.push(point);
    }

    /// Number of points
    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Compute signed area (positive = CCW = solid, negative = CW = hole)
    pub fn signed_area(&self) -> f64 {
        if self.points.len() < 3 {
            return 0.0;
        }

        let mut area = 0.0;
        let n = self.points.len();

        for i in 0..n {
            let j = (i + 1) % n;
            area += self.points[i].x * self.points[j].y;
            area -= self.points[j].x * self.points[i].y;
        }

        area / 2.0
    }

    /// Determine winding and set is_hole flag
    pub fn compute_winding(&mut self) {
        self.is_hole = self.signed_area() < 0.0;
    }

    /// Bounding box
    pub fn bbox(&self) -> (f64, f64, f64, f64) {
        if self.points.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }

        let mut min_x = f64::MAX;
        let mut min_y = f64::MAX;
        let mut max_x = f64::MIN;
        let mut max_y = f64::MIN;

        for p in &self.points {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }

        (min_x, min_y, max_x, max_y)
    }

    /// Perimeter length
    pub fn perimeter(&self) -> f64 {
        if self.points.len() < 2 {
            return 0.0;
        }

        let mut perim = 0.0;
        let n = self.points.len();

        for i in 0..n {
            let j = (i + 1) % n;
            perim += self.points[i].distance(&self.points[j]);
        }

        perim
    }

    /// Simplify contour by removing points that don't contribute much
    /// Uses Douglas-Peucker algorithm
    pub fn simplify(&self, epsilon: f64) -> Self {
        if self.points.len() <= 2 {
            return self.clone();
        }

        let simplified = douglas_peucker(&self.points, epsilon);

        Contour {
            points: simplified,
            is_hole: self.is_hole,
        }
    }
}

impl Default for Contour {
    fn default() -> Self {
        Self::new()
    }
}

/// Douglas-Peucker line simplification
fn douglas_peucker(points: &[ContourPoint], epsilon: f64) -> Vec<ContourPoint> {
    if points.len() <= 2 {
        return points.to_vec();
    }

    // Find point with maximum distance from line between first and last
    let first = &points[0];
    let last = &points[points.len() - 1];

    let mut max_dist = 0.0;
    let mut max_idx = 0;

    for (i, p) in points.iter().enumerate().skip(1).take(points.len() - 2) {
        let dist = point_line_distance(p, first, last);
        if dist > max_dist {
            max_dist = dist;
            max_idx = i;
        }
    }

    if max_dist > epsilon {
        // Recursively simplify
        let mut left = douglas_peucker(&points[..=max_idx], epsilon);
        let right = douglas_peucker(&points[max_idx..], epsilon);

        // Combine (remove duplicate middle point)
        left.pop();
        left.extend(right);
        left
    } else {
        // Just keep endpoints
        vec![*first, *last]
    }
}

/// Distance from point to line segment
fn point_line_distance(p: &ContourPoint, a: &ContourPoint, b: &ContourPoint) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len_sq = dx * dx + dy * dy;

    if len_sq < 1e-10 {
        return p.distance(a);
    }

    // Project p onto line ab
    let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq;
    let t = t.clamp(0.0, 1.0);

    let proj_x = a.x + t * dx;
    let proj_y = a.y + t * dy;

    let px = p.x - proj_x;
    let py = p.y - proj_y;

    (px * px + py * py).sqrt()
}

/// Marching squares lookup table
/// Each entry describes edges for a 4-bit case (corners above threshold)
/// Bit order: bottom-left, bottom-right, top-right, top-left
/// Edge order: [entry, exit] for CCW traversal (high values on left)
const MARCHING_SQUARES: [[i8; 4]; 16] = [
    [-1, -1, -1, -1],  // 0000: all below - no edges
    [3, 0, -1, -1],    // 0001: bottom-left above - left→bottom
    [1, 0, -1, -1],    // 0010: bottom-right above - right→bottom
    [3, 1, -1, -1],    // 0011: both bottom above - left→right
    [2, 1, -1, -1],    // 0100: top-right above - top→right
    [1, 0, 3, 2],      // 0101: saddle (BL + TR) - ambiguous
    [2, 0, -1, -1],    // 0110: both right above - top→bottom
    [3, 2, -1, -1],    // 0111: all but top-left above - left→top
    [3, 2, -1, -1],    // 1000: top-left above - left→top
    [2, 0, -1, -1],    // 1001: both left above - top→bottom
    [3, 0, 2, 1],      // 1010: saddle (BR + TL) - ambiguous
    [2, 1, -1, -1],    // 1011: all but top-right above - top→right
    [3, 1, -1, -1],    // 1100: both top above - left→right
    [1, 0, -1, -1],    // 1101: all but bottom-right above - right→bottom
    [3, 0, -1, -1],    // 1110: all but bottom-left above - left→bottom
    [-1, -1, -1, -1],  // 1111: all above - no edges
];

/// Edge indices: 0=bottom, 1=right, 2=top, 3=left

/// Contour extractor using marching squares
pub struct ContourExtractor {
    /// Threshold for contour extraction
    pub threshold: f32,
    /// Minimum contour length to keep
    pub min_points: usize,
}

impl ContourExtractor {
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold,
            min_points: 4,
        }
    }

    /// Extract contours from an aerial image
    pub fn extract(
        &self,
        image: &[f32],
        width: usize,
        height: usize,
    ) -> Vec<Contour> {
        if width < 2 || height < 2 {
            return Vec::new();
        }

        let mut contours = Vec::new();
        let mut visited = vec![false; (width - 1) * (height - 1)];

        // Scan for starting cells
        for y in 0..height - 1 {
            for x in 0..width - 1 {
                let cell_idx = y * (width - 1) + x;
                if visited[cell_idx] {
                    continue;
                }

                let case = self.get_case(image, width, x, y);
                if case == 0 || case == 15 {
                    continue;  // No contour here
                }

                // Trace contour starting from this cell
                if let Some(contour) = self.trace_contour(
                    image, width, height, x, y, &mut visited
                ) {
                    if contour.len() >= self.min_points {
                        contours.push(contour);
                    }
                }
            }
        }

        // Compute winding for each contour
        for c in &mut contours {
            c.compute_winding();
        }

        contours
    }

    /// Get marching squares case for a cell
    fn get_case(&self, image: &[f32], width: usize, x: usize, y: usize) -> u8 {
        let bl = image[y * width + x] >= self.threshold;
        let br = image[y * width + x + 1] >= self.threshold;
        let tr = image[(y + 1) * width + x + 1] >= self.threshold;
        let tl = image[(y + 1) * width + x] >= self.threshold;

        (bl as u8) | ((br as u8) << 1) | ((tr as u8) << 2) | ((tl as u8) << 3)
    }

    /// Trace a single contour using marching squares
    ///
    /// Edge numbering: 0=bottom, 1=right, 2=top, 3=left
    /// When we exit via edge E, we enter the neighbor cell via the opposite edge.
    fn trace_contour(
        &self,
        image: &[f32],
        width: usize,
        height: usize,
        start_x: usize,
        start_y: usize,
        visited: &mut [bool],
    ) -> Option<Contour> {
        let mut contour = Contour::new();
        let mut x = start_x;
        let mut y = start_y;
        let mut entry_edge: Option<i8> = None;  // Edge we entered this cell through

        let max_iters = width * height * 4;
        let mut iters = 0;

        loop {
            iters += 1;
            if iters > max_iters {
                break;
            }

            let cell_idx = y * (width - 1) + x;
            visited[cell_idx] = true;

            let case = self.get_case(image, width, x, y);
            if case == 0 || case == 15 {
                break;  // No contour in this cell
            }

            let edges = MARCHING_SQUARES[case as usize];

            // Count corners above threshold to determine if we're tracing a hole
            let corners_above = (case as u32).count_ones();

            // Get the two edges for this case (or 4 for saddle points)
            // If more corners above than below, we're tracing around a dark region (hole)
            // so reverse the edge direction
            let reverse = corners_above > 2;

            let edge_pairs: Vec<(i8, i8)> = if edges[2] >= 0 {
                // Saddle point: two edge pairs
                if reverse {
                    vec![(edges[1], edges[0]), (edges[3], edges[2])]
                } else {
                    vec![(edges[0], edges[1]), (edges[2], edges[3])]
                }
            } else {
                if reverse {
                    vec![(edges[1], edges[0])]
                } else {
                    vec![(edges[0], edges[1])]
                }
            };

            // Find the edge pair we should use
            let mut found_exit = false;
            for (e1, e2) in edge_pairs {
                // Determine which edge is entry and which is exit
                let (in_edge, out_edge) = if entry_edge.is_none() {
                    // First cell: just pick one
                    (e1, e2)
                } else if Some(e1) == entry_edge {
                    (e1, e2)
                } else if Some(e2) == entry_edge {
                    (e2, e1)
                } else {
                    continue;
                };

                // Add the crossing point for the entry edge
                if let Some(point) = self.interpolate_edge(image, width, x, y, in_edge) {
                    contour.push(point);
                }

                // Move to neighbor cell via exit edge
                let (nx, ny) = match out_edge {
                    0 => {  // Exit bottom -> go to cell below
                        if y == 0 { break; }
                        (x, y - 1)
                    }
                    1 => {  // Exit right -> go to cell to right
                        if x + 1 >= width - 1 { break; }
                        (x + 1, y)
                    }
                    2 => {  // Exit top -> go to cell above
                        if y + 1 >= height - 1 { break; }
                        (x, y + 1)
                    }
                    3 => {  // Exit left -> go to cell to left
                        if x == 0 { break; }
                        (x - 1, y)
                    }
                    _ => break,
                };

                // Entry edge for next cell is opposite of our exit
                let next_entry = (out_edge + 2) % 4;

                // Check if we've returned to start
                if nx == start_x && ny == start_y && contour.len() > 2 {
                    return Some(contour);
                }

                x = nx;
                y = ny;
                entry_edge = Some(next_entry);
                found_exit = true;
                break;
            }

            if !found_exit {
                break;
            }
        }

        if contour.len() >= self.min_points {
            Some(contour)
        } else {
            None
        }
    }

    /// Interpolate crossing point on an edge
    fn interpolate_edge(
        &self,
        image: &[f32],
        width: usize,
        x: usize,
        y: usize,
        edge: i8,
    ) -> Option<ContourPoint> {
        let (v1, v2, x1, y1, x2, y2) = match edge {
            0 => {  // Bottom edge
                let v1 = image[y * width + x];
                let v2 = image[y * width + x + 1];
                (v1, v2, x as f64, y as f64, (x + 1) as f64, y as f64)
            }
            1 => {  // Right edge
                let v1 = image[y * width + x + 1];
                let v2 = image[(y + 1) * width + x + 1];
                (v1, v2, (x + 1) as f64, y as f64, (x + 1) as f64, (y + 1) as f64)
            }
            2 => {  // Top edge
                let v1 = image[(y + 1) * width + x];
                let v2 = image[(y + 1) * width + x + 1];
                (v1, v2, x as f64, (y + 1) as f64, (x + 1) as f64, (y + 1) as f64)
            }
            3 => {  // Left edge
                let v1 = image[y * width + x];
                let v2 = image[(y + 1) * width + x];
                (v1, v2, x as f64, y as f64, x as f64, (y + 1) as f64)
            }
            _ => return None,
        };

        let t = if (v2 - v1).abs() > 1e-10 {
            ((self.threshold - v1) / (v2 - v1)) as f64
        } else {
            0.5
        };

        let t = t.clamp(0.0, 1.0);

        Some(ContourPoint::new(
            x1 + t * (x2 - x1),
            y1 + t * (y2 - y1),
        ))
    }
}

impl Default for ContourExtractor {
    fn default() -> Self {
        Self::new(0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_contour_area() {
        // CCW square
        let mut contour = Contour::new();
        contour.push(ContourPoint::new(0.0, 0.0));
        contour.push(ContourPoint::new(10.0, 0.0));
        contour.push(ContourPoint::new(10.0, 10.0));
        contour.push(ContourPoint::new(0.0, 10.0));

        let area = contour.signed_area();
        assert!((area - 100.0).abs() < 0.01, "CCW square area should be +100");

        contour.compute_winding();
        assert!(!contour.is_hole, "CCW should not be hole");
    }

    #[test]
    fn test_contour_hole() {
        // CW square (hole)
        let mut contour = Contour::new();
        contour.push(ContourPoint::new(0.0, 0.0));
        contour.push(ContourPoint::new(0.0, 10.0));
        contour.push(ContourPoint::new(10.0, 10.0));
        contour.push(ContourPoint::new(10.0, 0.0));

        contour.compute_winding();
        assert!(contour.is_hole, "CW should be hole");
    }

    #[test]
    fn test_extract_simple_contour() {
        // H₀ verification: ContourExtract produces closed contours at threshold crossings

        // Create a simple image with a bright square in the center
        let width = 20;
        let height = 20;
        let mut image = vec![0.0f32; width * height];

        // Fill center with 1.0
        for y in 5..15 {
            for x in 5..15 {
                image[y * width + x] = 1.0;
            }
        }

        let extractor = ContourExtractor::new(0.5);
        let contours = extractor.extract(&image, width, height);

        // Should have exactly one contour
        assert_eq!(contours.len(), 1, "Should extract one contour");

        let contour = &contours[0];

        // Contour should be closed (has multiple points)
        assert!(contour.len() >= 4, "Contour should have at least 4 points");

        // Should not be a hole (bright interior)
        assert!(!contour.is_hole, "Bright square should not be a hole");
    }

    #[test]
    fn test_extract_with_hole() {
        // Create a donut shape (outer bright, inner dark)
        let width = 30;
        let height = 30;
        let mut image = vec![0.0f32; width * height];

        // Fill outer ring
        for y in 5..25 {
            for x in 5..25 {
                image[y * width + x] = 1.0;
            }
        }

        // Cut out center
        for y in 10..20 {
            for x in 10..20 {
                image[y * width + x] = 0.0;
            }
        }

        let extractor = ContourExtractor::new(0.5);
        let contours = extractor.extract(&image, width, height);

        // Should have two contours (outer and hole)
        assert_eq!(contours.len(), 2, "Donut should have 2 contours (outer + hole), got {}", contours.len());

        let has_solid = contours.iter().any(|c| !c.is_hole);
        let has_hole = contours.iter().any(|c| c.is_hole);

        assert!(has_solid, "Should have solid contour");
        assert!(has_hole, "Should have hole contour");
    }

    #[test]
    fn test_simplify() {
        // Create a contour with many points on a straight line
        let mut contour = Contour::new();
        for i in 0..100 {
            contour.push(ContourPoint::new(i as f64, 0.0));
        }
        contour.push(ContourPoint::new(99.0, 50.0));
        contour.push(ContourPoint::new(0.0, 50.0));

        let simplified = contour.simplify(1.0);

        // Should reduce to just the corners
        assert!(simplified.len() < contour.len() / 2);
        assert!(simplified.len() >= 4);  // At least the corners
    }

    #[test]
    fn test_contour_perimeter() {
        let mut contour = Contour::new();
        contour.push(ContourPoint::new(0.0, 0.0));
        contour.push(ContourPoint::new(10.0, 0.0));
        contour.push(ContourPoint::new(10.0, 10.0));
        contour.push(ContourPoint::new(0.0, 10.0));

        let perim = contour.perimeter();
        assert!((perim - 40.0).abs() < 0.01, "Perimeter should be 40");
    }
}
