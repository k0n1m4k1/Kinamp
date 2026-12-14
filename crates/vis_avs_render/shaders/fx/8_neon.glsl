// Marquesina de neón: el título grande con brillo de neón que late con los graves y el
// espectro reflejado en el suelo.
void main() {
    float t = a.info.x;
    vec3 c = vec3(0.015, 0.01, 0.03);
    vec3 col = hsv(t * 0.04, 0.75, 1.0);
    // Halo: muestras del título alrededor (desenfoque barato).
    float glow = 0.0;
    float rad = (0.01 + 0.012 * a.band.x) * a.info.z;
    vec2 px = 1.0 / vec2(a.info.w, a.info.z);
    for (int k = 0; k < 12; k++) {
        float an = float(k) * TAU / 12.0;
        glow += title_at(uv + vec2(cos(an), sin(an)) * rad * px, vec2(0.5, 0.4), 0.42);
    }
    glow /= 12.0;
    float al = a.tinfo.z;
    c += col * glow * 1.4 * al * (0.6 + 0.6 * a.band.w);
    float cov = title_at(uv, vec2(0.5, 0.4), 0.42) * al;
    c = mix(c, mix(col, vec3(1.0), 0.6), cov);
    // Suelo con el espectro reflejado.
    if (uv.y > 0.62) {
        float y = (uv.y - 0.62) / 0.38;
        float s = spec_f(abs(uv.x - 0.5) * 2.0);
        float bar = step(1.0 - s, 1.0 - y);
        c += hsv(0.5 + uv.x * 0.3 + t * 0.03, 0.8, 0.6) * bar * (1.0 - y) * 0.7;
        c += col * 0.25 * title_at(vec2(uv.x, 0.62 - (uv.y - 0.62) * 1.5), vec2(0.5, 0.4), 0.42) * al * (1.0 - y);
        // Rejilla del suelo.
        float gl = smoothstep(0.03, 0.0, abs(fract(1.0 / (y + 0.05) + a.extra.z) - 0.5) - 0.47);
        c += hsv(0.8, 0.7, 0.3) * gl * y;
    }
    color = vec4(c, 1.0);
}
