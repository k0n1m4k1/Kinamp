// Ondas de agua: en cada tiempo (o golpe, sin BPM) cae una gota en un punto al azar, con
// fuerza según una banda del espectro; las ondas refractan el fondo (el espectro reflejado
// bajo el agua y cáusticas) y el título sumergido.
float clock() {
    return has_bpm() ? a.tempo.x : a.extra.z * 1.5;
}

// Altura del agua en `p` (coordenadas centradas).
float water(vec2 p) {
    float k = clock();
    float h = 0.0;
    for (int i = 0; i < 6; i++) {
        float n = floor(k) - float(i);
        float age = k - n;
        vec2 c = (vec2(hash(vec2(n, 1.3)), hash(vec2(n, 7.1))) - 0.5) * aspect() * 0.9;
        float amp = 0.3 + spec_f(hash(vec2(n, 3.7)) * 0.6);
        float rad = age * 0.22;
        float d = length(p - c) - rad;
        h += amp * sin(d * 70.0) * exp(-d * d * 400.0) * exp(-age * 0.45);
    }
    // Oleaje suave que crece con los graves (continuo: sin costuras verticales).
    float t = a.info.x;
    h += 0.08 * (0.3 + a.band.x) * sin(p.x * 5.0 + t * 1.5) * sin(p.y * 3.0 - t * 1.1);
    return h;
}

void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    float e = 2.0 / a.info.z;
    float h = water(p);
    vec2 n = vec2(water(p + vec2(e, 0.0)) - h, water(p + vec2(0.0, e)) - h) / e * 0.0025;
    vec2 q = uv + n * vec2(1.0, -1.0) * 0.6;
    // Fondo: azul profundo, cáusticas y el espectro como barras en el lecho.
    vec2 cp = centered(q) * 6.0;
    float caus = pow(abs(sin(cp.x + sin(cp.y * 1.3 + t)) * sin(cp.y + sin(cp.x * 1.1 - t * 0.8))), 3.0);
    vec3 c = mix(vec3(0.0, 0.08, 0.16), vec3(0.0, 0.25, 0.35), 1.0 - q.y) + caus * 0.12 * (0.5 + a.band.x);
    float sb = spec_f(abs(q.x - 0.5) * 2.0);
    c += hsv(0.5 + q.x * 0.2, 0.6, 0.5) * smoothstep(1.0 - sb * 0.5, 1.0 - sb * 0.5 + 0.04, q.y) * 0.6;
    // Título sumergido (refractado).
    vec2 tv = title_at2(mix(uv, q, 0.35), vec2(0.5, 0.45), 0.3) * a.tinfo.z;
    c = mix(c, vec3(0.7, 0.95, 1.0), tv.x * 0.75);
    c = mix(c, vec3(1.0), tv.y * 0.9);
    // Luz: brillo especular de las crestas.
    float spec = pow(max(0.0, dot(normalize(vec3(-n * 300.0, 1.0)), normalize(vec3(0.3, 0.4, 1.0)))), 40.0);
    c += vec3(0.8, 0.95, 1.0) * spec * 0.6 + vec3(0.2, 0.5, 0.6) * abs(h) * 0.25;
    color = vec4(c, 1.0);
}
