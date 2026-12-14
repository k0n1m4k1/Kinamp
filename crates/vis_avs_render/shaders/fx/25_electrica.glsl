// Onda eléctrica (estilo MilkDrop): la onda con brillo de neón, y la realimentación se aleja
// y gira levemente: cada trazo deja un túnel de ecos que cambia de color.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    vec2 q = rot(p, 0.01 * sin(t * 0.4)) * (1.015 + 0.02 * a.band.x);
    vec3 c = prev_fb(q / aspect() * vec2(1.0, -1.0) + 0.5) * decay(0.86, 0.96);
    c = mix(c, c.brg, 0.03);
    float y = 0.5 + 0.35 * wave_f(uv.x) * (0.6 + a.band.x);
    float d = abs(uv.y - y) * a.info.z;
    vec3 col = hsv(fract(t * 0.08), 0.6, 1.0);
    c += col * (exp(-d * 0.6) + 0.35 * exp(-d * 0.08)) * (0.7 + 0.6 * a.band.w);
    color = title_fb(min(c, vec3(1.3)), vec2(0.5, 0.15), 0.14);
}
