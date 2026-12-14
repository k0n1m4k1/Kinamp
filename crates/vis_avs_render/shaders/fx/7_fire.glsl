// Fuego: calor (en el alfa del fotograma anterior) que sube y se enfría; lo alimentan el
// espectro desde abajo y el título, que arde en el centro.
vec3 fire(float h) {
    return clamp(vec3(h * 3.0, h * 3.0 - 1.0, h * 3.0 - 2.0), 0.0, 1.0);
}

void main() {
    float t = a.info.x;
    vec2 px = 1.0 / vec2(a.info.w, a.info.z);
    float n = hash(floor(uv * vec2(a.info.w, a.info.z) * 0.5) + floor(t * 30.0));
    float wob = sin(uv.y * 40.0 + t * 6.0 + uv.x * 13.0) * 1.5;
    vec2 q = uv + vec2(((n - 0.5) * 3.0 + wob) * px.x, px.y * (1.5 + a.band.x * 1.2));
    float h = prev4(q).a;
    h = (h + prev4(q + vec2(px.x, 0.0)).a + prev4(q - vec2(px.x, 0.0)).a) / 3.0;
    h = max(h - (0.006 + 0.012 * n) * (240.0 / max(a.info.z, 1.0)) * 2.0, 0.0);
    // Base: el espectro calienta la fila inferior.
    float base = smoothstep(0.985, 1.0, uv.y);
    float flick = hash(vec2(floor(uv.x * a.info.w / 3.0), floor(t * 20.0)));
    h = max(h, base * spec_f(uv.x) * (0.35 + 0.75 * flick) * a.info.y);
    // Golpe: llamarada en toda la base.
    h = max(h, smoothstep(0.99, 1.0, uv.y) * a.band.w * 0.8 * flick);
    // Título en brasas.
    float cov = title_at(uv, vec2(0.5, 0.5), 0.3) * a.tinfo.z;
    h = max(h, cov * (0.55 + 0.35 * n));
    vec3 c = fire(h);
    c = mix(c, vec3(1.0, 0.9, 0.7), cov * 0.5);
    color = vec4(c, h);
}
