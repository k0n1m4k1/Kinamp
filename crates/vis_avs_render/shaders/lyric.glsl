// Letra sincronizada sobre la imagen final (build_fx.py lo inserta en copy.frag y fxaa.frag en
// lugar de la línea `// @lyric`). Mapa de cobertura del render (`LYRIC_W`×`LYRIC_H`, 1 B/px,
// gpu.rs): filas < LSPLIT = línea que se canta (crema), el resto = la siguiente (gris). Se
// dibuja abajo, centrada, con un contorno oscuro para leerse sobre cualquier efecto.
// pc.q = (opacidad, ancho usado del mapa en px, 0, 0); con opacidad 0 no cuesta nada.
layout(set = 0, binding = 2, std430) readonly buffer Lyric {
    uint px[];
} lyr;

const int LW = 2048;
const int LH = 160;
const int LSPLIT = 100;

float lyr_at(int x, int y) {
    if (x < 0 || y < 0 || x >= LW || y >= LH) {
        return 0.0;
    }
    int i = y * LW + x;
    return float((lyr.px[i >> 2] >> uint((i & 3) * 8)) & 255u) / 255.0;
}

// Bilineal en coordenadas del mapa (px).
float lyr_f(vec2 m) {
    vec2 f = m - 0.5;
    ivec2 i = ivec2(floor(f));
    vec2 t = fract(f);
    float a = mix(lyr_at(i.x, i.y), lyr_at(i.x + 1, i.y), t.x);
    float b = mix(lyr_at(i.x, i.y + 1), lyr_at(i.x + 1, i.y + 1), t.x);
    return mix(a, b, t.y);
}

vec3 lyric_over(vec3 col) {
    float op = pc.q.x;
    float uw = pc.q.y;
    if (op <= 0.0 || uw <= 0.0) {
        return col;
    }
    vec2 res = 1.0 / pc.p.xy;
    vec2 p = uv * res;
    // Alto del bloque de dos líneas: 15 % de la imagen, al menos 36 px (sin pasar del 45 %)
    // para que se lea en la ventana acoplada pequeña; más estrecho si la línea no cabe.
    float hpx = max(res.y * 0.16, min(44.0, res.y * 0.5));
    float s = min(hpx / float(LH), res.x * 0.94 / uw);
    vec2 org = vec2((res.x - uw * s) * 0.5, res.y * 0.96 - float(LH) * s);
    vec2 m = (p - org) / s;
    if (m.x < -8.0 || m.y < -8.0 || m.x > uw + 8.0 || m.y > float(LH) + 8.0) {
        return col;
    }
    float c = lyr_f(m);
    // Contorno: máximo de la cobertura en un anillo de 4 px del mapa.
    float o = 0.0;
    for (int k = 0; k < 8; k++) {
        float a = float(k) * 0.7853982;
        o = max(o, lyr_f(m + vec2(cos(a), sin(a)) * 4.0));
    }
    bool nxt = m.y >= float(LSPLIT);
    vec3 tc = nxt ? vec3(0.86) : vec3(1.0, 0.96, 0.84);
    float ta = nxt ? 0.8 : 1.0;
    col = mix(col, col * 0.2, o * 0.8 * op);
    return mix(col, tc, c * ta * op);
}
