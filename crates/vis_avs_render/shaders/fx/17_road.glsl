// Carretera: desde el asiento del conductor, por una carretera de montaña sinuosa al atardecer.
// El coche va por su carril (el derecho) y gira como un coche: lo cercano queda recto delante,
// la curva se ve venir hacia el horizonte y, al girar, es el horizonte (montañas, sol) lo que
// se desplaza; el volante gira según lo cerrada que sea la curva y la vista se inclina un
// poco. La velocidad sigue la fase musical (tempo). Cabina: capó, salpicadero, retrovisor,
// cuadro con velocímetro (BPM) y cuentarrevoluciones (graves), y una radio-CD con pletina:
// pantalla fluorescente con el osciloscopio y vúmetros, ranura del CD, presintonías, mandos y
// la cinta con las bobinas girando.

// Trazado: desplazamiento lateral del eje de la carretera en la distancia z, y sus derivadas.
float road_x(float z) {
    return 5.0 * sin(z * 0.045) + 2.2 * sin(z * 0.1 + 1.3) + 0.9 * sin(z * 0.21 + 2.0);
}

float road_x1(float z) {
    return 0.225 * cos(z * 0.045) + 0.22 * cos(z * 0.1 + 1.3) + 0.189 * cos(z * 0.21 + 2.0);
}

float road_x2(float z) {
    return -(0.010125 * sin(z * 0.045) + 0.022 * sin(z * 0.1 + 1.3) + 0.03969 * sin(z * 0.21 + 2.0));
}

float hills(float x, float f, float s) {
    return 0.5 + 0.3 * sin(x * f + s) + 0.15 * sin(x * f * 2.3 + s * 2.0) + 0.07 * sin(x * f * 5.1 + s * 3.0);
}

float fill(float d, float px) {
    return 1.0 - smoothstep(-px, px, d);
}

float sd_box(vec2 p, vec2 c, vec2 b, float r) {
    vec2 q = abs(p - c) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

const float HZ = 0.4;     // horizonte (uv.y)
const float RW = 1.1;     // media anchura de la calzada
const float LANE = 0.55;  // el coche va por el carril derecho

// Proyección: profundidad z → fila de pantalla, y anchura de pantalla por unidad lateral.
float row_of(float z) {
    return HZ + 1.2 / z * (1.0 - HZ);
}

// Eje de la carretera respecto al coche (en su marco: hacia delante = rumbo actual).
float rel_x(float travel, float z) {
    return road_x(travel + z) - road_x(travel) - z * road_x1(travel) - LANE;
}

vec3 scenery(vec2 su, vec2 asp, float travel, float t) {
    float yaw = atan(road_x1(travel));
    vec3 c;
    if (su.y < HZ) {
        float y = (HZ - su.y) / HZ;
        c = mix(vec3(1.0, 0.55, 0.3), vec3(0.15, 0.12, 0.35), pow(y, 0.7));
        // El cielo y lo lejano giran con el rumbo.
        float sx = su.x + yaw * 0.9;
        vec2 sun = vec2(0.62, HZ - 0.07);
        float sd = length((vec2(fract(sx * 0.5) * 2.0, su.y) - sun) * asp);
        c += vec3(1.0, 0.75, 0.4) * ((1.0 - smoothstep(0.065, 0.07, sd)) + exp(-sd * 7.0) * 0.6);
        float cl = smoothstep(0.55, 0.9, hills(sx * 3.0 + t * 0.01, 2.0, 0.0) * hills(su.y * 5.0, 3.0, 1.0));
        c = mix(c, vec3(1.0, 0.7, 0.6), cl * 0.35 * y);
        float m1 = HZ - 0.15 * hills(sx, 5.0, 1.0);
        float m2 = HZ - 0.07 * hills(sx * 1.3, 9.0, 4.0) - 0.04 * spec_f(fract(sx * 0.5));
        c = mix(c, vec3(0.5, 0.33, 0.45), step(m1, su.y) * 0.85);
        c = mix(c, vec3(0.22, 0.14, 0.25), step(m2, su.y));
        return c;
    }
    float yr = (su.y - HZ) / (1.0 - HZ);
    float z = 1.2 / max(yr, 1e-3);
    float zw = travel + z;
    float xw = (su.x - 0.5) * asp.x * z * 0.9;
    float x = xw - rel_x(travel, z);
    float px = z * 0.9 * asp.x / a.info.w * 1.5;
    // Campo.
    float gr = 0.5 + 0.5 * sin(zw * 0.7);
    c = mix(vec3(0.17, 0.27, 0.1), vec3(0.23, 0.35, 0.12), gr);
    // Arcén de grava y calzada.
    c = mix(c, vec3(0.42, 0.38, 0.32), fill(abs(x) - RW - 0.25, px));
    vec3 asph = vec3(0.17, 0.16, 0.18) * (0.9 + 0.1 * hash(floor(vec2(x * 30.0, zw * 8.0))));
    c = mix(c, asph, fill(abs(x) - RW, px));
    // Líneas: bordes continuos y eje discontinuo (un tramo por cada ≈ tiempo).
    c = mix(c, vec3(0.92), fill(abs(abs(x) - RW + 0.07) - 0.035, px));
    float dash = step(0.45, fract(zw / 3.0));
    c = mix(c, vec3(0.95), fill(abs(x) - 0.03, px) * dash);
    // Niebla de distancia.
    c = mix(c, vec3(0.75, 0.5, 0.45), smoothstep(8.0, 60.0, z) * 0.85);
    return c;
}

// Postes y cipreses de la cuneta (de lejos a cerca, delante de la calzada).
vec3 roadside(vec3 c, vec2 su, vec2 asp, float travel) {
    float px = 1.5 / a.info.z;
    for (int k = 0; k < 2; k++) {
        float spacing = k == 0 ? 6.0 : 10.0;
        float off = k == 0 ? RW + 0.45 : RW + 2.6;
        float first = (floor(travel / spacing) + 1.0) * spacing - travel;
        for (int i = 9; i >= 0; i--) {
            float z = first + float(i) * spacing;
            if (z < 1.6) {
                continue;
            }
            float row = row_of(z);
            float sc = (1.0 - HZ) * 1.2 / z;
            for (int s = 0; s < 2; s++) {
                float side = s == 0 ? -1.0 : 1.0;
                float xw = rel_x(travel, z) + side * (off + (k == 1 ? hash(vec2(floor((travel + z) / spacing), side)) * 1.5 : 0.0));
                float sx = 0.5 + xw / (asp.x * z * 0.9);
                vec2 d = (su - vec2(sx, row)) * vec2(asp.x, 1.0);
                float fog = smoothstep(8.0, 60.0, z) * 0.85;
                if (k == 0) {
                    // Poste blanco con reflectante.
                    float post = sd_box(d, vec2(0.0, -sc * 0.45), vec2(sc * 0.035, sc * 0.45), 0.0);
                    vec3 pc = mix(vec3(0.85), vec3(0.75, 0.5, 0.45), fog);
                    c = mix(c, pc, fill(post, px));
                    float refl = sd_box(d, vec2(0.0, -sc * 0.78), vec2(sc * 0.03, sc * 0.06), 0.0);
                    c = mix(c, mix(vec3(1.0, 0.55, 0.1) * (0.8 + 0.6 * spec_f(0.5)), vec3(0.75, 0.5, 0.45), fog), fill(refl, px));
                } else {
                    // Ciprés.
                    float h = sc * (2.6 + 0.8 * hash(vec2(floor((travel + z) / spacing), side + 3.0)));
                    float yy = clamp(-d.y / h, 0.0, 1.0);
                    float wdt = sc * 0.42 * sin(PI * pow(yy, 0.8)) + sc * 0.02;
                    float tree = max(abs(d.x) - wdt, max(d.y, -d.y - h));
                    vec3 tc = mix(vec3(0.06, 0.16, 0.06), vec3(0.2, 0.3, 0.1), smoothstep(-wdt, wdt, d.x));
                    c = mix(c, mix(tc, vec3(0.7, 0.48, 0.45), fog), fill(tree, px));
                }
            }
        }
    }
    return c;
}

void main() {
    float t = a.info.x;
    vec2 asp = aspect();
    float travel = a.extra.z * 6.0;
    // Giro del volante y ligera inclinación de la vista en las curvas.
    float steer = clamp(road_x2(travel) * 16.0, -1.6, 1.6);
    vec2 su = vec2(0.5, 0.5) + rot((uv - 0.5) * asp, steer * 0.04) / asp;
    vec3 c = scenery(su, asp, travel, t);
    c = roadside(c, su, asp, travel);
    float px = 1.5 / a.info.z;
    vec2 q = uv;
    vec2 qa = q * asp;
    // ---- Capó (rojo metalizado con el cielo reflejado).
    float hood = 0.655 + 0.22 * (q.x - 0.45) * (q.x - 0.45);
    if (q.y > hood) {
        float k = (q.y - hood) * 12.0;
        vec3 hc = mix(vec3(0.55, 0.06, 0.06), vec3(0.2, 0.02, 0.03), clamp(k, 0.0, 1.0));
        hc += vec3(1.0, 0.6, 0.4) * exp(-k * 6.0) * 0.5 + vec3(1.0, 0.8, 0.6) * pow(max(1.0 - abs(q.x - 0.62) * 6.0, 0.0), 4.0) * 0.25;
        c = hc;
    }
    // ---- Salpicadero.
    float dash_y = 0.7 + 0.025 * sin((q.x - 0.5) * PI);
    if (q.y > dash_y) {
        float k = (q.y - dash_y);
        vec3 dc = mix(vec3(0.11, 0.1, 0.11), vec3(0.04, 0.04, 0.045), smoothstep(0.0, 0.12, k));
        dc += vec3(0.9, 0.6, 0.4) * exp(-k * 160.0) * 0.18;
        dc *= 0.95 + 0.05 * hash(floor(qa * 300.0));
        c = dc;
    }
    // Rejillas de ventilación.
    for (int v = 0; v < 2; v++) {
        vec2 vc = vec2(v == 0 ? 0.515 : 0.905, 0.775);
        float d = sd_box(qa, vc * asp, vec2(0.035, 0.03), 0.006);
        if (d < 0.0) {
            float slat = abs(fract((qa.y - vc.y) * 160.0) - 0.5);
            c = mix(vec3(0.02), vec3(0.16), smoothstep(0.2, 0.4, slat));
        }
        c = mix(c, vec3(0.25), (1.0 - smoothstep(0.0, px, abs(d))) * 0.6);
    }
    // ---- Radio-CD con pletina, en la consola central.
    vec2 rc = vec2(0.71, 0.855) * asp;
    vec2 rb = vec2(0.17, 0.105);
    // Todo el frontal, a escala RS (coordenadas propias qr).
    const float RS = 1.3;
    vec2 qr = rc + (qa - rc) / RS;
    float pxr = px / RS;
    float rbox = sd_box(qr, rc, rb, 0.01);
    if (rbox < pxr) {
        vec3 face = mix(vec3(0.14, 0.14, 0.15), vec3(0.07, 0.07, 0.08), (qr.y - rc.y + rb.y) / (rb.y * 2.0));
        c = mix(c, face, fill(rbox, pxr));
        c = mix(c, vec3(0.35), (1.0 - smoothstep(0.0, pxr, abs(rbox))) * 0.5);
        // Pantalla fluorescente: osciloscopio y vúmetros.
        vec2 dc = rc + vec2(0.0, -0.06);
        vec2 db = vec2(0.105, 0.032);
        float disp = sd_box(qr, dc, db, 0.004);
        if (disp < 0.0) {
            vec2 l = (qr - dc) / db; // -1..1
            vec3 vfd = vec3(0.01, 0.03, 0.035);
            vec3 glow = vec3(0.3, 1.0, 0.9);
            if (l.x < 0.62) {
                float wx = (l.x + 1.0) / 1.62;
                float w = wave_f(wx) * 0.85;
                float dw = abs(-l.y - w);
                vfd += glow * (1.0 - smoothstep(0.0, 0.09, dw)) + glow * exp(-dw * 12.0) * 0.15;
                vfd += glow * 0.12 * step(abs(fract(wx * 8.0) - 0.5), 0.02) + glow * 0.12 * step(abs(l.y), 0.02);
            } else {
                // Vúmetros I/D en segmentos.
                float ch = l.x < 0.81 ? 0.0 : 1.0;
                float lv = clamp(spec_f(ch == 0.0 ? 0.05 : 0.3) * 1.2, 0.0, 1.0);
                float seg = floor((1.0 - l.y) * 0.5 * 10.0) / 10.0;
                float on = step(1.0 - lv, 1.0 - seg - 0.1);
                float cell = step(abs(fract((1.0 - l.y) * 0.5 * 10.0) - 0.5), 0.35) * step(abs(fract((l.x - 0.62) / 0.19) - 0.5), 0.35);
                vec3 sc = seg < 0.2 ? vec3(1.0, 0.3, 0.2) : glow;
                vfd += mix(sc * 0.08, sc, on) * cell;
            }
            c = vfd;
        }
        // Mandos (volumen y sintonía), con su marca.
        for (int k = 0; k < 2; k++) {
            vec2 kc = rc + vec2(k == 0 ? -0.14 : 0.14, -0.05);
            vec2 d = qr - kc;
            float r = length(d);
            float ridges = 0.85 + 0.15 * sin(atan(d.y, d.x) * 24.0);
            vec3 kn = mix(vec3(0.5), vec3(0.15), clamp((d.y + 0.02) / 0.04, 0.0, 1.0)) * ridges;
            c = mix(c, kn, fill(r - 0.022, pxr));
            float ka = k == 0 ? -2.2 + 3.6 * clamp(spec_f(0.1), 0.0, 1.0) : 0.6;
            vec2 m = kc + rot(vec2(0.0, -0.015), ka);
            c = mix(c, vec3(1.0, 0.6, 0.2), fill(length(qr - m) - 0.0035, pxr));
        }
        // Ranura del CD.
        c = mix(c, vec3(0.0), fill(sd_box(qr, rc + vec2(0.0, -0.012), vec2(0.075, 0.0025), 0.002), pxr));
        // Presintonías 1–6 (se ilumina una por compás).
        float lit = mod(floor(a.tempo.w), 6.0);
        for (int b = 0; b < 6; b++) {
            vec2 bc = rc + vec2(-0.1 + 0.04 * float(b), 0.012);
            float d = sd_box(qr, bc, vec2(0.016, 0.008), 0.003);
            vec3 bcol = mix(vec3(0.22), vec3(0.1), clamp((qr.y - bc.y + 0.008) / 0.016, 0.0, 1.0));
            c = mix(c, bcol, fill(d, pxr));
            if (float(b) == lit) {
                c = mix(c, vec3(1.0, 0.55, 0.15), fill(sd_box(qr, bc + vec2(0.0, -0.004), vec2(0.008, 0.0015), 0.001), pxr));
            }
        }
        // Pletina: tapa con ventana, cinta y bobinas girando.
        vec2 cc = rc + vec2(0.0, 0.06);
        float door = sd_box(qr, cc, vec2(0.12, 0.035), 0.004);
        c = mix(c, vec3(0.05), fill(door, pxr));
        float win = sd_box(qr, cc, vec2(0.085, 0.022), 0.006);
        if (win < 0.0) {
            vec3 cas = vec3(0.75, 0.72, 0.62);
            // Etiqueta y ventanita de la cinta.
            cas = mix(cas, vec3(0.85, 0.3, 0.2), step(abs(qr.y - cc.y + 0.014), 0.003));
            cas = mix(cas, vec3(0.12, 0.08, 0.06), fill(sd_box(qr, cc + vec2(0.0, 0.004), vec2(0.045, 0.009), 0.004), pxr));
            float spin = has_bpm() ? a.tempo.x * 1.5 : t * 2.0;
            for (int r = 0; r < 2; r++) {
                vec2 bc = cc + vec2(r == 0 ? -0.03 : 0.03, 0.004);
                vec2 d = rot(qr - bc, spin * (r == 0 ? 1.0 : 1.0));
                float rr = length(d);
                float tape = r == 0 ? 0.0085 : 0.006;
                cas = mix(cas, vec3(0.2, 0.12, 0.08), fill(rr - tape, pxr));
                float hub = fill(rr - 0.0045, pxr);
                float teeth = step(0.5, fract(atan(d.y, d.x) / TAU * 6.0)) * fill(rr - 0.0042, pxr) * (1.0 - fill(rr - 0.0022, pxr));
                cas = mix(cas, vec3(0.9), hub);
                cas = mix(cas, vec3(0.15), teeth);
            }
            c = mix(vec3(0.05), cas, 0.85);
            c += vec3(0.6) * smoothstep(0.004, 0.0, abs(qr.x - cc.x - 0.02 - (qr.y - cc.y) * 1.5)) * 0.25;
        }
    }
    // ---- Cuadro de instrumentos bajo su visera.
    vec2 bin = vec2(0.3, 0.8) * asp;
    float visor = sd_box(qa, bin + vec2(0.0, -0.035), vec2(0.17, 0.06), 0.05);
    c = mix(c, vec3(0.03), fill(visor, px) * 0.95);
    for (int g = 0; g < 2; g++) {
        vec2 gc = bin + vec2(g == 0 ? -0.075 : 0.075, -0.02);
        vec2 d = qa - gc;
        float r = length(d);
        float R = 0.058;
        float val = g == 0 ? clamp(a.cfg.w / 200.0, 0.0, 1.0) : clamp(spec_f(0.03) * 1.1, 0.0, 1.0);
        float an = atan(d.x, -d.y);
        vec3 face = vec3(0.02, 0.02, 0.025) + vec3(0.9, 0.45, 0.15) * 0.05 * (1.0 - r / R);
        c = mix(c, face, fill(r - R, px));
        c = mix(c, vec3(0.7), fill(abs(r - R) - 0.003, px));
        float major = step(0.88, fract((an + 2.4) / 4.8 * 10.0 + 0.06)) * step(R * 0.78, r) * step(r, R * 0.92);
        float minor = step(0.8, fract((an + 2.4) / 4.8 * 40.0 + 0.1)) * step(R * 0.85, r) * step(r, R * 0.92);
        float arc = step(abs(an), 2.4);
        c = mix(c, vec3(0.95, 0.75, 0.5), clamp(major + minor * 0.6, 0.0, 1.0) * arc);
        // Zona roja del cuentarrevoluciones.
        if (g == 1) {
            c = mix(c, vec3(0.9, 0.15, 0.1), step(1.6, an) * arc * step(R * 0.93, r) * step(r, R * 0.97));
        }
        float na = -2.4 + 4.8 * val;
        vec2 nd = vec2(sin(na), -cos(na));
        float nl = abs(d.x * nd.y - d.y * nd.x) - 0.0018 * (1.0 - r / R);
        float needle = fill(nl, px * 0.7) * step(0.0, dot(d, nd)) * step(r, R * 0.86);
        c = mix(c, vec3(1.0, 0.35, 0.1), needle);
        c += vec3(1.0, 0.35, 0.1) * exp(-max(nl, 0.0) * 300.0) * step(0.0, dot(d, nd)) * step(r, R * 0.86) * 0.25;
        c = mix(c, vec3(0.3), fill(r - 0.008, px));
    }
    // ---- Volante (tres radios), gira con la curva.
    vec2 wc = vec2(0.3, 0.99);
    wc.x *= asp.x;
    vec2 wd = rot(qa - wc, steer);
    float wr = length(wd);
    float rimd = abs(wr - 0.29) - 0.022;
    vec3 leather = vec3(0.07, 0.06, 0.06) + vec3(0.25, 0.2, 0.18) * pow(max(1.0 - abs(wr - 0.297) / 0.02, 0.0), 2.0) * smoothstep(0.1, -0.3, wd.y / 0.29);
    float sp1 = max(abs(wd.y - 0.005) - 0.018 + abs(wd.x) * 0.03, abs(wd.x) - 0.28);
    float sp2 = max(abs(wd.x) - 0.024, max(-wd.y, wd.y - 0.28));
    float spokes = min(sp1, sp2);
    float hub = length(wd) - 0.07;
    c = mix(c, vec3(0.09, 0.09, 0.1), fill(min(spokes, hub), px));
    c = mix(c, vec3(0.6, 0.6, 0.65), fill(length(wd) - 0.022, px) * 0.8);
    c = mix(c, leather, fill(rimd, px));
    // ---- Parabrisas: techo, pilares y retrovisor.
    float roof = 0.055 + 0.02 * (q.x - 0.5) * (q.x - 0.5);
    float pillarL = 0.045 + (1.0 - q.y) * 0.09 - q.x;
    float pillarR = q.x - (0.955 - (1.0 - q.y) * 0.09);
    float frame = max(max(roof - q.y, pillarL), pillarR);
    c = mix(c, vec3(0.05, 0.045, 0.05) + vec3(0.06) * (1.0 - smoothstep(0.0, 0.02, -frame)), fill(-frame, px));
    vec2 mc = vec2(0.5, 0.1) * asp;
    float mirror = sd_box(qa, mc, vec2(0.13, 0.035), 0.02);
    vec2 ml = (qa - mc) / vec2(0.13, 0.035);
    vec3 mv = mix(vec3(0.85, 0.45, 0.35), vec3(0.3, 0.2, 0.35), ml.y * 0.5 + 0.5);
    mv = mix(mv, vec3(0.15, 0.14, 0.16), step(0.2, ml.y) * step(abs(ml.x - 0.1), (ml.y - 0.2) * 0.9));
    c = mix(c, vec3(0.05), fill(mirror - 0.006, px));
    c = mix(c, mv, fill(mirror, px));
    c = mix(c, vec3(0.05), fill(sd_box(qa, mc + vec2(0.0, -0.045), vec2(0.008, 0.012), 0.0), px));
    c = title_overlay2(c, vec2(0.5, 0.235), 0.14, vec3(1.0, 0.85, 0.7), vec3(1.0));
    color = vec4(c, 1.0);
}
