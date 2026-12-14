// Fondo marino: rayos de luz desde la superficie, arrecife lejano, arena con cáusticas, rocas,
// corales cerebro, anémonas cuyos tentáculos ondean, bosque de kelp con hojas y hierba marina,
// todo mecido por la corriente, que es la música. Fauna: tres bancos de peces (cirujanos
// amarillos, sardinas plateadas, payasos) que nadan por trayectorias curvas, cada pez siguiendo
// la estela del primero y girando en las curvas; medusas, una tortuga que rema al compás,
// burbujas (su tamaño sigue el espectro) y nieve marina.
// Ritmo, a cada tiempo y sin sacudidas (pulsos que suben y bajan suaves): la corriente da un
// empujón, los bancos aceleran y menean la cola, las anémonas se contraen y sueltan una
// bocanada de burbujas, las medusas laten y la luz y las cáusticas respiran.

float fill(float d, float px) {
    return 1.0 - smoothstep(-px, px, d);
}

float sd_ell(vec2 p, vec2 c, float an, vec2 r) {
    vec2 v = rot(p - c, -an);
    return (length(v / r) - 1.0) * min(r.x, r.y);
}

float seg(vec2 p, vec2 a0, vec2 b0) {
    vec2 pa = p - a0;
    vec2 ba = b0 - a0;
    float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

// Tiempos transcurridos (con BPM) o la fase musical (sin él).
float beat_t() {
    return has_bpm() ? a.tempo.x : a.extra.z;
}

// Avanza 1 por tiempo: deprisa al empezar el tiempo y quieto al final (empujón suave).
float beat_steps() {
    float b = beat_t();
    return floor(b) + smoothstep(0.0, 0.55, fract(b));
}

// Pulso en cada tiempo: sube en 0,08 tiempos y se apaga despacio.
float beat_env() {
    float f = fract(beat_t());
    return smoothstep(0.0, 0.08, f) * exp(-f * 3.5);
}

// Fase de la corriente: la música, con un empujón a cada tiempo.
float cur() {
    return a.extra.z * 0.5 + 0.35 * beat_steps();
}

// Avance de los bancos: fase musical más un acelerón suave a cada tiempo.
float school_s() {
    return a.extra.z * 0.1 + 0.12 * beat_steps();
}

vec2 school_path(float s, float k, float w) {
    return vec2(w * (0.5 + 0.42 * sin(s * 0.7 + k * 2.0)), 0.56 + 0.17 * sin(s * 1.3 + k * 1.1) + 0.05 * sin(s * 2.9 + k));
}

float floor_y(float x) {
    return 0.13 + 0.02 * sin(x * 4.0) + 0.01 * sin(x * 13.0);
}

// Pez en coordenadas locales (x hacia delante, tamaño ≈ 0,07 × sc). Devuelve (distancia,
// distancia al ojo).
vec2 fish(vec2 l, float sc, float t, float ph) {
    l /= sc;
    // Ondulación del cuerpo, mayor hacia la cola.
    float tailw = 1.0 - smoothstep(-0.03, 0.01, l.x);
    l.y += sin(l.x * 70.0 - t * 9.0 - 9.0 * beat_steps() + ph) * 0.003 * tailw;
    float body = sd_ell(l, vec2(0.0), 0.0, vec2(0.032, 0.013 - 0.002 * tailw));
    vec2 tq = l - vec2(-0.03, 0.0);
    float tail = max(abs(tq.y) - (-tq.x) * 0.95 - 0.001, max(tq.x - 0.004, -0.016 - tq.x));
    vec2 dq = l - vec2(-0.004, 0.01);
    float dorsal = max(abs(dq.x) * 0.9 + dq.y - 0.006, -dq.y);
    vec2 vq = l - vec2(-0.006, -0.01);
    float ventral = max(abs(vq.x) * 1.2 - vq.y - 0.004, vq.y);
    float d = min(min(body, tail), min(dorsal, ventral));
    float eye = length(l - vec2(0.019, 0.003)) - 0.0028;
    return vec2(d, eye) * sc;
}

void main() {
    float t = a.info.x;
    vec2 asp = aspect();
    float W = asp.x;
    vec2 P = vec2(uv.x * W, 1.0 - uv.y); // y hacia arriba
    float px = 1.5 / a.info.z;
    float ph = cur();
    float flow = 0.7 + 0.5 * spec_f(0.04) + 0.3 * spec_f(0.25);
    // Agua: más clara arriba.
    vec3 c = mix(vec3(0.0, 0.07, 0.15), vec3(0.06, 0.4, 0.5), pow(P.y, 1.3));
    // Rayos de luz desde la superficie, lentos.
    float sh = 0.0;
    for (int i = 0; i < 4; i++) {
        float fi = float(i);
        float x = uv.x + uv.y * 0.25 + sin(t * 0.15 + fi * 1.7) * 0.05;
        sh += pow(max(sin(x * (9.0 + fi * 4.0) + fi * 2.0 + t * 0.08), 0.0), 12.0);
    }
    float env = beat_env();
    c += vec3(0.5, 0.8, 0.8) * sh * P.y * 0.13 * (0.75 + 0.35 * spec_f(0.4) + 0.6 * env);
    // Arrecife lejano, velado.
    float reef = floor_y(P.x) + 0.1 + 0.05 * sin(P.x * 5.0 + 1.0) + 0.025 * sin(P.x * 17.0) + 0.012 * sin(P.x * 41.0);
    c = mix(c, vec3(0.04, 0.2, 0.27), fill(P.y - reef, px) * 0.75);
    // Arena con cáusticas.
    float fy = floor_y(P.x);
    if (P.y < fy) {
        vec2 cp = P * 14.0;
        float caus = pow(abs(sin(cp.x + sin(cp.y * 1.4 + t * 0.9)) * sin(cp.y + sin(cp.x * 1.2 - t * 0.7))), 2.0);
        c = mix(vec3(0.58, 0.52, 0.36), vec3(0.3, 0.27, 0.2), (fy - P.y) * 5.0) * (0.65 + 0.5 * caus * (1.0 + 0.7 * env));
    }
    // Rocas.
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        vec2 rc = vec2(W * (0.12 + 0.37 * fi + 0.06 * hash(vec2(fi, 4.0))), floor_y(W * (0.12 + 0.37 * fi)) - 0.01);
        vec2 rr = vec2(0.09 + 0.04 * hash(vec2(fi, 5.0)), 0.05 + 0.02 * fi);
        float an = atan(P.y - rc.y, P.x - rc.x);
        float d = sd_ell(P, rc, 0.0, rr) + 0.006 * sin(an * 7.0 + fi) + 0.003 * sin(an * 17.0);
        vec3 rock = mix(vec3(0.2, 0.21, 0.23), vec3(0.42, 0.4, 0.36), clamp((P.y - rc.y) / rr.y, 0.0, 1.0));
        rock *= 0.85 + 0.15 * sin(P.x * 90.0 + sin(P.y * 70.0) * 2.0) * sin(P.y * 60.0 + fi);
        rock = mix(rock, vec3(0.2, 0.35, 0.18), smoothstep(0.6, 1.0, (P.y - rc.y) / rr.y) * 0.5);
        c = mix(c, rock, fill(d, px));
    }
    // Corales cerebro.
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        vec2 cc = vec2(W * (0.3 + 0.27 * fi), floor_y(W * (0.3 + 0.27 * fi)) - 0.005);
        float d = sd_ell(P, cc, 0.0, vec2(0.05, 0.04 - 0.006 * fi));
        if (d < px && P.y > cc.y - 0.01) {
            vec2 g = (P - cc) * 120.0;
            float groove = abs(sin(g.x + sin(g.y * 0.8) * 2.0 + sin(g.x * 0.3) * 1.5));
            vec3 col = hsv(0.05 + 0.08 * fi, 0.55, 0.85) * (0.6 + 0.4 * groove) * (0.6 + 0.5 * (P.y - cc.y) / 0.04);
            c = mix(c, col, fill(max(d, cc.y - 0.002 - P.y), px));
        }
    }
    // Anémonas: tentáculos que ondean con la corriente; las puntas brillan con su banda.
    for (int i = 0; i < 4; i++) {
        float fi = float(i);
        vec2 base = vec2(W * (0.08 + 0.27 * fi + 0.05 * hash(vec2(fi, 8.0))), 0.0);
        base.y = floor_y(base.x) + 0.012;
        if (length(P - base) > 0.12) {
            continue;
        }
        vec3 col = hsv(0.8 + 0.12 * fi, 0.55, 0.95);
        float lv = spec_f(0.1 + 0.2 * fi);
        float dmin = 1e3;
        float tip = 1e3;
        for (int j = 0; j < 11; j++) {
            float fj = float(j);
            float an = (-1.15 + 2.3 * fj / 10.0) * (1.0 - 0.3 * env) + 0.3 * flow * sin(ph * 0.9 + fj * 0.55 + fi * 2.0);
            float L = (0.055 + 0.015 * hash(vec2(fi, fj))) * (1.0 - 0.3 * env);
            vec2 m = base + rot(vec2(0.0, L * 0.5), an * 0.7);
            vec2 e = base + rot(vec2(0.0, L), an);
            float d = min(seg(P, base, m), seg(P, m, e)) - 0.0045 * (1.0 - 0.5 * clamp(length(P - base) / L, 0.0, 1.0));
            dmin = min(dmin, d);
            tip = min(tip, length(P - e) - 0.005);
        }
        c = mix(c, col * 0.8, fill(dmin, px));
        c = mix(c, mix(col, vec3(1.0), 0.5), fill(tip, px));
        c += col * exp(-max(tip, 0.0) * 200.0) * 0.25 * (0.4 + lv + env);
        c = mix(c, col * 0.45, fill(sd_ell(P, base - vec2(0.0, 0.004), 0.0, vec2(0.022, 0.014)), px));
    }
    // Bocanadas de burbujas: cada anémona suelta tres a cada tiempo; suben y se desvanecen.
    {
        float bt = beat_t();
        for (int i = 0; i < 4; i++) {
            float fi = float(i);
            float bx = W * (0.08 + 0.27 * fi + 0.05 * hash(vec2(fi, 8.0)));
            float by = floor_y(bx) + 0.05;
            if (abs(P.x - bx) > 0.08 || P.y < by - 0.02) {
                continue;
            }
            for (int k = 0; k < 6; k++) {
                float b = floor(bt) - float(k);
                float age = bt - b;
                for (int j = 0; j < 3; j++) {
                    float fj = float(j);
                    float hj = hash(vec2(b * 3.0 + fj, fi + 11.0));
                    vec2 q = vec2(bx + (hj - 0.5) * 0.03 + 0.006 * sin(age * 3.0 + fj * 2.0), by + age * (0.05 + 0.02 * hj) + 0.012 * fj);
                    float r = (0.003 + 0.003 * hj) * (1.0 + 0.15 * age);
                    float d = length(P - q);
                    float fade = 1.0 - age / 6.0;
                    float ring = (1.0 - smoothstep(r * 0.65, r, d)) - (1.0 - smoothstep(r * 0.35, r * 0.65, d)) * 0.7;
                    c += vec3(0.75, 0.92, 1.0) * ring * 0.6 * fade;
                }
            }
        }
    }
    // Kelp: tallos con hojas alternas que se mecen con la corriente (la ola recorre el tallo).
    for (int i = 0; i < 9; i++) {
        float fi = float(i);
        float x0 = W * ((fi + 0.5) / 9.0 + (hash(vec2(fi, 1.0)) - 0.5) * 0.06);
        float y0 = floor_y(x0);
        float h = 0.45 + 0.25 * hash(vec2(fi, 2.0));
        float y = P.y - y0;
        if (y < 0.0 || y > h + 0.04 || abs(P.x - x0) > 0.16) {
            continue;
        }
        float k = clamp(y / h, 0.0, 1.0);
        float A = 0.045 * flow;
        float sway = A * pow(k, 1.4) * sin(ph * 0.7 - x0 * 1.5 + k * 1.8) + 0.012 * k * sin(t * 0.9 + fi);
        float sx = x0 + sway;
        vec3 kc = mix(vec3(0.2, 0.3, 0.08), vec3(0.45, 0.55, 0.15), k + 0.2 * hash(vec2(fi, 3.0)));
        float d = abs(P.x - sx) - 0.004 * (1.0 - 0.5 * k);
        if (y > h) {
            d = 1e3;
        }
        // Hojas: la más cercana y sus vecinas.
        float jn = floor(y / 0.045);
        float dl = 1e3;
        for (int jj = -1; jj <= 1; jj++) {
            float j = jn + float(jj);
            float by = j * 0.045 + 0.02;
            if (by < 0.03 || by > h) {
                continue;
            }
            float kb = by / h;
            vec2 bb = vec2(x0 + A * pow(kb, 1.4) * sin(ph * 0.7 - x0 * 1.5 + kb * 1.8) + 0.012 * kb * sin(t * 0.9 + fi), y0 + by);
            float side = mod(j, 2.0) < 1.0 ? 1.0 : -1.0;
            float an = side * (1.0 - 0.45 * kb) + 0.18 * sin(t * 1.6 + j + fi) - A * 6.0 * cos(ph * 0.7 - x0 * 1.5 + kb * 1.8) * 0.3;
            vec2 dir = rot(vec2(0.0, 1.0), -an);
            dl = min(dl, sd_ell(P, bb + dir * 0.03, atan(dir.y, dir.x), vec2(0.032, 0.009)));
        }
        c = mix(c, kc * 0.8, fill(d, px));
        c = mix(c, kc * (0.8 + 0.4 * spec_f(0.15 + fi * 0.05)), fill(dl, px) * 0.95);
    }
    // Bancos de peces: cada pez sigue la trayectoria del banco algo por detrás del primero,
    // así el banco entero gira en las curvas.
    float S = school_s();
    for (int s = 0; s < 3; s++) {
        float fs = float(s);
        float sc = s == 1 ? 0.6 : (s == 0 ? 1.0 : 0.8);
        vec2 lead = school_path(S, fs, W);
        if (abs(P.x - lead.x) > 0.9 || abs(P.y - lead.y) > 0.45) {
            continue;
        }
        for (int f = 0; f < 10; f++) {
            float ff = float(f);
            float lag = 1.1 * hash(vec2(ff, fs + 1.0)) * (s == 1 ? 1.3 : 1.0);
            float ss = S - lag;
            vec2 pos = school_path(ss, fs, W);
            vec2 vel = school_path(ss + 0.02, fs, W) - school_path(ss - 0.02, fs, W);
            vec2 fw = normalize(vel + vec2(1e-5, 0.0));
            vec2 nm = vec2(-fw.y, fw.x);
            pos += nm * (hash(vec2(fs, ff + 4.0)) - 0.5) * 0.2 * sc + 0.006 * vec2(sin(t * 1.3 + ff), cos(t * 1.1 + ff * 1.7));
            vec2 d0 = P - pos;
            if (dot(d0, d0) > 0.0049 * sc * sc * 4.0) {
                continue;
            }
            vec2 l = vec2(dot(d0, fw), dot(d0, nm));
            // Si nada hacia la izquierda, que no quede boca abajo.
            if (fw.x < 0.0) {
                l.y = -l.y;
            }
            vec2 fd = fish(l, sc, t, ff * 1.7);
            float ly = l.y / sc;
            vec3 col;
            if (s == 0) {
                col = mix(vec3(1.0, 0.85, 0.1), vec3(0.95, 0.6, 0.05), smoothstep(-0.01, 0.01, -ly));
            } else if (s == 1) {
                col = mix(vec3(0.85, 0.9, 0.95), vec3(0.25, 0.4, 0.6), smoothstep(-0.004, 0.008, ly));
            } else {
                float lx = l.x / sc;
                float stripe = smoothstep(0.003, 0.0015, abs(abs(lx - 0.004) - 0.013) - 0.002) + smoothstep(0.0025, 0.001, abs(lx - 0.004) - 0.002);
                col = mix(vec3(1.0, 0.45, 0.1), vec3(1.0), clamp(stripe, 0.0, 1.0));
            }
            col *= 0.65 + 0.45 * P.y;
            c = mix(c, col, fill(fd.x, px));
            c = mix(c, vec3(0.02), fill(fd.y, px * 0.7));
        }
    }
    // Tortuga: cruza despacio y rema al compás.
    {
        float st = a.extra.z * 0.03 + t * 0.012;
        float u = fract(st * 0.25 + 0.35);
        vec2 pos = vec2(W * (1.2 - u * 1.4), 0.42 + 0.08 * sin(st * 2.0));
        vec2 vel = vec2(-W * 1.4 * 0.25, 0.16 * cos(st * 2.0));
        vec2 fw = normalize(vel);
        vec2 nm = vec2(-fw.y, fw.x);
        vec2 d0 = P - pos;
        if (dot(d0, d0) < 0.03) {
            vec2 l = vec2(dot(d0, fw), -dot(d0, nm));
            float pp = has_bpm() ? a.tempo.x * PI * 0.5 : t * 2.0;
            float paddle = sin(pp);
            float shell = max(sd_ell(l, vec2(0.0, 0.006), 0.0, vec2(0.07, 0.035)), -(l.y + 0.012));
            float belly = sd_ell(l, vec2(0.0, -0.012), 0.0, vec2(0.066, 0.011));
            float head = sd_ell(l, vec2(0.083, -0.002), 0.15, vec2(0.024, 0.013));
            vec2 fv = rot(vec2(-0.55, -0.83), 0.75 * paddle);
            float ff = sd_ell(l, vec2(0.035, -0.01) + fv * 0.035, atan(fv.y, fv.x), vec2(0.042, 0.011));
            vec2 rv = rot(vec2(-0.85, -0.5), -0.4 * paddle);
            float rf = sd_ell(l, vec2(-0.058, -0.012) + rv * 0.018, atan(rv.y, rv.x), vec2(0.022, 0.008));
            vec3 skin = vec3(0.42, 0.5, 0.35);
            c = mix(c, skin * 0.8, fill(min(ff, rf), px));
            c = mix(c, skin, fill(head, px));
            c = mix(c, vec3(0.75, 0.68, 0.45), fill(belly, px));
            vec2 hx = l * 70.0;
            float plates = abs(sin(hx.x + 0.5 * sin(hx.y))) * abs(sin(hx.y * 1.2 + 0.4 * sin(hx.x)));
            vec3 shc = mix(vec3(0.25, 0.2, 0.1), vec3(0.5, 0.4, 0.2), plates) * (0.7 + 0.5 * clamp(l.y / 0.04, 0.0, 1.0));
            c = mix(c, shc, fill(shell, px));
            c = mix(c, vec3(0.02), fill(length(l - vec2(0.093, 0.002)) - 0.0025, px * 0.7));
        }
    }
    // Medusas: se contraen al tempo (suave) y suben a impulsos; tentáculos que ondulan.
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        float f = fract(beat_t() + fi * 0.3);
        float contr = smoothstep(0.0, 0.18, f) * (1.0 - smoothstep(0.18, 0.85, f));
        float n = floor(beat_t() + fi * 0.3);
        float rise = (n + smoothstep(0.05, 0.6, f)) * 0.012;
        float y = fract(rise * 0.5 + 0.37 * fi + 0.1) * 1.3 - 0.15;
        vec2 pos = vec2(W * (0.2 + 0.3 * fi) + 0.05 * sin(t * 0.2 + fi * 2.0), y);
        vec2 l = P - pos;
        if (abs(l.x) > 0.07 || l.y < -0.17 || l.y > 0.06) {
            continue;
        }
        vec3 col = hsv(0.85 + 0.08 * fi, 0.45, 1.0);
        vec2 br = vec2(0.035 * (1.0 - 0.18 * contr), 0.03 * (1.0 + 0.12 * contr));
        float bell = max(sd_ell(l, vec2(0.0), 0.0, br), -l.y - 0.003 * sin(l.x * 140.0) - 0.002);
        float tent = 1e3;
        for (int j = 0; j < 5; j++) {
            float fj = float(j);
            float xo = (fj - 2.0) * 0.011 * (1.0 - 0.25 * contr) + 0.008 * sin(l.y * 40.0 + t * 2.0 + fj) * (-l.y / 0.15);
            if (l.y < 0.0 && l.y > -0.14 + 0.02 * contr) {
                tent = min(tent, abs(l.x - xo) - 0.0012);
            }
        }
        float fade = clamp(1.0 + l.y / 0.14, 0.0, 1.0);
        c = mix(c, col, fill(tent, px) * 0.5 * fade);
        float inner = clamp(1.0 - length(l / br), 0.0, 1.0);
        c = mix(c, col * (0.7 + 0.5 * inner), fill(bell, px) * 0.7);
        c += col * exp(-max(bell, 0.0) * 60.0) * 0.12;
    }
    // Burbujas: suben de las anémonas y de la arena; su tamaño sigue el espectro.
    for (int i = 0; i < 24; i++) {
        float fi = float(i);
        float sp = 0.07 + 0.08 * hash(vec2(fi, 9.0));
        float y = fract(t * sp + hash(vec2(fi, 7.0))) * 1.05;
        float x = W * hash(vec2(fi, 5.0)) + 0.012 * sin(t * 3.0 + fi) + 0.02 * y * sin(ph * 0.7);
        float r = (0.004 + 0.006 * hash(vec2(fi, 6.0))) * (1.0 + 1.0 * spec_f(hash(vec2(fi, 8.0))));
        vec2 bq = P - vec2(x, y);
        float d = length(bq);
        float ring = (1.0 - smoothstep(r * 0.7, r, d)) - (1.0 - smoothstep(r * 0.4, r * 0.7, d)) * 0.7;
        c += vec3(0.7, 0.9, 1.0) * ring * 0.55 + vec3(1.0) * (1.0 - smoothstep(0.0, r * 0.35, length(bq - vec2(-r * 0.35, r * 0.35)))) * 0.5;
    }
    // Hierba marina delante, mecida por la corriente.
    float gx = P.x * 120.0;
    float gh = 0.035 + 0.025 * abs(sin(gx * 0.5)) * (0.5 + 0.5 * sin(gx * 0.13));
    float gb = 0.01 * flow * sin(ph * 0.7 - P.x * 1.5);
    float blade = abs(fract(P.x * 120.0 + gb * 60.0 * clamp(P.y / 0.06, 0.0, 1.0)) - 0.5);
    float gm = step(P.y, gh + 0.01 * sin(gx)) * step(blade, 0.3 - P.y * 4.0);
    c = mix(c, vec3(0.15, 0.35, 0.12) * (0.6 + 6.0 * P.y), gm * 0.9);
    // Nieve marina.
    vec2 sg = P * vec2(50.0, 30.0) + vec2(sin(ph * 0.3) * 2.0, t * 0.4);
    vec2 sc2 = floor(sg);
    vec2 sf = fract(sg) - 0.5 - (vec2(hash(sc2), hash(sc2 + 1.7)) - 0.5) * 0.6;
    c += vec3(0.7, 0.85, 0.9) * (1.0 - smoothstep(0.0, 0.07, length(sf))) * step(0.9, hash(sc2 + 3.3)) * 0.35;
    // Título, ondulando como bajo el agua.
    vec2 wob = vec2(sin(uv.y * 30.0 + t * 2.0), cos(uv.x * 25.0 + t * 1.7)) * 0.002;
    vec2 tv = title_at2(uv + wob, vec2(0.5, 0.12), 0.18) * a.tinfo.z;
    c = mix(c, c * 0.3, max(tv.x, tv.y) * 0.4);
    c = mix(c, vec3(0.7, 0.95, 1.0), tv.x * 0.85);
    c = mix(c, vec3(1.0), tv.y);
    color = vec4(c, 1.0);
}
