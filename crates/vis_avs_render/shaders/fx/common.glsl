#version 450
// Preámbulo común de los efectos de vis_avs (build_fx.py lo antepone a cada fx/*.glsl).
//
// Entradas de cada efecto:
// - UBO `a`: onda, espectro, tiempo, bandas (graves/medios/agudos/golpe) y datos del título.
// - `prev_tex`: el fotograma anterior del propio efecto (estelas, fuego, caleidoscopio…). Su
//   alfa es memoria libre del efecto (Fuego guarda ahí el calor); la salida final lo ignora.
// - `title.px`: el título de lo que suena rasterizado por el render (cobertura 0–255, 1 byte
//   por píxel, TW×TH), para dibujarlo o mezclarlo con el efecto. Dos líneas: artista arriba
//   (filas < tempo.z) y título debajo; sin artista, tempo.z = 0 y todo es título.
//
// build_fx.py renombra el `main` del efecto a `fx_main` y añade el `main` de verdad al final
// (desenfoque de movimiento común, `cfg.y`).
layout(location = 0) in vec2 uv; // (0,0) arriba a la izquierda
layout(location = 0) out vec4 color;

layout(set = 0, binding = 0, std140) uniform Audio {
    vec4 wave[144]; // 576 muestras mono, [-1, 1]
    vec4 spec[32];  // 128 bandas, 0..1 (−70…−10 dBFS), suavizadas (caída = ajuste del usuario)
    vec4 peaks[32]; // marcas de pico de cada banda, 0..1
    vec4 info;      // x = tiempo (s), y = reproduciendo (0/1), z = alto (px), w = ancho (px)
    vec4 band;      // x = graves, y = medios, z = agudos (0..1), w = golpe (1 en cada tiempo del BPM o golpe detectado, decae)
    vec4 tinfo;     // x = ancho usado del título (px del mapa), y = alto (px), z = opacidad, w = s desde el cambio
    vec4 extra;     // x = s desde el cambio de efecto, y = semilla, z = fase musical (avanza con graves/tempo), w = golpe detectado (sin tempo)
    vec4 cfg;       // x = persistencia de estelas (0..1), y = desenfoque de movimiento, z = velocidad, w = BPM (0 = desconocido)
    vec4 tempo;     // x = tiempos transcurridos (fract = posición en el tiempo), y = pulso del tempo, z = fila del título en el mapa, w = compases (x/4)
    vec4 clock;     // x = hora local (0..24, con fracción); y, z, w libres
} a;

layout(set = 0, binding = 1) uniform texture2D prev_tex;
layout(set = 0, binding = 2) uniform sampler smp;
layout(set = 0, binding = 3, std430) readonly buffer Title {
    uint px[];
} title;

const int TW = 2048;
const int TH = 256;
const float PI = 3.14159265;
const float TAU = 6.2831853;

float comp(vec4 v, int k) {
    return k == 0 ? v.x : (k == 1 ? v.y : (k == 2 ? v.z : v.w));
}

float wave_at(int i) {
    i = clamp(i, 0, 575);
    return comp(a.wave[i >> 2], i & 3);
}

float spec_at(int i) {
    i = clamp(i, 0, 127);
    return comp(a.spec[i >> 2], i & 3);
}

// Onda interpolada, x en 0..1.
float wave_f(float x) {
    float f = clamp(x, 0.0, 1.0) * 575.0;
    int i = int(f);
    return mix(wave_at(i), wave_at(i + 1), fract(f));
}

// Espectro interpolado, x en 0..1 (graves a la izquierda).
float spec_f(float x) {
    float f = clamp(x, 0.0, 1.0) * 127.0;
    int i = int(f);
    return mix(spec_at(i), spec_at(i + 1), fract(f));
}

float peak_at(int i) {
    i = clamp(i, 0, 127);
    return comp(a.peaks[i >> 2], i & 3);
}

float peak_f(float x) {
    float f = clamp(x, 0.0, 1.0) * 127.0;
    int i = int(f);
    return mix(peak_at(i), peak_at(i + 1), fract(f));
}

// Factor de persistencia para efectos con memoria: `lo` con persistencia 0, `hi` con 1.
float decay(float lo, float hi) {
    return mix(lo, hi, a.cfg.x);
}

// Hay tempo conocido.
bool has_bpm() {
    return a.cfg.w > 0.0;
}

vec3 hsv(float h, float s, float v) {
    vec3 k = clamp(abs(fract(h + vec3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
    return v * mix(vec3(1.0), k, s);
}

float hash(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

vec2 aspect() {
    return vec2(a.info.w / max(a.info.z, 1.0), 1.0);
}

// Coordenadas centradas con el aspecto corregido: y en −0,5..0,5, hacia arriba.
vec2 centered(vec2 q) {
    return (q - 0.5) * aspect() * vec2(1.0, -1.0);
}

vec2 rot(vec2 p, float ang) {
    float c = cos(ang);
    float s = sin(ang);
    return vec2(c * p.x - s * p.y, s * p.x + c * p.y);
}

vec3 prev(vec2 q) {
    return texture(sampler2D(prev_tex, smp), q).rgb;
}

vec4 prev4(vec2 q) {
    return texture(sampler2D(prev_tex, smp), q);
}

// ---------------------------------------------------------------- título

float tpx(int x, int y) {
    if (x < 0 || y < 0 || x >= TW || y >= TH) {
        return 0.0;
    }
    int i = y * TW + x;
    uint w = title.px[i >> 2];
    return float((w >> (8u * uint(i & 3))) & 255u) / 255.0;
}

// Cobertura bilineal en el punto `p` del mapa del título (px).
float title_tex(vec2 p) {
    vec2 f = p - 0.5;
    ivec2 i = ivec2(floor(f));
    vec2 r = fract(f);
    float t0 = mix(tpx(i.x, i.y), tpx(i.x + 1, i.y), r.x);
    float t1 = mix(tpx(i.x, i.y + 1), tpx(i.x + 1, i.y + 1), r.x);
    return mix(t0, t1, r.y);
}

// Cobertura (artista, título) en el punto `q` (uv), con el mapa centrado en `c` (uv) y de
// altura `hgt` (fracción del alto de pantalla; las dos líneas juntas), sin pasar del 92 % del
// ancho. Late un poco con el golpe. (0, 0) si no hay título.
vec2 title_at2(vec2 q, vec2 c, float hgt) {
    float tw = a.tinfo.x;
    float th = a.tinfo.y;
    if (tw < 1.0) {
        return vec2(0.0);
    }
    vec2 res = vec2(a.info.w, a.info.z);
    float s = min(hgt * res.y / th, 0.92 * res.x / tw) * (1.0 + 0.06 * a.band.w);
    vec2 d = (q - c) * res / s + vec2(tw, th) * 0.5;
    if (d.x < 0.0 || d.x > tw || d.y < 0.0 || d.y > th) {
        return vec2(0.0);
    }
    float cov = title_tex(d);
    return d.y < a.tempo.z ? vec2(cov, 0.0) : vec2(0.0, cov);
}

// Cobertura total (el artista algo más tenue).
float title_at(vec2 q, vec2 c, float hgt) {
    vec2 v = title_at2(q, c, hgt);
    return max(v.x * 0.8, v.y);
}

// Artista y título legibles encima de `c`: sombra difusa oscura, artista en `acol` y título
// en `tcol`.
vec3 title_overlay2(vec3 c, vec2 center, float hgt, vec3 acol, vec3 tcol) {
    float al = a.tinfo.z;
    if (al <= 0.0) {
        return c;
    }
    vec2 px = 1.0 / vec2(a.info.w, a.info.z);
    float sh = 0.0;
    for (int k = 0; k < 4; k++) {
        vec2 o = vec2(k == 0 ? 2.0 : (k == 1 ? -2.0 : 0.0), k == 2 ? 2.0 : (k == 3 ? -2.0 : 0.0)) * px * max(1.0, a.info.z / 240.0);
        sh = max(sh, title_at(uv + o + px * 2.0, center, hgt));
    }
    c = mix(c, c * 0.25, sh * al * 0.8);
    vec2 t = title_at2(uv, center, hgt);
    c = mix(c, acol, t.x * al * 0.9);
    return mix(c, tcol, t.y * al);
}

// Igual, con el artista derivado del color del título (más claro y desaturado).
vec3 title_overlay(vec3 c, vec2 center, float hgt, vec3 col) {
    return title_overlay2(c, center, hgt, mix(col, vec3(0.85), 0.45), col);
}

// ---------------------------------------------------------------- realimentación sin ecos del título

// Para efectos que realimentan el fotograma anterior (estilo MilkDrop): `title_fb` pone el
// título en blanco y guarda en el alfa cuánto título hay (alfa = 1 − k/2); `prev_fb` lee el
// fotograma anterior quitándole el título, para que no deje ecos. Un alfa < 0,5 (memoria de
// otro efecto, p. ej. el calor del Fuego) se toma como «sin título».
vec3 prev_fb(vec2 q) {
    vec4 p = prev4(q);
    float k = p.a >= 0.5 ? (1.0 - p.a) * 2.0 : 0.0;
    if (k <= 0.002) {
        return p.rgb;
    }
    if (k > 0.9) {
        return vec3(0.0);
    }
    return max((p.rgb - vec3(k)) / (1.0 - k), vec3(0.0));
}

// `title_fb` ya aplica el desenfoque de movimiento (sin el título anterior): el `main` común
// no lo repite.
bool fb_done = false;

vec4 title_fb(vec3 c, vec2 center, float hgt) {
    if (a.cfg.y > 0.0) {
        c = mix(c, prev_fb(uv), a.cfg.y);
    }
    fb_done = true;
    // Acotado a [0, 1] como lo guardará el fotograma: así `prev_fb` deshace el título exacto.
    c = clamp(c, 0.0, 1.0);
    vec2 t = title_at2(uv, center, hgt) * a.tinfo.z;
    float k = clamp(max(t.x * 0.8, t.y), 0.0, 1.0);
    return vec4(mix(c, vec3(1.0), k), 1.0 - 0.5 * k);
}
