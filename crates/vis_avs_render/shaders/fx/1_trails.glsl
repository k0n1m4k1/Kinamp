// Estelas: el «Movement» clásico del AVS. El fotograma anterior se acerca y gira un poco
// (más con los graves), se apaga y cambia de tono; encima, la onda en anillo. El título se
// estampa en el centro y la realimentación lo arrastra en estelas hacia fuera.
void main() {
    float t = a.info.x;
    vec2 asp = aspect();
    vec2 p = (uv - 0.5) * asp;
    float ang = 0.004 + 0.012 * a.band.x + 0.02 * a.band.w;
    float zoom = 0.975 - 0.03 * a.band.w;
    vec2 q = rot(p, ang) * zoom / asp + 0.5;
    vec3 c = prev(q) * decay(0.82, 0.985);
    c = mix(c, c.brg, 0.025); // deriva lenta de tono
    // Onda en anillo.
    float r = length(p);
    float th = atan(p.y, p.x);
    float x = fract(th / TAU + 0.5);
    float w = wave_f(abs(x * 2.0 - 1.0)); // simétrica: sin salto en el cierre del anillo
    float rad = 0.22 + 0.10 * w + 0.05 * a.band.x;
    float d = abs(r - rad) * a.info.z;
    vec3 col = hsv(t * 0.05 + x * 0.3, 0.85, 1.0);
    c += col * clamp(1.6 - d, 0.0, 1.0) * (0.3 + 0.5 * a.info.y);
    // Título: semilla de las estelas y, encima, nítido.
    float tt = title_at(uv, vec2(0.5, 0.5), 0.3) * a.tinfo.z;
    // Color saturado (no blanco): al realimentarse deja estelas de color, no grises.
    c = mix(c, hsv(t * 0.05 + 0.5, 0.75, 1.0), tt * 0.9);
    color = vec4(min(c, vec3(1.0)), 1.0);
}
