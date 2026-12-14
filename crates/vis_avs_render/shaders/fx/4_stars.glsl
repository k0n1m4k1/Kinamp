// Campo de estrellas: avanza con los graves y el tempo; con graves fuertes las estrellas se
// estiran en rayas (salto al hiperespacio). Cada estrella brilla con «su» banda del espectro,
// cada golpe lanza una onda desde el centro y la onda del audio forma un anillo. El título
// viaja hacia la cámara.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    float pr = length(p);
    vec2 dir = p / max(pr, 0.001);
    vec3 c = vec3(0.0, 0.0, 0.02) + 0.04 * a.band.x * hsv(t * 0.05, 0.6, 1.0);
    float speed = a.extra.z * 1.3 + 0.25 * a.band.w;
    float warp = 1.0 + 7.0 * smoothstep(0.35, 0.9, a.band.x);
    for (int l = 0; l < 5; l++) {
        float fl = float(l);
        float z = fract(fl * 0.2 - speed * 0.25);
        float scale = mix(22.0, 0.6, z);
        vec2 g = p * scale + fl * 17.0;
        vec2 cell = floor(g);
        vec2 f = fract(g) - 0.5;
        float hsh = hash(cell + fl);
        vec2 off = vec2(hash(cell + 3.1), hash(cell + 7.7)) - 0.5;
        vec2 e = f - off * 0.7;
        // Estirada en la dirección radial (rayas con graves fuertes).
        float er = dot(e, dir);
        vec2 et = e - er * dir;
        float d = length(et + dir * er / mix(1.0, warp, z));
        float sp = spec_f(hsh);
        float size = mix(0.025, 0.11, z) * (0.6 + 0.8 * sp + 0.4 * a.band.z);
        float star = smoothstep(size, 0.0, d) * step(0.3, hsh);
        float fade = smoothstep(0.0, 0.3, z) * smoothstep(1.0, 0.85, z);
        c += hsv(hsh * 0.7 + t * 0.02, 0.25 + 0.6 * sp, 1.0) * star * fade * (0.35 + 1.4 * sp + 0.6 * a.band.w);
    }
    // Onda expansiva de cada golpe.
    float shock = (1.0 - a.band.w) * 0.9;
    c += hsv(t * 0.07, 0.5, 1.0) * smoothstep(0.03, 0.0, abs(pr - shock)) * a.band.w * 0.7;
    // Onda del audio en anillo alrededor del centro.
    float w = wave_f(fract(atan(p.y, p.x) / TAU + 0.5));
    float dd = abs(pr - (0.05 + 0.05 * w + 0.03 * a.band.x)) * a.info.z;
    c += hsv(t * 0.05 + 0.5, 0.5, 1.0) * clamp(1.4 - dd, 0.0, 1.0) * 0.6 * a.info.y;
    // Título: se acerca desde el fondo, cada 8 s.
    if (a.tinfo.z > 0.0) {
        float k = fract(a.tinfo.w / 8.0);
        float hgt = 0.05 * exp(k * 2.6);
        float fd = smoothstep(0.0, 0.15, k) * (1.0 - smoothstep(0.75, 1.0, k));
        vec2 tv = title_at2(uv, vec2(0.5, 0.5), hgt);
        c = mix(c, vec3(0.6, 0.8, 1.0), tv.x * fd * a.tinfo.z * 0.85);
        c = mix(c, vec3(1.0, 0.97, 0.9), tv.y * fd * a.tinfo.z);
    }
    color = vec4(c, 1.0);
}
