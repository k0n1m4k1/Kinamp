// Espectro y osciloscopio: barras del espectro con marcas de pico + osciloscopio.
void main() {
    float t = a.info.x;
    vec3 bg = vec3(0.02, 0.03, 0.05) + 0.03 * vec3(0.5 + 0.5 * sin(t * 0.3), 0.5 + 0.5 * sin(t * 0.37 + 2.0), 0.5 + 0.5 * sin(t * 0.41 + 4.0)) * (1.0 - uv.y);
    vec3 c = bg;
    float fb = uv.x * 128.0;
    int b = min(int(fb), 127);
    float h = spec_at(b);
    float y = 1.0 - uv.y;
    if (fract(fb) < 0.75 && y < h) {
        c = mix(vec3(0.10, 0.55, 0.45), vec3(0.95, 0.80, 0.30), y) * (0.55 + 0.45 * a.info.y);
    }
    // Marcas de pico (caen según el ajuste «Caída de los picos»).
    float pk = peak_at(b);
    if (fract(fb) < 0.75 && pk > 0.01 && abs(y - pk - 1.5 / a.info.z) < 1.5 / a.info.z) {
        c = mix(vec3(0.9, 0.95, 1.0), vec3(1.0, 0.6, 0.3), pk);
    }
    // Osciloscopio: tramo vertical entre el mínimo y el máximo de la onda en la columna.
    float spp = 575.0 / max(a.info.w, 1.0);
    float fx = uv.x * 575.0;
    float x0 = clamp(fx - 0.5 * spp, 0.0, 575.0);
    float x1 = clamp(fx + 0.5 * spp, 0.0, 575.0);
    int i0 = min(int(x0), 574);
    float lo = mix(wave_at(i0), wave_at(i0 + 1), fract(x0));
    float hi = lo;
    int i1 = min(int(x1), 574);
    float we = mix(wave_at(i1), wave_at(i1 + 1), fract(x1));
    lo = min(lo, we);
    hi = max(hi, we);
    for (int j = 1; j <= 8; j++) {
        int i = i0 + j;
        if (i > i1) {
            break;
        }
        float v = wave_at(i);
        lo = min(lo, v);
        hi = max(hi, v);
    }
    float ytop = 0.5 - 0.42 * clamp(hi, -1.0, 1.0);
    float ybot = 0.5 - 0.42 * clamp(lo, -1.0, 1.0);
    float d = max(max(ytop - uv.y, uv.y - ybot), 0.0) * a.info.z;
    c = mix(c, vec3(0.42, 0.91, 0.83), clamp(1.5 - d, 0.0, 1.0));
    c = title_overlay2(c, vec2(0.5, 0.15), 0.24, vec3(0.55, 0.9, 0.85), vec3(1.0, 0.95, 0.8));
    color = vec4(c, 1.0);
}
