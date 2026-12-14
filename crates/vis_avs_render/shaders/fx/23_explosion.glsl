// Explosión estelar (estilo MilkDrop): todo se expande hacia fuera desde el centro; en cada
// golpe nace una corona de rayos con los colores del espectro.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    float r = length(p);
    float th = atan(p.y, p.x);
    vec2 q = p * (0.965 - 0.02 * a.band.x);
    vec3 c = prev_fb(q / aspect() * vec2(1.0, -1.0) + 0.5) * decay(0.88, 0.965);
    float rays = pow(max(0.0, sin(th * 12.0 + t * 0.5)), 8.0) * spec_f(abs(sin(th * 3.0)));
    float core = smoothstep(0.12, 0.0, r) * (0.3 + a.band.w);
    c += hsv(fract(th / TAU + t * 0.03), 0.8, 1.0) * (rays * smoothstep(0.15, 0.0, r) * (0.5 + a.band.w) + core * 0.6);
    color = title_fb(min(c, vec3(1.2)), vec2(0.5, 0.85), 0.12);
}
