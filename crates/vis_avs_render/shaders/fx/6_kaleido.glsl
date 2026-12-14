// Caleidoscopio: el fotograma anterior plegado en 6 espejos y girando; se le inyectan la
// onda, puntos del espectro y el título, que se multiplica en los espejos.
void main() {
    float t = a.info.x;
    vec2 asp = aspect();
    vec2 p = (uv - 0.5) * asp;
    float r = length(p);
    float th = atan(p.y, p.x) + t * 0.1;
    float seg = TAU / 6.0;
    th = mod(th, seg);
    th = abs(th - seg * 0.5);
    vec2 k = vec2(cos(th), sin(th)) * r * (0.97 - 0.02 * a.band.w);
    vec3 c = prev(k / asp + 0.5) * decay(0.82, 0.985);
    // Fuente: onda horizontal en el plegado.
    float w = wave_f(fract(k.x * 1.5 + 0.5));
    float d = abs(k.y - 0.08 - 0.06 * w) * a.info.z;
    c += hsv(t * 0.07 + r, 0.8, 1.0) * clamp(1.4 - d, 0.0, 1.0) * 0.8 * (0.3 + 0.7 * a.info.y);
    // Puntos del espectro sobre el radio.
    float sp = spec_f(r * 2.0);
    c += hsv(0.6 + r, 0.6, 1.0) * smoothstep(0.012, 0.0, abs(k.y - 0.02)) * sp * 0.5;
    // Título dentro del plegado (se repite en los espejos) y legible abajo.
    float tk = title_at(k / asp * 1.4 + vec2(0.5, 0.42), vec2(0.5, 0.5), 0.18) * a.tinfo.z;
    c = max(c, hsv(t * 0.05 + 0.3, 0.4, 1.0) * tk * 0.7);
    c = title_overlay(min(c, vec3(1.0)), vec2(0.5, 0.86), 0.17, vec3(1.0));
    color = vec4(c, 1.0);
}
