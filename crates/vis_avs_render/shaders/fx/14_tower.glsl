// Torre en espiral: la canica de cristal baja por la pared exterior de una torre cilíndrica
// muy ancha, saltando de peldaño en peldaño a cada tiempo (BPM), como por las teclas de un
// xilófono en un recorrido infinito. La pared llena la pantalla y la cámara baja y gira a
// velocidad constante (sin tirones); el trazado de los peldaños ondula a izquierda y derecha y
// arriba y abajo, así que es la canica la que cruza la pantalla. Cada peldaño es una «nota»
// (una banda del espectro, color fijo): su largo sigue esa banda, se ilumina al recibir la
// canica y alumbra la pared a su alrededor. La altura de cada salto depende de la nota de
// destino; al aterrizar la canica se aplasta.
const float R = 10.0;       // radio de la torre
const float DA = 0.11;      // giro medio por peldaño (rad)
const float DY = 0.5;       // bajada media por peldaño
const float BALL_R = 0.24;

float hop() {
    if (has_bpm()) {
        return a.tempo.x / (a.cfg.w > 135.0 ? 2.0 : 1.0);
    }
    return a.extra.z * 1.2;
}

float h(float n, float s) {
    return hash(vec2(n, s));
}

// Ondulación del trazado (la cámara sigue solo una parte, suave).
// Su pendiente (≤ 0,15·DA) y el azar (±0,2·DA) dejan siempre un avance ≥ 0,45·DA entre
// peldaños: ninguno queda debajo del anterior.
float sway_ang(float n) {
    return 0.27 * sin(n * 0.06);
}

// Pendiente ≤ 0,06 y azar ±0,08: la bajada entre peldaños es siempre ≥ 0,28.
float sway_y(float n) {
    return 0.4 * sin(n * 0.15 + 0.7);
}

float step_ang(float n) {
    return n * DA + sway_ang(n) + 0.2 * DA * (2.0 * h(n, 1.0) - 1.0);
}

float step_top(float n) {
    return -n * DY + sway_y(n) + 0.08 * (2.0 * h(n, 2.0) - 1.0);
}

// Nota del peldaño: posición en el espectro (0 graves … 1 agudos).
float tone(float n) {
    return 0.03 + 0.8 * fract(n * 0.618034 + 0.13);
}

vec3 tone_col(float n) {
    return hsv(tone(n) * 0.82, 0.62, 1.0);
}

// Largo del peldaño `n` (0 = aún dentro de la pared): sale poco antes de que llegue la
// canica y se recoge cuando ya queda arriba, fuera de la vista.
float step_len(float n) {
    float k = hop();
    float appear = (1.0 - smoothstep(k + 5.5, k + 7.0, n)) * smoothstep(k - 7.0, k - 5.5, n);
    return appear * (0.5 + 0.35 * h(n, 3.0) + 1.0 * spec_f(tone(n)));
}

// Brillo de la nota tocada: 1 al aterrizar, se apaga en un par de tiempos.
float glow(float n) {
    float d = hop() - n;
    return d < 0.0 ? 0.0 : exp(-d * 2.2);
}

float sd_box(vec3 p, vec3 b) {
    vec3 q = abs(p) - b;
    return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0);
}

float sd_step(vec3 p, float n) {
    float L = step_len(n);
    if (L < 0.02) {
        return 1e3;
    }
    vec2 xz = rot(p.xz, -step_ang(n));
    vec3 q = vec3(xz.x, p.y, xz.y);
    float th = 0.05 + 0.04 * h(n, 5.0);
    float w = 0.2 + 0.12 * h(n, 4.0);
    return sd_box(q - vec3(R + L * 0.5 - 0.1, step_top(n) - th, 0.0), vec3(L * 0.5 + 0.1, th, w)) - 0.02;
}

// (distancia, id: 0 torre, 1 peldaño, índice del peldaño).
vec3 scene(vec3 p) {
    float r = length(p.xz);
    float tower = r - R;
    if (tower > 2.3) {
        return vec3(tower - 2.1, 0.0, 0.0);
    }
    float best = 1e3;
    float bn = 0.0;
    float nh = floor(-p.y / DY);
    for (int i = -1; i <= 2; i++) {
        float n = nh + float(i);
        float d = sd_step(p, n);
        if (d < best) {
            best = d;
            bn = n;
        }
    }
    return best < tower ? vec3(best, 1.0, bn) : vec3(tower, 0.0, 0.0);
}

// Normal con 4 evaluaciones (tetraedro).
vec3 normal(vec3 p) {
    vec2 e = vec2(1.0, -1.0) * 0.002;
    return normalize(e.xyy * scene(p + e.xyy).x + e.yyx * scene(p + e.yyx).x + e.yxy * scene(p + e.yxy).x + e.xxx * scene(p + e.xxx).x);
}

// Aplastamiento de la canica: >0 aplastada (al aterrizar), <0 estirada (cayendo).
float squash() {
    float f = fract(hop());
    return 0.32 * exp(-f * 11.0) - 0.1 * smoothstep(0.55, 0.8, f) * (1.0 - smoothstep(0.9, 1.0, f));
}

vec3 ball_scale() {
    float q = squash();
    return vec3(1.0 + 0.45 * q, 1.0 - q, 1.0 + 0.45 * q);
}

vec3 ball_pos() {
    float k = hop();
    float n = floor(k);
    float f = fract(k);
    float r0 = R + step_len(n) * 0.62;
    float r1 = R + step_len(n + 1.0) * 0.62;
    float an = mix(step_ang(n), step_ang(n + 1.0), f);
    float rr = mix(r0, r1, f);
    // Salto: más alto cuanto más suena la nota de destino.
    float H = 0.5 + 0.35 * h(n + 1.0, 6.0) + 1.1 * spec_f(tone(n + 1.0));
    float y = mix(step_top(n), step_top(n + 1.0), f) + H * 4.0 * f * (1.0 - f);
    y += BALL_R * (1.0 - squash());
    return vec3(cos(an) * rr, y, sin(an) * rr);
}

vec3 sky(vec3 d) {
    float y = d.y;
    vec3 c = mix(vec3(0.55, 0.3, 0.35), vec3(0.04, 0.05, 0.14), smoothstep(-0.2, 0.5, y));
    return mix(c, vec3(0.02, 0.02, 0.06), smoothstep(-0.1, -0.6, y));
}

vec3 fog_col(vec3 d) {
    return sky(d) * 0.6;
}

// `steps`: pasos de la marcha (la refracción de la canica usa menos).
vec3 shade_scene(vec3 ro, vec3 rd, vec3 bp, vec3 l, int steps) {
    float t = 0.0;
    vec3 hh = vec3(1.0);
    for (int i = 0; i < steps; i++) {
        hh = scene(ro + rd * t);
        if (hh.x < 0.003 || t > 40.0) {
            break;
        }
        t += hh.x;
    }
    // Sin impacto (lejos o se acabaron los pasos): niebla del fondo.
    if (t > 40.0 || hh.x > 0.05) {
        return t > 40.0 ? sky(rd) : fog_col(rd);
    }
    vec3 p = ro + rd * t;
    vec3 n = normal(p);
    float dif = max(dot(n, l), 0.0);
    // Sombra de la canica (debajo de ella).
    vec3 db = p - bp;
    float below = -db.y;
    float sh = 1.0 - 0.6 * step(0.0, below) * smoothstep(0.5, 0.0, length(db.xz) / (0.28 + 0.12 * below));
    // Luz de la nota tocada (la última y la anterior).
    float k = hop();
    vec3 lit = vec3(0.0);
    for (int j = 0; j < 2; j++) {
        float m = floor(k) - float(j);
        float g = glow(m);
        float ang = step_ang(m);
        float rr = R + step_len(m) * 0.5;
        vec3 sp = vec3(cos(ang) * rr, step_top(m) + 0.1, sin(ang) * rr);
        vec3 d = sp - p;
        lit += tone_col(m) * g * max(dot(n, normalize(d)), 0.0) * 1.2 / (1.0 + dot(d, d) * 1.2);
    }
    vec3 c;
    if (hh.y > 0.5) {
        // Peldaño: tecla de xilófono, color fijo de su nota.
        vec3 col = tone_col(hh.z);
        float spc = pow(max(dot(reflect(-l, n), -rd), 0.0), 24.0);
        float g = glow(hh.z);
        c = col * (0.12 + 0.7 * dif) * (0.85 + 0.3 * spec_f(tone(hh.z))) + vec3(spc * 0.6) + col * g * 1.4 + lit * 0.3;
    } else {
        // Pared: sillería de piedra, luz estable.
        float ang = atan(p.z, p.x);
        vec2 uvw = vec2(ang * R * 1.4, p.y * 2.8);
        float row = floor(uvw.y);
        uvw.x += 0.5 * mod(row, 2.0);
        vec2 cell = floor(uvw);
        vec2 f = fract(uvw);
        float mortar = smoothstep(0.0, 0.05, min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y)));
        float var = hash(cell);
        vec3 stone = mix(vec3(0.26, 0.24, 0.27), vec3(0.36, 0.31, 0.28), var) * (0.92 + 0.08 * sin(uvw.x * 7.0 + var * 20.0) * sin(uvw.y * 5.0));
        stone *= 0.55 + 0.45 * mortar;
        // Algunas ventanas con luz cálida fija.
        float win = step(0.985, hash(cell + 13.0)) * (1.0 - smoothstep(0.14, 0.2, abs(f.x - 0.5))) * (1.0 - smoothstep(0.22, 0.28, abs(f.y - 0.5)));
        c = stone * (0.18 + 0.75 * dif) + vec3(1.0, 0.7, 0.35) * win * 0.45 + lit;
    }
    c *= sh;
    return mix(c, fog_col(rd), smoothstep(9.0, 24.0, t));
}

void main() {
    vec2 p = centered(uv);
    float k = hop();
    vec3 bp = ball_pos();
    // Cámara: baja y gira con el recorrido medio (y solo un 30 % de la ondulación), de cara
    // a la pared.
    float ca = k * DA + 0.3 * sway_ang(k);
    float cy = -k * DY + 0.3 * sway_y(k) + 0.4;
    vec3 ro = vec3(cos(ca) * (R + 5.5), cy + 1.9, sin(ca) * (R + 5.5));
    vec3 target = vec3(cos(ca) * R, cy + 0.5, sin(ca) * R);
    vec3 fw = normalize(target - ro);
    vec3 rt = normalize(cross(vec3(0.0, 1.0, 0.0), fw));
    vec3 up = cross(fw, rt);
    vec3 rd = normalize(fw * 1.25 + rt * p.x + up * p.y);
    vec3 l = normalize(-fw * 0.55 + up * 0.6 - rt * 0.55);
    vec3 c = shade_scene(ro, rd, bp, l, 72);
    // Canica de vidrio (elipsoide: se aplasta al aterrizar).
    vec3 s = ball_scale();
    vec3 o = (ro - bp) / s;
    vec3 d = rd / s;
    float qa = dot(d, d);
    float qb = dot(o, d);
    float disc = qb * qb - qa * (dot(o, o) - BALL_R * BALL_R);
    if (disc > 0.0) {
        float th = (-qb - sqrt(disc)) / qa;
        float ts = 0.0;
        for (int i = 0; i < 32; i++) {
            float dd = scene(ro + rd * ts).x;
            if (dd < 0.002 || ts > th) {
                break;
            }
            ts += dd * 0.9;
        }
        if (th > 0.0 && ts >= th) {
            vec3 hp = ro + rd * th;
            vec3 n = normalize((hp - bp) / (s * s));
            float fres = 0.08 + 0.92 * pow(1.0 - max(dot(-rd, n), 0.0), 4.0);
            vec3 r1 = refract(rd, n, 1.0 / 1.5);
            vec3 ex = hp + r1 * (-2.0 * dot(hp - bp, r1));
            vec3 r2 = refract(r1, normalize(bp - ex), 1.5);
            if (dot(r2, r2) < 0.5) {
                r2 = reflect(r1, normalize(bp - ex));
            }
            vec3 rfr = shade_scene(ex + r2 * 0.01, r2, vec3(1e3), l, 32);
            // Cinta de colores interior: gira con el recorrido.
            vec3 mid = ((hp + ex) * 0.5 - bp) / s;
            float sp = k * 2.4;
            vec3 ax = normalize(vec3(sin(sp), 0.6, cos(sp * 0.7)));
            float rib = smoothstep(0.04, 0.0, abs(dot(mid, ax) + 0.05 * sin(dot(mid, ax.zxy) * 22.0 + sp)));
            vec3 glass = rfr * vec3(0.85, 0.95, 1.0) + tone_col(floor(k)) * rib * (0.9 + 0.8 * glow(floor(k)));
            c = mix(glass, sky(reflect(rd, n)) + 0.15, fres);
            c += pow(max(dot(reflect(rd, n), l), 0.0), 90.0) * 1.6;
        }
    }
    c = title_overlay2(c, vec2(0.5, 0.1), 0.17, vec3(1.0, 0.85, 0.75), vec3(1.0));
    color = vec4(c, 1.0);
}
