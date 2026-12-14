// Nebulosa (estilo MilkDrop): nubes de ruido fractal arrastradas por un flujo lento; el
// espectro enciende las nubes por bandas de color y cada golpe deja un destello que se
// difumina con la realimentación.
float n2(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + 1.0), f.x), f.y);
}
float fbm(vec2 p) {
    float v = 0.0;
    float am = 0.5;
    for (int i = 0; i < 4; i++) {
        v += am * n2(p);
        p = rot(p, 0.6) * 2.03;
        am *= 0.5;
    }
    return v;
}
void main() {
    float t = a.info.x * (0.6 + a.cfg.z * 0.4);
    vec2 p = centered(uv);
    vec2 flow = vec2(fbm(p * 3.0 + t * 0.1), fbm(p * 3.0 - t * 0.1 + 5.0)) - 0.5;
    vec2 q = uv + flow * 0.006 * (1.0 + a.band.y);
    vec3 c = prev_fb(q) * decay(0.93, 0.985);
    float f = fbm(p * 2.5 + flow * 2.0 + vec2(t * 0.05, 0.0));
    float s = spec_f(fract(f * 1.7));
    c += hsv(fract(0.6 + f * 0.6 + t * 0.02), 0.7, 1.0) * pow(f, 3.0) * s * 0.18;
    c += vec3(1.0, 0.9, 0.8) * a.band.w * 0.08 * smoothstep(0.45, 0.0, length(p - 0.2 * vec2(sin(t), cos(t * 0.7))));
    color = title_fb(min(c, vec3(1.2)), vec2(0.5, 0.5), 0.16);
}
