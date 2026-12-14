// Espiral hipnótica: brazos que giran con la fase musical (tempo o graves), se ensanchan con
// el espectro según la distancia al centro y destellan con cada golpe. La onda dibuja un
// anillo que respira con los graves.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    float r = length(p);
    float th = atan(p.y, p.x);
    float arms = 4.0;
    float tw = 9.0 + 3.0 * sin(t * 0.13);
    float v = sin(arms * th + log(r + 0.02) * tw - a.extra.z * 4.0);
    float sp = spec_f(clamp(r * 1.4, 0.0, 1.0));
    float band = smoothstep(0.2 - 0.6 * sp, 0.6, v);
    vec3 c = hsv(r * 0.6 - t * 0.05 + 0.2 * a.band.z, 0.8, band * (0.3 + 0.8 * sp)) ;
    c += hsv(r * 0.6 - t * 0.05 + 0.5, 0.6, 1.0) * (1.0 - band) * 0.08;
    // Golpe: onda luminosa que sale del centro.
    float ring = (1.0 - a.band.w) * 0.8;
    c += vec3(1.0, 0.9, 0.8) * smoothstep(0.025, 0.0, abs(r - ring)) * a.band.w * 0.8;
    // Osciloscopio en anillo.
    float w = wave_f(fract(th / TAU + 0.5));
    float rad = 0.12 + 0.05 * a.band.x + 0.06 * w;
    c += hsv(t * 0.1, 0.3, 1.0) * clamp(1.6 - abs(r - rad) * a.info.z, 0.0, 1.0);
    c *= smoothstep(0.0, 0.05, r) * 0.7 + 0.3;
    c = title_overlay(c, vec2(0.5, 0.85), 0.2, vec3(1.0, 0.95, 0.85));
    color = vec4(c, 1.0);
}
