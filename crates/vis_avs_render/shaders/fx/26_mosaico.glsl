// Mosaico de ecos (estilo MilkDrop): la pantalla se pliega en un mosaico de espejos que
// gira; el espectro dibuja barras en una celda y el plegado las multiplica.
void main() {
    float t = a.info.x;
    vec2 p = rot(centered(uv), t * 0.05);
    float k = 3.0 + floor(2.0 * a.band.x + 0.5);
    vec2 cell = abs(fract(p * k * 0.5 + 0.5) - 0.5) * 2.0;
    vec3 c = prev_fb(uv + (cell - 0.5) * 0.004) * decay(0.85, 0.95);
    float s = spec_f(cell.x);
    float bar = step(cell.y, s * 0.9) * smoothstep(0.0, 0.05, s * 0.9 - cell.y + 0.05);
    c = max(c, hsv(fract(cell.x * 0.4 + t * 0.05), 0.7, 0.9) * bar * 0.8);
    color = title_fb(c, vec2(0.5, 0.5), 0.16);
}
