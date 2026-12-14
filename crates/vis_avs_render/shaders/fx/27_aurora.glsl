// Aurora (estilo MilkDrop): cortinas de luz que ondean con la onda y suben despacio por la
// realimentación; los agudos las hacen titilar y los graves las alargan.
void main() {
    float t = a.info.x;
    vec2 q = uv + vec2(0.0015 * sin(uv.y * 20.0 + t), 0.003 + 0.004 * a.band.x);
    vec3 c = prev_fb(q) * decay(0.9, 0.975);
    float x = uv.x + 0.06 * sin(uv.x * 6.0 + t * 0.5) + 0.04 * wave_f(uv.x);
    float base = 0.75 + 0.05 * sin(x * 9.0 + t);
    float cur = smoothstep(0.08 + 0.1 * a.band.x, 0.0, abs(uv.y - base)) * (0.4 + spec_f(fract(x)) + 0.4 * a.band.z * hash(vec2(floor(x * 80.0), floor(t * 10.0))));
    c += mix(vec3(0.1, 1.0, 0.5), vec3(0.6, 0.2, 1.0), smoothstep(0.6, 0.9, uv.y)) * cur * 0.35;
    // Cielo nocturno.
    c = max(c, vec3(0.0, 0.01, 0.03) + vec3(step(0.997, hash(floor(uv * a.info.wz * 0.5))) * 0.5 * (1.0 - uv.y)));
    color = title_fb(min(c, vec3(1.2)), vec2(0.5, 0.3), 0.14);
}
