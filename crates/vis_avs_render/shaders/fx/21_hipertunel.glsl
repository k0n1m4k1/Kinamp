// Hipertúnel (estilo MilkDrop): el fotograma anterior se expande desde el centro y un anillo
// del espectro nace en el fondo del túnel en cada fotograma: sensación de viaje continuo.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    float r = length(p);
    float th = atan(p.y, p.x);
    vec2 q = rot(p, 0.004 + 0.01 * a.band.z) * (0.965 - 0.03 * a.band.x);
    vec3 c = prev_fb(q / aspect() * vec2(1.0, -1.0) + 0.5) * decay(0.86, 0.94);
    float sp = spec_f(abs(fract(th / TAU + 0.5) - 0.5) * 2.0);
    float ring = smoothstep(0.03, 0.0, abs(r - (0.05 + 0.05 * sp)));
    c += hsv(fract(t * 0.06 + sp * 0.3), 0.85, 1.0) * ring * (1.0 + sp);
    // Paredes: anillos que corren hacia fuera (1/r) con el color del espectro.
    float wall = pow(0.5 + 0.5 * sin(0.9 / max(r, 0.02) - t * 6.0 * (0.6 + a.cfg.z * 0.4)), 6.0);
    c += hsv(fract(th / TAU + t * 0.04), 0.7, 1.0) * wall * smoothstep(0.08, 0.45, r) * (0.015 + 0.05 * sp);
    // Centro oscuro: el fondo del túnel.
    c *= smoothstep(0.0, 0.03, r);
    color = title_fb(min(c, vec3(1.2)), vec2(0.5, 0.85), 0.12);
}
