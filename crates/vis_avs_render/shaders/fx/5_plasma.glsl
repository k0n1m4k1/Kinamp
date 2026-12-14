// Plasma de graves: el plasma clásico, avanza con la fase musical; el título invierte los
// colores (como recortado en el plasma).
void main() {
    float t = a.extra.z * 0.8 + a.info.x * 0.1;
    vec2 p = centered(uv) * (3.0 + a.band.y);
    float v = sin(p.x * 3.0 + t);
    v += sin(p.y * 2.7 - t * 1.3);
    v += sin((p.x + p.y) * 2.2 + t * 0.7);
    v += sin(length(p + vec2(sin(t * 0.5), cos(t * 0.3))) * 4.0 - t);
    v *= 0.25;
    vec3 c = hsv(v * 0.5 + a.info.x * 0.03, 0.8, 0.55 + 0.35 * sin(v * PI * 2.0 + t) * 0.5 + 0.3 * a.band.w);
    c *= 0.6 + 0.4 * a.info.y;
    float cov = title_at(uv, vec2(0.5, 0.5), 0.34) * a.tinfo.z;
    c = mix(c, vec3(1.0) - c, cov);
    color = vec4(c, 1.0);
}
