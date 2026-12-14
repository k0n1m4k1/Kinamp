// Túnel: avanza con los graves y el tempo y da un tirón en cada golpe; se estrecha con los
// graves y se retuerce con los medios. Las paredes llevan el espectro alrededor (cada
// frecuencia ilumina su franja) y anillos que destellan a ritmo. En el fondo, la onda en un
// anillo. El título va escrito a lo largo de las paredes y pasa junto a la cámara.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    p += 0.06 * vec2(sin(t * 0.7), cos(t * 0.5)) * (0.5 + a.band.y);
    float r = max(length(p), 0.001) * (1.0 + 0.18 * a.band.x);
    float th = atan(p.y, p.x);
    float depth = 0.25 / r + a.extra.z * 1.6 + 0.35 * a.band.w;
    th += sin(depth * 0.6 + t * 0.8) * 0.35 * a.band.y;
    float u = th / TAU + 0.5;
    // Rejilla de las paredes.
    float gx = abs(fract(u * 16.0) - 0.5);
    float gy = abs(fract(depth * 3.0) - 0.5);
    float grid = smoothstep(0.44, 0.5, max(gx, gy));
    // Espectro alrededor (simétrico), con las marcas de pico.
    float x = abs(u * 2.0 - 1.0);
    float s = spec_f(x);
    float pk = peak_f(x);
    float hue = depth * 0.04 + t * 0.03 + 0.3 * a.band.z;
    vec3 c = hsv(hue, 0.75, 0.12 + 0.9 * s) * (0.3 + 0.7 * grid);
    // Anillo que destella con cada golpe (uno por unidad de profundidad).
    float ring = smoothstep(0.08, 0.0, abs(fract(depth) - 0.5) - 0.42);
    c += hsv(hue + 0.5, 0.5, 1.0) * grid * (0.15 + 1.2 * a.band.w) * (0.4 + pk);
    c += hsv(hue + 0.15, 0.6, 1.0) * ring * a.band.w * 0.6;
    // Título en las paredes: dos vueltas por anillo, avanza con el túnel.
    if (a.tinfo.x > 1.0) {
        float ru = fract(u * 2.0 + 0.25);
        float band = fract(depth * 0.5);
        vec2 tp = vec2(ru * a.tinfo.x, (band - 0.3) / 0.4 * a.tinfo.y);
        float cov = (band > 0.3 && band < 0.7) ? title_tex(tp) : 0.0;
        c = mix(c, vec3(1.0, 0.95, 0.75), cov * max(a.tinfo.z, 0.35) * 0.9);
    }
    // Niebla en el fondo con la onda en anillo (osciloscopio).
    float rr = length(p);
    c *= smoothstep(0.0, 0.22, rr);
    float w = wave_f(fract(th / TAU + 0.5));
    float d = abs(rr - (0.07 + 0.035 * w + 0.02 * a.band.x)) * a.info.z;
    c += hsv(hue + 0.6, 0.6, 1.0) * clamp(1.5 - d, 0.0, 1.0) * (0.4 + 0.6 * a.info.y);
    c += 0.2 * a.band.w * hsv(t * 0.1, 0.5, 1.0) * (1.0 - rr);
    color = vec4(c, 1.0);
}
