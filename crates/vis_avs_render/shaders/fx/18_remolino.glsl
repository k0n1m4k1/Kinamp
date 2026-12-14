// Remolino (estilo MilkDrop): el fotograma anterior se acerca y gira hacia el centro
// (realimentación), con una onda circular que pinta color nuevo en cada vuelta. Los graves
// aceleran el zoom; cada golpe invierte un poco el giro.
void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    float r = length(p);
    float ang = 0.012 + 0.02 * a.band.y + 0.03 * sin(t * 0.3) - 0.025 * a.band.w;
    float zoom = 0.985 - 0.02 * a.band.x;
    vec2 q = rot(p, ang) * zoom;
    q += 0.004 * vec2(sin(p.y * 9.0 + t), cos(p.x * 9.0 - t));
    vec3 c = prev_fb(q / aspect() * vec2(1.0, -1.0) + 0.5) * decay(0.9, 0.975);
    // Onda circular.
    float th = atan(p.y, p.x);
    float w = wave_f(fract(th / TAU + 0.5));
    float rr = 0.22 + 0.08 * a.band.x + 0.07 * w;
    float line = smoothstep(0.012, 0.0, abs(r - rr));
    c += hsv(fract(t * 0.05 + th / TAU), 0.8, 1.0) * line * (0.7 + a.band.w);
    c += hsv(fract(t * 0.07 + 0.5), 0.6, 0.25) * a.band.w * smoothstep(0.1, 0.0, r);
    color = title_fb(min(c, vec3(1.2)), vec2(0.5, 0.8), 0.14);
}
