// Espejo líquido (estilo MilkDrop, «Rorschach»): realimentación simétrica respecto al eje
// vertical, deformada por un campo senoidal que respiran los medios; la onda se dibuja en
// horizontal y el espejo la convierte en mancha.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    vec2 s = vec2(abs(p.x), p.y);
    vec2 d = 0.006 * vec2(sin(s.y * 11.0 + t * 0.9), cos(s.x * 13.0 - t * 0.7)) * (0.6 + a.band.y);
    vec2 q = (s + d) * (0.99 - 0.01 * a.band.x);
    vec3 c = prev_fb(q / aspect() * vec2(1.0, -1.0) + 0.5) * decay(0.88, 0.97);
    c = c.gbr * 0.04 + c * 0.96;
    float y = 0.5 + 0.28 * wave_f(abs(uv.x - 0.5) * 2.0);
    float line = smoothstep(0.01, 0.0, abs(uv.y - y));
    c += hsv(fract(t * 0.04 + abs(p.x)), 0.7, 1.0) * line;
    color = title_fb(min(c, vec3(1.2)), vec2(0.5, 0.82), 0.14);
}
