/// Unit-space vertices of a five-pointed star inscribed in the unit box, with
/// the given inner-radius ratio.
pub fn star_vertices(inner: f64) -> [(f64, f64); 10] {
    let mut vertices = [(0.0, 0.0); 10];
    for (k, slot) in vertices.iter_mut().enumerate() {
        let r = if k % 2 == 0 { 0.5 } else { 0.5 * inner };
        let angle = -std::f64::consts::FRAC_PI_2 + (k as f64) * std::f64::consts::PI / 5.0;
        *slot = (0.5 + r * angle.cos(), 0.5 + r * angle.sin());
    }
    vertices
}
