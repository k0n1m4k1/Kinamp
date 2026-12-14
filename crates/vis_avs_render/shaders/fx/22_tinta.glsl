// Tinta (estilo MilkDrop): un flujo de rizos (campo rotacional) arrastra tinta de colores
// que inyecta la onda, dibujada como una cinta que cruza la pantalla.
vec2 curl(vec2 p, float t) {
    float e = 0.01;
    float n = sin(p.x * 4.0 + t) * cos(p.y * 3.0 - t * 0.7) + 0.5 * sin(p.x * 7.0 - p.y * 5.0 + t * 1.3);
    float nx = sin((p.x + e) * 4.0 + t) * cos(p.y * 3.0 - t * 0.7) + 0.5 * sin((p.x + e) * 7.0 - p.y * 5.0 + t * 1.3);
    float ny = sin(p.x * 4.0 + t) * cos((p.y + e) * 3.0 - t * 0.7) + 0.5 * sin(p.x * 7.0 - (p.y + e) * 5.0 + t * 1.3);
    return vec2(ny - n, -(nx - n)) / e;
}
void main() {
    float t = a.info.x * 0.5;
    vec2 p = centered(uv);
    vec2 v = curl(p * 1.5, t) * 0.0016 * (0.7 + a.band.y * 1.5);
    vec3 c = prev_fb(uv - v * vec2(1.0, -1.0)) * decay(0.95, 0.992);
    float y = 0.5 + 0.3 * wave_f(uv.x) + 0.1 * sin(uv.x * 4.0 + t * 2.0);
    float line = smoothstep(0.012, 0.0, abs(uv.y - y));
    c = mix(c, hsv(fract(t * 0.1 + uv.x * 0.5), 0.75, 1.0), line * (0.5 + 0.5 * a.band.x));
    color = title_fb(min(c, vec3(1.1)), vec2(0.5, 0.18), 0.14);
}
