#version 450
// Pasada de post-proceso FXAA (variante compacta de FXAA de T. Lottes, NVIDIA 2009–2011):
// suaviza bordes según el contraste de luminancia en un entorno 3×3, con búsqueda a lo largo
// del borde de hasta ±8 px. Interfaz común de las pasadas de post-proceso de vis_avs:
// textura de entrada (binding 0) + sampler lineal (binding 1) + push constants (16 B).
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;

layout(set = 0, binding = 0) uniform texture2D src;
layout(set = 0, binding = 1) uniform sampler smp;
layout(push_constant) uniform Post {
    vec4 p; // xy = 1/tamaño (px), z = tiempo (s), w = parámetro de la pasada
    vec4 q; // letra: (opacidad, ancho usado del mapa, 0, 0)
} pc;

// @lyric

const float SPAN_MAX = 8.0;
const float REDUCE_MUL = 1.0 / 8.0;
const float REDUCE_MIN = 1.0 / 128.0;

vec3 tap(vec2 q) {
    return texture(sampler2D(src, smp), q).rgb;
}

void main() {
    vec2 r = pc.p.xy;
    vec3 rgbNW = tap(uv + vec2(-1.0, -1.0) * r);
    vec3 rgbNE = tap(uv + vec2(1.0, -1.0) * r);
    vec3 rgbSW = tap(uv + vec2(-1.0, 1.0) * r);
    vec3 rgbSE = tap(uv + vec2(1.0, 1.0) * r);
    vec3 rgbM = tap(uv);
    vec3 L = vec3(0.299, 0.587, 0.114);
    float lNW = dot(rgbNW, L);
    float lNE = dot(rgbNE, L);
    float lSW = dot(rgbSW, L);
    float lSE = dot(rgbSE, L);
    float lM = dot(rgbM, L);
    float lMin = min(lM, min(min(lNW, lNE), min(lSW, lSE)));
    float lMax = max(lM, max(max(lNW, lNE), max(lSW, lSE)));
    vec2 dir = vec2(-((lNW + lNE) - (lSW + lSE)), (lNW + lSW) - (lNE + lSE));
    float reduce = max((lNW + lNE + lSW + lSE) * (0.25 * REDUCE_MUL), REDUCE_MIN);
    float rcpMin = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * rcpMin, vec2(-SPAN_MAX), vec2(SPAN_MAX)) * r;
    vec3 a = 0.5 * (tap(uv + dir * (1.0 / 3.0 - 0.5)) + tap(uv + dir * (2.0 / 3.0 - 0.5)));
    vec3 b = a * 0.5 + 0.25 * (tap(uv + dir * -0.5) + tap(uv + dir * 0.5));
    float lB = dot(b, L);
    color = vec4(lyric_over((lB < lMin || lB > lMax) ? a : b), 1.0);
}
