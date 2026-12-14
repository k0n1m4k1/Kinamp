// Fractal de Julia (estilo MilkDrop): el parámetro del conjunto se pasea por el borde del de
// Mandelbrot siguiendo la fase musical y los graves; se funde con el fotograma anterior.
void main() {
    float t = a.extra.z * 0.15 + a.info.x * 0.03;
    vec2 p = centered(uv) * (2.6 - 0.4 * a.band.x);
    vec2 cc = 0.7885 * vec2(cos(t), sin(t * 1.13));
    vec2 z = rot(p, a.info.x * 0.05);
    float n = 0.0;
    for (int i = 0; i < 48; i++) {
        z = vec2(z.x * z.x - z.y * z.y, 2.0 * z.x * z.y) + cc;
        if (dot(z, z) > 16.0) {
            break;
        }
        n += 1.0;
    }
    float sm = n < 48.0 ? (n - log2(log2(dot(z, z))) + 4.0) / 48.0 : 0.0;
    float v = smoothstep(0.12, 0.7, sm) * (0.8 + 0.6 * spec_f(sm));
    vec3 f = hsv(fract(0.55 + sm * 1.2 + a.info.x * 0.02), 0.8, v);
    f += vec3(0.02, 0.03, 0.08) * step(48.0, n);
    vec3 c = max(f, prev_fb(uv) * decay(0.6, 0.85));
    color = title_fb(c, vec2(0.5, 0.85), 0.12);
}
