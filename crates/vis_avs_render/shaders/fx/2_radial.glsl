// Espectro radial: barras alrededor de un círculo (simétricas), centro que late con los
// graves y el título dentro del círculo.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    float r = length(p);
    float th = atan(p.x, p.y); // 0 arriba
    float x = abs(th) / PI;     // 0..1, espejo izquierda/derecha
    float nb = 64.0;
    float fb = x * nb;
    float h = spec_f(floor(fb) / nb);
    float r0 = 0.16 + 0.03 * a.band.x;
    float r1 = r0 + 0.28 * h;
    vec3 c = vec3(0.01, 0.01, 0.03) + 0.05 * hsv(t * 0.03, 0.6, 1.0) * (1.0 - r);
    if (r > r0 && r < r1 && fract(fb) < 0.7) {
        c = hsv(0.55 + 0.5 * x + t * 0.02, 0.75, 0.5 + 0.5 * (r - r0) / max(r1 - r0, 0.001));
    }
    // Reflejo suave de las barras (eco).
    float re = r0 + 0.30 * spec_f(x);
    c += hsv(0.6 + x * 0.4, 0.6, 0.25) * clamp(1.0 - abs(r - re) * a.info.z * 0.3, 0.0, 1.0);
    // Disco central.
    float disc = smoothstep(r0, r0 - 0.01, r);
    c = mix(c, vec3(0.03, 0.02, 0.06) + 0.25 * a.band.w * hsv(t * 0.1, 0.6, 1.0), disc);
    c = title_overlay2(c, vec2(0.5, 0.5), 0.2, hsv(t * 0.03 + 0.55, 0.5, 1.0), vec3(1.0));
    color = vec4(c, 1.0);
}
