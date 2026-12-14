// Superscope: el clásico del AVS, curvas trazadas con la onda (aquí tres: anillo, Lissajous
// y espiral) que giran con la fase musical, sobre el fotograma anterior que se aleja y se
// apaga (persistencia = ajuste «fade»).
const int SEG = 64;

vec2 curve(int k, float s, float t) {
    float w = wave_f(s);
    float ph = a.extra.z;
    if (k == 0) {
        float an = s * TAU + ph * 0.7;
        return vec2(cos(an), sin(an)) * (0.28 + 0.12 * w + 0.06 * a.band.x);
    } else if (k == 1) {
        float w2 = wave_f(fract(s + 0.25));
        return rot(vec2(w, w2) * 0.38, ph * 0.5);
    }
    float an = s * TAU * 3.0 - ph;
    return vec2(cos(an), sin(an)) * s * (0.42 + 0.1 * w);
}

void main() {
    float t = a.info.x;
    vec2 asp = aspect();
    vec2 p = centered(uv);
    // Realimentación: zoom hacia fuera y giro leve; más con el golpe.
    vec2 fq = rot(p, 0.01 + 0.03 * a.band.w) * (0.965 - 0.03 * a.band.w);
    vec3 c = prev(fq / asp * vec2(1.0, -1.0) + 0.5) * decay(0.8, 0.975);
    float pxs = 1.0 / a.info.z;
    for (int k = 0; k < 3; k++) {
        float d = 1e9;
        vec2 a0 = curve(k, 0.0, t);
        for (int i = 1; i <= SEG; i++) {
            vec2 a1 = curve(k, float(i) / float(SEG), t);
            vec2 pa = p - a0;
            vec2 ba = a1 - a0;
            float hh = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-8), 0.0, 1.0);
            d = min(d, length(pa - ba * hh));
            a0 = a1;
        }
        vec3 col = hsv(t * 0.05 + float(k) * 0.33, 0.7, 1.0);
        c += col * clamp(1.8 - d / pxs, 0.0, 1.0) * (0.35 + 0.4 * a.info.y + 0.4 * a.band.w);
    }
    c = title_overlay(min(c, vec3(1.0)), vec2(0.5, 0.86), 0.2, vec3(1.0));
    color = vec4(min(c, vec3(1.0)), 1.0);
}
