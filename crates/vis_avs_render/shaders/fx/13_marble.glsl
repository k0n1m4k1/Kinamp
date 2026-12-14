// Canica de cristal: una canica de vidrio salta de cubo en cubo, un salto por tiempo (con el
// BPM; sin él, con la fase de los graves). Los cubos son el espectro: cada columna es una
// banda (graves a la izquierda) y su altura sigue el nivel; las filas del fondo muestran las
// marcas de pico. El cubo donde aterriza destella. Dentro de la canica, una cinta de color que
// gira; el vidrio refleja el cielo y refracta la escena. La onda corre por el suelo.
const float N = 4.0; // cubos de -N a N en cada eje (9×9)

float hop() {
    if (has_bpm()) {
        return a.tempo.x / (a.cfg.w > 135.0 ? 2.0 : 1.0);
    }
    return a.extra.z * 1.2;
}

// Altura del cubo de la celda `c`.
float cube_h(vec2 c) {
    float x = (c.x + N) / (2.0 * N);
    float back = clamp((c.y + N) / (2.0 * N), 0.0, 1.0);
    float lv = mix(spec_f(x), peak_f(x), back * 0.8);
    return 0.25 + 2.2 * lv;
}

// Celda del salto `n`: un paseo al azar por las 5×5 centrales.
vec2 cell_of(float n) {
    return floor(vec2(hash(vec2(n, 2.3)), hash(vec2(n, 5.9))) * 5.0) - 2.0;
}

const float BALL_R = 0.32;

vec3 ball_pos() {
    float k = hop();
    float n = floor(k);
    float f = fract(k);
    vec2 c0 = cell_of(n);
    vec2 c1 = cell_of(n + 1.0);
    float y0 = cube_h(c0) + BALL_R;
    float y1 = cube_h(c1) + BALL_R;
    float jump = 1.1 + 0.9 * a.band.x;
    // Parábola, con un poco de aplastamiento en el aterrizaje.
    float y = mix(y0, y1, f) + jump * 4.0 * f * (1.0 - f);
    vec2 xz = mix(c0, c1, smoothstep(0.0, 1.0, f));
    return vec3(xz.x, y, xz.y);
}

float sd_box(vec3 p, vec3 b) {
    vec3 q = abs(p) - b;
    return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0);
}

// Escena sin la canica: cubos y suelo. Devuelve (distancia, id: 0 suelo, 1 cubo).
vec2 scene(vec3 p) {
    vec2 c = clamp(floor(p.xz + 0.5), -N, N);
    float h = cube_h(c);
    float d = sd_box(p - vec3(c.x, h * 0.5, c.y), vec3(0.4, h * 0.5, 0.4)) - 0.03;
    float fl = p.y;
    return d < fl ? vec2(d, 1.0) : vec2(fl, 0.0);
}

vec3 normal(vec3 p) {
    vec2 e = vec2(0.002, 0.0);
    return normalize(vec3(scene(p + e.xyy).x - scene(p - e.xyy).x, scene(p + e.yxy).x - scene(p - e.yxy).x, scene(p + e.yyx).x - scene(p - e.yyx).x));
}

vec3 sky(vec3 d) {
    float t = a.info.x;
    vec3 c = mix(vec3(0.02, 0.02, 0.06), vec3(0.15, 0.1, 0.3), clamp(d.y * 0.5 + 0.5, 0.0, 1.0));
    c += hsv(t * 0.02, 0.5, 1.0) * pow(max(dot(d, normalize(vec3(0.4, 0.6, -0.5))), 0.0), 30.0) * 1.5;
    return c;
}

// Traza la escena (sin canica) y devuelve su color.
vec3 shade_scene(vec3 ro, vec3 rd, vec3 bp) {
    float t = 0.0;
    vec2 h = vec2(1.0, 0.0);
    for (int i = 0; i < 90; i++) {
        h = scene(ro + rd * t);
        if (h.x < 0.002 || t > 40.0) {
            break;
        }
        t += min(h.x, 0.45);
    }
    if (t > 40.0) {
        return sky(rd);
    }
    vec3 p = ro + rd * t;
    vec3 n = normal(p);
    vec3 l = normalize(vec3(0.4, 0.8, -0.3));
    float dif = max(dot(n, l), 0.0) * 0.6 + 0.25;
    // Sombra suave de la canica: oscurece lo que tiene debajo.
    float sh = 1.0 - 0.7 * smoothstep(0.9, 0.0, length(p.xz - bp.xz) / (0.4 + 0.15 * (bp.y - p.y)));
    vec3 c;
    if (h.y > 0.5) {
        vec2 cell = clamp(floor(p.xz + 0.5), -N, N);
        float x = (cell.x + N) / (2.0 * N);
        vec3 col = hsv(0.62 - x * 0.7 + a.info.x * 0.01, 0.7, 1.0);
        float top = smoothstep(0.7, 0.95, n.y);
        // Arista superior luminosa y destello del cubo del aterrizaje.
        float k = hop();
        float land = (cell == cell_of(floor(k)) ? 1.0 : 0.0) * exp(-fract(k) * 4.0);
        float edge = smoothstep(0.06, 0.0, cube_h(cell) - p.y) * (1.0 - top);
        c = col * 0.18 * dif + col * (top * (0.25 + 0.6 * a.band.w) + edge * 0.9 + land * 1.5);
    } else {
        // Suelo oscuro con la onda corriendo y reflejo tenue.
        float w = wave_f(fract(p.x * 0.06 + 0.5));
        float line = smoothstep(0.06, 0.0, abs(p.z - 5.2 - w * 1.2));
        vec2 g = abs(fract(p.xz) - 0.5);
        c = vec3(0.02, 0.02, 0.04) * dif + vec3(0.3, 0.9, 1.0) * line * a.info.y + vec3(0.05, 0.03, 0.1) * smoothstep(0.47, 0.5, max(g.x, g.y));
    }
    c *= sh;
    return mix(c, sky(rd), smoothstep(14.0, 30.0, t));
}

void main() {
    float t = a.info.x;
    vec2 p = centered(uv);
    vec3 bp = ball_pos();
    // Cámara en órbita lenta; mira entre el centro y la canica.
    float ang = t * 0.08 + 0.6;
    vec3 target = mix(vec3(0.0, 0.8, 0.0), bp, 0.45);
    vec3 ro = vec3(sin(ang) * 9.5, 5.5 + 0.6 * sin(t * 0.11), cos(ang) * 9.5);
    vec3 fw = normalize(target - ro);
    vec3 rt = normalize(cross(vec3(0.0, 1.0, 0.0), fw));
    vec3 up = cross(fw, rt);
    vec3 rd = normalize(fw * 1.6 + rt * p.x + up * p.y);
    vec3 c = shade_scene(ro, rd, bp);
    // Canica: esfera analítica.
    vec3 oc = ro - bp;
    float b = dot(oc, rd);
    float disc = b * b - dot(oc, oc) + BALL_R * BALL_R;
    if (disc > 0.0) {
        float th = -b - sqrt(disc);
        float ts = 0.0;
        // ¿Hay algo de la escena delante? (marcha corta hasta la canica)
        for (int i = 0; i < 40; i++) {
            float d = scene(ro + rd * ts).x;
            if (d < 0.002 || ts > th) {
                break;
            }
            ts += min(d, 0.45);
        }
        if (th > 0.0 && ts >= th) {
            vec3 hp = ro + rd * th;
            vec3 n = normalize(hp - bp);
            float fres = 0.08 + 0.92 * pow(1.0 - max(dot(-rd, n), 0.0), 4.0);
            vec3 rfl = sky(reflect(rd, n));
            // Refracción: atraviesa la esfera y sigue por la escena.
            vec3 r1 = refract(rd, n, 1.0 / 1.5);
            float tin = -2.0 * dot(hp - bp, r1);
            vec3 ex = hp + r1 * tin;
            vec3 n2 = normalize(bp - ex);
            vec3 r2 = refract(r1, n2, 1.5);
            if (dot(r2, r2) < 0.5) {
                r2 = reflect(r1, n2);
            }
            vec3 rfr = shade_scene(ex + r2 * 0.01, r2, vec3(1e3));
            // Cinta interior de la canica: gira con la fase y brilla con el golpe.
            vec3 mid = (hp + ex) * 0.5 - bp;
            vec3 ax = normalize(vec3(sin(a.extra.z), 0.6, cos(a.extra.z * 0.7)));
            float rib = smoothstep(0.05, 0.0, abs(dot(mid, ax) + 0.08 * sin(dot(mid, ax.zxy) * 18.0 + a.extra.z * 3.0)));
            vec3 ribc = hsv(t * 0.05 + dot(mid, ax.yzx) * 2.0, 0.85, 1.0) * rib * (0.8 + 1.2 * a.band.w);
            vec3 glass = rfr * vec3(0.85, 0.95, 1.0) + ribc;
            c = mix(glass, rfl, fres);
            // Brillo especular.
            c += vec3(1.0) * pow(max(dot(reflect(rd, n), normalize(vec3(0.4, 0.6, -0.5))), 0.0), 120.0) * 1.5;
        }
    }
    c = title_overlay2(c, vec2(0.5, 0.12), 0.2, vec3(0.75, 0.85, 1.0), vec3(1.0));
    color = vec4(c, 1.0);
}
