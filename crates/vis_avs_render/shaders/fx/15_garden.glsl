// Jardín: seis árboles procedurales (dos planos) que crecen durante cada tema, desde que
// cambia el título. Cada rama tiene su ángulo, largo y momento de brotar (ramificación
// asimétrica: un eje que continúa y ramas laterales que salen más tarde; sin espejos); las
// ramas se alargan y engordan con la edad, las puntas que aún crecen llevan un brote y las
// finales florecen, abriéndose con su banda del espectro. La música es el viento: los árboles
// se cimbrean de un lado a otro con la fase musical (más fuerte con graves y medios), y la
// racha recorre el jardín de un lado a otro. Luz de atardecer, polen y aves.
const int DEPTH = 9;

// Apertura de la flor más cercana (la escribe `tree`).
float g_open = 0.0;

float hh(float id, float k) {
    return hash(vec2(id * 17.31 + k, k * 3.7 + 0.5));
}

// Distancia a una elipse aproximada: centro c, semiejes (rx, ry), girada `an`.
float sd_leaf(vec2 p, vec2 c, float an, float rx, float ry) {
    vec2 v = rot(p - c, -an);
    float k = length(v / vec2(rx, ry));
    return (k - 1.0) * min(rx, ry);
}

// Radio (en unidades de la rama actual) que envuelve una rama y todo lo que cuelga de ella
// cuando le quedan `rem` niveles: suma de los largos (razón ≤ 0,86) más hojas y flor.
float reach(float rem) {
    return (1.0 - pow(0.86, rem)) / 0.14 + 0.8;
}

const int STK = 24;

// Árbol en `p` (raíz en el origen, hacia arriba; unidades del mundo). `tau` = edad del árbol
// (cada rama tarda ≈ 1 en crecer), `wind` = flexión por el viento, `scale` = largo del tronco.
// Recorre el árbol entero con una pila, saltando las ramas cuyo círculo envolvente queda lejos
// del punto (así ninguna rama se corta al moverse). Devuelve (distancia a las ramas, a las
// hojas, a la flor o brote, color de la flor más cercana 0..1).
vec4 tree(vec2 p0, float seed, float tau, float wind, float scale) {
    vec2 sp[STK];
    float ss[STK];
    float sid[STK];
    float sb[STK];
    float sth[STK];
    float sdp[STK];
    sp[0] = p0 / scale;
    ss[0] = scale;
    sid[0] = seed;
    sb[0] = 0.0;
    sth[0] = 0.12;
    sdp[0] = 0.0;
    int n = 1;
    float db = 1e3;
    float dl = 1e3;
    float df = 1e3;
    float fc = 0.0;
    g_open = 0.0;
    // Más allá de esto un rasgo no influye en el píxel (borde suavizado, brillo de las flores).
    float eps = 4.0 / a.info.z;
    for (int it = 0; it < 200; it++) {
        if (n == 0) {
            break;
        }
        n -= 1;
        vec2 p = sp[n];
        float s = ss[n];
        float id = sid[n];
        float birth = sb[n];
        float thick = sth[n];
        float fi = sdp[n];
        float h1 = hh(id, 1.0);
        float h2 = hh(id, 2.0);
        float h3 = hh(id, 3.0);
        float dur = 0.9 + 0.5 * h1;
        float age = tau - birth;
        float g = clamp(age / dur, 0.0, 1.0);
        float L = 1.0 - (1.0 - g) * (1.0 - g);
        // El viento dobla más las ramas finas.
        p = rot(p, -wind * (0.015 + 0.025 * fi) * (0.7 + 0.6 * h2));
        // Rama con grosor que crece con la edad y se afina hacia la punta.
        float along = clamp(p.y / max(L, 1e-3), 0.0, 1.0);
        vec2 q = p;
        q.y -= clamp(q.y, 0.0, L);
        float w = thick * mix(1.0, 0.7, along) * (0.45 + 0.55 * clamp(age / (dur * 4.0), 0.0, 1.0));
        db = min(db, (length(q) - w) * s);
        // Hojas en las ramas finas (salen cuando la rama ya ha crecido algo).
        if (fi >= 3.0) {
            float lg = clamp((age - dur * 0.4) / 1.2, 0.0, 1.0);
            if (lg > 0.0) {
                for (int j = 0; j < 2; j++) {
                    float sd = j == 0 ? 1.0 : -1.0;
                    float ly = L * (0.35 + 0.4 * float(j) + 0.1 * h3);
                    float an = sd * (0.9 + 0.3 * h1);
                    vec2 c = vec2(0.0, ly) + rot(vec2(0.0, 0.3 * lg), an);
                    dl = min(dl, sd_leaf(p, c, an, 0.13 * lg, 0.32 * lg) * s);
                }
            }
        }
        if (g < 1.0 || fi >= float(DEPTH - 1)) {
            // Punta: brote que engorda mientras la rama crece; flor en las ramas finales.
            vec2 tp = p - vec2(0.0, L);
            float c = hh(id, 9.0);
            float d = 1e3;
            float op = 0.0;
            if (fi >= float(DEPTH - 1) && g >= 1.0) {
                op = clamp((age - dur) / 1.5, 0.0, 1.0);
                float lv = spec_f(0.05 + 0.8 * c);
                float bloom = 0.22 + op * (0.45 + 0.55 * lv);
                float an = atan(tp.y, tp.x);
                float petal = bloom * (0.6 + 0.4 * cos(5.0 * an + c * 6.0 + 0.3 * wind));
                d = (length(tp) - petal) * s;
            } else if (fi >= 3.0) {
                d = (length(tp * vec2(1.3, 0.9)) - 0.12 * (0.4 + 0.6 * g)) * s;
            }
            if (d < df) {
                df = d;
                fc = c;
                g_open = op;
            }
            continue;
        }
        // Bifurcación: eje que continúa (poco ángulo, largo) y rama lateral (más abierta,
        // más corta y más tardía); a veces no hay lateral.
        p.y -= L;
        float side = h3 < 0.5 ? -1.0 : 1.0;
        float wc = thick * 0.7;
        float rem = float(DEPTH) - fi - 1.0;
        for (int k = 0; k < 2; k++) {
            bool lat = k == 1;
            float ang = lat ? -side * (0.45 + 0.45 * h2) : side * (0.1 + 0.25 * h1);
            float r = lat ? 0.58 + 0.17 * h1 : 0.76 + 0.1 * h2;
            float b = lat ? birth + dur + 0.2 + 0.8 * h3 : birth + dur;
            if (lat && (hh(id, 5.0) <= 0.12 || tau <= b)) {
                continue;
            }
            vec2 pc = rot(p, -ang) / r;
            // Poda: el círculo que envuelve esa rama y sus hijas queda lejos del punto.
            if ((length(pc) - reach(rem)) * s * r > eps || n >= STK) {
                continue;
            }
            sp[n] = pc;
            ss[n] = s * r;
            sid[n] = hh(id, lat ? 7.0 : 11.0) * 97.0 + fi;
            sb[n] = b;
            sth[n] = wc / r;
            sdp[n] = fi + 1.0;
            n += 1;
        }
    }
    return vec4(db, dl, df, fc);
}
void main() {
    float t = a.info.x;
    vec2 asp = aspect();
    vec2 p = (uv - vec2(0.5, 0.93)) * asp * vec2(1.0, -1.0); // y hacia arriba desde el suelo
    float sy = 1.0 - uv.y;
    // Cielo de atardecer con el sol bajo y rayos suaves.
    vec3 c = mix(vec3(1.0, 0.62, 0.38), vec3(0.22, 0.28, 0.55), smoothstep(0.1, 0.9, sy));
    vec2 sun = vec2(0.7, 0.6);
    vec2 ds = (uv - sun) * asp;
    float sd = length(ds);
    c += vec3(1.0, 0.85, 0.55) * (exp(-sd * 9.0) * 0.9 + (1.0 - smoothstep(0.05, 0.06, sd)));
    float rays = pow(max(sin(atan(ds.y, ds.x) * 14.0 + t * 0.1), 0.0), 8.0) * exp(-sd * 2.5);
    c += vec3(1.0, 0.8, 0.5) * rays * 0.12 * (0.7 + 0.5 * a.band.y);
    // Colinas lejanas.
    float hill = 0.2 + 0.05 * sin(uv.x * 7.0 + 1.0) + 0.03 * sin(uv.x * 17.0);
    c = mix(c, vec3(0.38, 0.33, 0.46), (1.0 - smoothstep(hill, hill + 0.003, sy)) * 0.8);
    // Viento = música: vaivén con la fase musical (avanza con el tempo y los graves); la racha
    // recorre el jardín de izquierda a derecha.
    float ph = a.extra.z * 0.9;
    float gust = 0.55 + 0.7 * a.band.x + 0.4 * a.band.y;
    // Crecimiento: ≈ 30 s hasta la floración completa.
    float tau0 = 1.5 + a.tinfo.w / 1.8 * a.cfg.z;
    float px = 1.5 / a.info.z;
    vec3 sunc = vec3(1.0, 0.62, 0.3);
    for (int k = 0; k < 6; k++) {
        float fk = float(k);
        bool back = k < 3;
        // Fondo: tres árboles más pequeños y velados; delante, tres más grandes.
        float xs = back ? (fk - 1.0) * 0.62 + 0.18 : (fk - 4.0) * 0.6 - 0.05;
        vec2 root = vec2(xs * asp.x * 0.42, back ? 0.035 : 0.0);
        float sc = back ? 0.075 + 0.01 * fk : 0.105 + 0.015 * (fk - 3.0);
        vec2 lp = p - root;
        if (abs(lp.x) > sc * 5.0 || lp.y > sc * 6.0 || lp.y < -0.02) {
            continue;
        }
        float tau = max(tau0 - (back ? 0.6 : 0.0) - 0.3 * fk, 0.0);
        float wind = gust * (sin(ph - root.x * 1.6 + fk * 0.4) + 0.35 * sin(ph * 2.3 - root.x * 3.0));
        vec4 d = tree(lp, fk * 3.17 + 0.71, tau, wind, sc);
        float haze = back ? 0.45 : 0.0;
        vec3 fog = vec3(0.55, 0.45, 0.55);
        // Corteza con borde iluminado a contraluz.
        float rim = (1.0 - smoothstep(0.0, px * 3.0, abs(d.x + px * 1.5))) * 0.5;
        vec3 bark = mix(vec3(0.13, 0.08, 0.06) + sunc * rim, fog, haze);
        c = mix(c, bark, 1.0 - smoothstep(-px, px, d.x));
        // Hojas: translúcidas con el sol detrás, se avivan con los medios.
        vec3 leaf = mix(vec3(0.16, 0.38, 0.1), vec3(0.55, 0.75, 0.2), 0.5 + 0.5 * sin(fk * 1.7 + d.w * 9.0));
        leaf *= 0.75 + 0.35 * a.band.y;
        leaf += sunc * 0.25 * (1.0 - smoothstep(0.0, px * 4.0, abs(d.y + px * 2.0)));
        c = mix(c, mix(leaf, fog, haze), (1.0 - smoothstep(-px, px, d.y)) * 0.92);
        // Flores (o brotes verdes mientras la rama crece).
        vec3 fl = mix(vec3(0.6, 0.85, 0.4), mix(hsv(0.92 + d.w * 0.16 + fk * 0.05, 0.5, 1.0), vec3(1.0, 0.95, 0.9), step(0.7, d.w) * 0.7), g_open);
        c = mix(c, mix(fl, fog, haze * 0.6), 1.0 - smoothstep(-px, px, d.z));
        c += fl * exp(-max(d.z, 0.0) * 160.0) * 0.12 * g_open;
    }
    // Hierba mecida por el mismo viento.
    float gx = uv.x * 110.0;
    float grass = 0.07 + 0.012 * abs(sin(gx)) * (0.6 + 0.4 * sin(gx * 0.37));
    float bend = 0.4 * gust * sin(ph - uv.x * asp.x * 1.6);
    grass += 0.004 * sin(gx + bend * 3.0);
    c = mix(c, vec3(0.07, 0.15, 0.05), 1.0 - smoothstep(grass, grass + 0.004, sy));
    // Polen que flota con el viento.
    vec2 pg = uv * vec2(40.0, 25.0) + vec2(t * 0.5 + 2.0 * sin(ph * 0.5), -t * 0.3);
    vec2 pc = floor(pg);
    vec2 pf = fract(pg) - 0.5 - (vec2(hash(pc), hash(pc + 1.7)) - 0.5) * 0.6;
    c += vec3(1.0, 0.9, 0.6) * (1.0 - smoothstep(0.0, 0.08, length(pf))) * step(0.86, hash(pc + 3.3)) * (0.4 + 0.5 * a.band.z) * (1.0 - smoothstep(0.25, 0.55, sy));
    // Aves: cruzan el cielo batiendo las alas.
    for (int i = 0; i < 5; i++) {
        float fi = float(i);
        float bx = fract(t * 0.04 + fi * 0.21) * 1.4 - 0.2;
        float by = 0.22 + 0.08 * sin(t * 0.5 + fi * 2.0) + 0.035 * fi;
        vec2 q = (uv - vec2(bx, by)) * asp;
        float flap = sin(t * (8.0 + 3.0 * a.band.y) + fi * 1.3);
        float sz = 0.012 + 0.003 * fi;
        vec2 w = vec2(abs(q.x), q.y);
        float wing = abs(w.y + w.x * flap * 0.8) - 0.0015;
        float bird = step(w.x, sz) * step(wing, 0.0015);
        c = mix(c, vec3(0.1, 0.08, 0.12), bird);
    }
    c = title_overlay2(c, vec2(0.5, 0.12), 0.18, vec3(1.0, 0.92, 0.8), vec3(1.0));
    color = vec4(c, 1.0);
}
