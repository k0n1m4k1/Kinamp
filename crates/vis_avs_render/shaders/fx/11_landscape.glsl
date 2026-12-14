// Paisaje de espectro (synthwave): sol a rayas que late con los graves, montañas con la forma
// del espectro (picos detrás), osciloscopio sobre el horizonte y suelo en rejilla que avanza
// con el tempo y se ilumina con cada golpe. El título, en el cielo.
void main() {
    float t = a.info.x;
    vec2 asp = aspect();
    float hz = 0.58; // horizonte
    vec3 c;
    if (uv.y < hz) {
        // Cielo.
        float y = (hz - uv.y) / hz;
        c = mix(vec3(0.95, 0.35, 0.45), vec3(0.08, 0.02, 0.18), pow(y, 0.6));
        // Sol.
        vec2 sp = (uv - vec2(0.5, hz - 0.14)) * asp;
        float sr = 0.17 + 0.025 * a.band.x;
        float sd = length(sp);
        float stripes = step(0.0, sin((uv.y - t * 0.02) * 120.0) + (sp.y + 0.05) * 18.0);
        vec3 sun = mix(vec3(1.0, 0.85, 0.3), vec3(1.0, 0.2, 0.55), clamp(sp.y / sr + 0.5, 0.0, 1.0));
        c = mix(c, sun, smoothstep(sr, sr - 0.004, sd) * stripes);
        c += vec3(1.0, 0.4, 0.5) * 0.25 * exp(-max(sd - sr, 0.0) * 12.0) * (0.6 + 0.6 * a.band.w);
        // Montañas: picos (detrás) y espectro (delante), en espejo.
        float x = abs(uv.x - 0.5) * 2.0;
        float back = hz - 0.32 * peak_f(1.0 - x) - 0.02;
        float front = hz - 0.26 * spec_f(1.0 - x);
        if (uv.y > back) {
            c = mix(c, vec3(0.25, 0.05, 0.35), 0.85);
        }
        if (uv.y > front) {
            c = vec3(0.06, 0.0, 0.12) + vec3(0.9, 0.2, 0.9) * smoothstep(4.0 / a.info.z, 0.0, uv.y - front);
        }
        // Osciloscopio sobre el horizonte.
        float wy = hz - 0.06 - 0.05 * wave_f(uv.x);
        c += vec3(0.3, 1.0, 0.9) * clamp(1.4 - abs(uv.y - wy) * a.info.z, 0.0, 1.0) * a.info.y;
        // Título.
        c = title_overlay2(c, vec2(0.5, 0.15), 0.22, vec3(1.0, 0.75, 0.9), vec3(1.0, 0.95, 0.8));
    } else {
        // Suelo: rejilla en perspectiva.
        float y = (uv.y - hz) / (1.0 - hz);
        float z = 1.0 / (y + 0.02);
        float zz = z + a.extra.z * 3.0;
        float xx = (uv.x - 0.5) * z * 2.0;
        float lw = fwidth(zz) * 1.2;
        float lx = fwidth(xx) * 1.2;
        float gz = smoothstep(lw, 0.0, abs(fract(zz) - 0.5) - 0.5 + lw);
        float gx = smoothstep(lx, 0.0, abs(fract(xx) - 0.5) - 0.5 + lx);
        float g = max(gz, gx);
        vec3 lc = mix(vec3(0.9, 0.2, 0.9), vec3(0.2, 0.9, 1.0), spec_f(clamp(abs(uv.x - 0.5) * 2.0, 0.0, 1.0)));
        c = vec3(0.04, 0.0, 0.08) + lc * g * (0.5 + 1.2 * a.band.w) * (0.3 + 0.7 * y);
        c += vec3(0.6, 0.1, 0.5) * exp(-y * 10.0) * 0.4;
    }
    color = vec4(c, 1.0);
}
