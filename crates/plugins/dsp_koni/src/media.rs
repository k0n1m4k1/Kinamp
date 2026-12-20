//! Soporte: la música como si saliera de un casete, un vinilo o una cinta de bobina. Es el efecto
//! Media de KoniSynth (`Source/Effects/Media.h`, mismo autor y licencia), con sus modelos y datos:
//!
//! 1. Saturación (solo cinta): tanh compensada; un pico de 0,3 entra y sale a 0,3.
//! 2. Lloro y trémolo: la velocidad (1 + δ) mueve un retardo, dτ/dt = −δ. δ = giro (50 % de la
//!    potencia) + ruido de 0,5–6 Hz (30 %) + ruido de 6–100 Hz (20 %).
//! 3. Agudos: pérdida por separación de la cabeza (Wallace, 1951), 54,6·d/λ dB; «Desgaste» suma
//!    hasta 1 µm. En el vinilo, desgaste de la aguja.
//! 4. Ruido: el de la cinta con la forma de su ecualización de reproducción; el del vinilo por la
//!    curva RIAA, con retumbo de 10–30 Hz, crepitar y rayas que vuelven en cada vuelta.
//!
//! Actúa sobre L/R y los retrasa unos 2 ms (la reserva del retardo que oscila).

use std::f64::consts::PI;

use kinamp_core::{DspEffect, DspModuleInfo, SettingDef, SettingKind};

use crate::plate::Ring;
use crate::util::{float, parse_f, Smoothed, DENORM};

pub const ID: &str = "media";

struct Spec {
    name: &'static str,
    /// Velocidad de la cinta (m/s; 0 = vinilo) y constante de su ecualización (s).
    speed: f64,
    eq_tau: f64,
    /// Desviación de velocidad (fracción rms) y giro (Hz).
    flutter: f64,
    rotation: f64,
    /// Relación señal/ruido (dB), −3 dB de agudos y extremo grave (Hz) del soporte nuevo.
    snr: f64,
    f3: f64,
    low: f64,
}

const SPECS: [Spec; 3] = [
    // Tipo I a 4,76 cm/s: 120 µs; 0,08 %; 55–60 dB sin reducción de ruido; 30–14000 Hz.
    Spec { name: "Casete", speed: 0.0476, eq_tau: 120.0e-6, flutter: 0.0008, rotation: 0.7, snr: 58.0, f3: 14000.0, low: 30.0 },
    // LP a 33⅓ rpm: 0,025 % (giradiscos de tracción directa); 55–60 dB.
    Spec { name: "Vinilo", speed: 0.0, eq_tau: 0.0, flutter: 0.00025, rotation: 0.5556, snr: 58.0, f3: 20000.0, low: 20.0 },
    // Magnetófono de bobina a 19 cm/s: 70 µs; 20–25000 Hz.
    Spec { name: "Cinta de bobina", speed: 0.19, eq_tau: 70.0e-6, flutter: 0.0005, rotation: 0.5, snr: 65.0, f3: 25000.0, low: 20.0 },
];
/// RMS de referencia del programa (dB) y retumbo del vinilo respecto a él.
const REF_DB: f64 = -12.04;
const RUMBLE_DB: f64 = -65.0;
const SEED: u64 = 0x9E37_79B9_7F4A_7C15;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Casete, vinilo y cinta",
        description: "Hace sonar la música como en un casete, un disco de vinilo o una cinta de bobina: ruido, lloro, saturación y pérdida de agudos.",
        settings: vec![
            SettingDef {
                key: "type",
                label: "Soporte",
                help: "Casete normal, LP a 33 rpm o magnetófono a 19 cm/s.",
                kind: SettingKind::Choice(SPECS.iter().map(|s| s.name.to_string()).collect()),
                default: SPECS[0].name.into(),
            },
            float("age", "Desgaste", "0 = nuevo. Al gastarse pierde agudos, oscila más, mete más ruido y, en el vinilo, crepita y se raya.", (0.0, 1.0, 0.05), "", 0.3),
            float("noise", "Ruido", "0 = sin ruido; 0,5 = el real del soporte.", (0.0, 1.0, 0.05), "", 0.5),
            float("wow", "Lloro", "Oscilación de la velocidad; 0,5 = la real del soporte.", (0.0, 1.0, 0.05), "", 0.5),
            float("drive", "Saturación", "Nivel de grabación de la cinta. En el vinilo no actúa.", (0.0, 1.0, 0.05), "", 0.3),
        ],
    }
}

fn gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Azar reproducible (xorshift64*).
struct Rng(u64);

impl Rng {
    /// Uniforme en [0, 1).
    #[inline]
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Ruido blanco uniforme de varianza 1.
    #[inline]
    fn white(&mut self) -> f64 {
        3f64.sqrt() * (2.0 * self.unit() - 1.0)
    }
    fn sign(&mut self) -> f64 {
        if self.unit() < 0.5 { -1.0 } else { 1.0 }
    }
}

/// Ruido blanco → paso alto → paso bajo de 1 polo, normalizado a RMS 1.
#[derive(Clone, Copy, Default)]
struct BandNoise {
    hc: f64,
    lc: f64,
    norm: f64,
    hp: f64,
    prev: f64,
    lp: f64,
}

impl BandNoise {
    fn new(fs: f64, lo: f64, hi: f64) -> Self {
        let mut b = Self { hc: 1.0 - 2.0 * PI * lo / fs, lc: 1.0 - (-2.0 * PI * hi / fs).exp(), norm: 1.0, ..Default::default() };
        let n = (8.0 * fs / (2.0 * PI * lo)) as usize;
        let p: f64 = (0..n).map(|i| b.run(if i == 0 { 1.0 } else { 0.0 }).powi(2)).sum();
        b.norm = 1.0 / p.sqrt();
        b.clear();
        b
    }
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        self.hp = x - self.prev + self.hc * self.hp;
        self.prev = x;
        self.lp += self.lc * (self.hp - self.lp);
        self.norm * self.lp
    }
    fn clear(&mut self) {
        (self.hp, self.prev, self.lp) = (0.0, 0.0, 0.0);
    }
}

/// Filtros de un canal: respuesta del soporte, forma del ruido y clics.
#[derive(Clone, Copy, Default)]
struct Chan {
    lp: [f64; 2],
    hp: f64,
    hp_prev: f64,
    n_hp: f64,
    n_prev: f64,
    n_lp: [f64; 2],
    riaa: [f64; 2],
    click: f64,
}

/// Paso bajo de 1 polo TPT.
#[inline]
fn tpt(x: f64, g: f64, s: &mut f64) -> f64 {
    let v = g * (x - *s);
    let y = v + *s;
    *s = y + v;
    y
}

/// Coeficientes del soporte con su desgaste.
#[derive(Clone, Copy, Default)]
struct Coefs {
    lp: f64,
    hp: f64,
    shelf: f64,
    riaa: [f64; 2],
    norm: f64,
}

impl Coefs {
    /// Ruido con la forma del soporte (sin normalizar).
    #[inline]
    fn noise(&self, tape: bool, c: &mut Chan, x: f64) -> f64 {
        let v = if tape {
            // +18 dB por encima de la frecuencia de la ecualización.
            c.n_hp = x - c.n_prev + self.shelf * c.n_hp;
            c.n_prev = x;
            x + 7.0 * c.n_hp
        } else {
            c.riaa[0] += self.riaa[0] * (x - c.riaa[0]);
            c.riaa[1] += self.riaa[1] * (0.1 * x + 0.9 * c.riaa[0] - c.riaa[1]);
            c.riaa[1]
        };
        let v = tpt(v, self.lp, &mut c.n_lp[0]);
        tpt(v, self.lp, &mut c.n_lp[1])
    }
}

pub struct Media {
    fs: f64,
    ch: usize,
    kind: usize,
    /// Soporte pedido: se cambia en un fundido a silencio de 20 ms.
    next: usize,
    duck: Smoothed,
    age: Smoothed,
    noise: Smoothed,
    wow: Smoothed,
    drive: Smoothed,
    k: Coefs,
    k_age: f64,
    line: [Ring; 2],
    base: f64,
    tau: f64,
    turn: f64,
    bands: [BandNoise; 3],
    chan: [Chan; 2],
    /// Rayas: posición en la vuelta y amplitud; suenan más cuanto más desgaste.
    scratch: [(f64, f64); 4],
    rng: Rng,
}

impl Media {
    pub fn new() -> Self {
        Self {
            fs: 0.0,
            ch: 0,
            kind: 0,
            next: 0,
            duck: Smoothed::new(1.0),
            age: Smoothed::new(0.3),
            noise: Smoothed::new(0.5),
            wow: Smoothed::new(0.5),
            drive: Smoothed::new(0.3),
            k: Coefs::default(),
            k_age: -1.0,
            line: Default::default(),
            base: 0.0,
            tau: 0.0,
            turn: 0.0,
            bands: Default::default(),
            chan: Default::default(),
            scratch: Default::default(),
            rng: Rng(SEED),
        }
    }

    fn coefs(&mut self) {
        let sp = &SPECS[self.kind];
        let (fs, age) = (self.fs, self.age.get());
        self.k_age = age;
        let f3 = if sp.speed > 0.0 {
            // Separación que explica los agudos del soporte nuevo, más la del desgaste.
            let d0 = 3.0 * sp.speed / (54.6 * sp.f3);
            3.0 * sp.speed / (54.6 * (d0 + age * 1.0e-6))
        } else {
            sp.f3 / (1.0 + 2.3 * age)
        };
        // Dos polos iguales con −3 dB exactos en f3.
        let g = (PI * f3.min(0.49 * fs) / fs).tan() / 0.6436;
        self.k = Coefs {
            lp: g / (1.0 + g),
            hp: 1.0 - 2.0 * PI * sp.low / fs,
            shelf: if sp.speed > 0.0 { 1.0 - 1.0 / (sp.eq_tau * fs) } else { 0.0 },
            riaa: [1.0 - (-1.0 / (3180.0e-6 * fs)).exp(), 1.0 - (-1.0 / (75.0e-6 * fs)).exp()],
            norm: 1.0,
        };
        let (mut c, k) = (Chan::default(), self.k);
        let p: f64 = (0..4096).map(|i| k.noise(sp.speed > 0.0, &mut c, if i == 0 { 1.0 } else { 0.0 }).powi(2)).sum();
        self.k.norm = 1.0 / p.max(1e-12).sqrt();
    }

    /// Soporte nuevo desde el principio: retardo vacío y las mismas rayas siempre.
    fn enter(&mut self) {
        self.kind = self.next;
        self.rng = Rng(SEED);
        self.line.iter_mut().for_each(Ring::clear);
        self.bands.iter_mut().for_each(BandNoise::clear);
        self.chan = Default::default();
        (self.tau, self.turn) = (0.0, 0.0);
        for s in &mut self.scratch {
            *s = (self.rng.unit(), (0.04 + 0.08 * self.rng.unit()) * self.rng.sign());
        }
        self.base = self.want_base();
        self.coefs();
    }

    /// Desviación rms de la velocidad.
    fn flutter(&self) -> f64 {
        SPECS[self.kind].flutter * (1.0 + 9.0 * self.age.get()) * 2.0 * self.wow.get()
    }

    /// Retardo medio (tramas): lo justo para la excursión del lloro.
    fn want_base(&self) -> f64 {
        (0.0005 + 0.625 * self.flutter()) * self.fs
    }
}

impl Default for Media {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Media {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        self.line.iter_mut().for_each(|l| l.size(0.045 * self.fs));
        self.bands = [BandNoise::new(self.fs, 0.5, 6.0), BandNoise::new(self.fs, 6.0, 100.0), BandNoise::new(self.fs, 10.0, 30.0)];
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        let p = match key {
            "type" => {
                if let Some(i) = SPECS.iter().position(|s| s.name == value.trim()) {
                    self.next = i;
                    if fs > 0.0 {
                        self.duck.set(if i == self.kind { 1.0 } else { 0.0 }, fs);
                    }
                }
                return;
            }
            "age" => &mut self.age,
            "noise" => &mut self.noise,
            "wow" => &mut self.wow,
            "drive" => &mut self.drive,
            _ => return,
        };
        if let Some(v) = parse_f(value, 0.0, 1.0) {
            p.set(v, fs);
        }
    }

    fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        let start = out.len();
        out.extend_from_slice(input);
        let ch = self.ch;
        if ch == 0 || self.fs <= 0.0 {
            return;
        }
        let fs = self.fs;
        // El retardo medio se desliza en ≈ 1 s: menos desviación de tono que el propio lloro.
        let glide = 1.0 / fs;
        for fr in out[start..].chunks_exact_mut(ch) {
            let duck = self.duck.tick();
            if duck == 0.0 && self.next != self.kind {
                self.enter();
                self.duck.set(1.0, fs);
            }
            let age = self.age.tick();
            // Normalizar el ruido cuesta: en la rampa, cada 2 %.
            if (age - self.k_age).abs() > if self.age.ramping() { 0.02 } else { 0.0 } {
                self.coefs();
            }
            let (noise, _, drive) = (self.noise.tick(), self.wow.tick(), self.drive.tick());
            let sp = &SPECS[self.kind];
            let tape = sp.speed > 0.0;

            let was = self.turn;
            self.turn += sp.rotation / fs;
            let wrapped = self.turn >= 1.0;
            if wrapped {
                self.turn -= 1.0;
            }
            let delta = self.flutter()
                * ((2.0 * PI * self.turn).sin() + 0.3f64.sqrt() * self.bands[0].run(self.rng.white()) + 0.2f64.sqrt() * self.bands[1].run(self.rng.white()));
            self.base += (self.want_base() - self.base) * glide;
            self.tau = (self.tau - delta - self.tau / (2.0 * fs)).clamp(-(self.base - 0.00025 * fs), 0.030 * fs);
            let delay = self.base + self.tau;

            let (mut click, mut rumble, mut level) = (0.0, 0.0, 0.0);
            let common = self.rng.white();
            if noise > 0.0 {
                // ±20 dB alrededor del ruido real; por debajo de 0,05 se apaga del todo.
                let trim = 40.0 * (noise - 0.5);
                let fade = (noise / 0.05).min(1.0);
                level = fade * gain(REF_DB - sp.snr + trim + 12.0 * age) * self.k.norm;
                if !tape {
                    rumble = fade * gain(REF_DB + RUMBLE_DB + trim + 10.0 * age) * self.bands[2].run(self.rng.white());
                    let amp = fade * gain(trim);
                    if self.rng.unit() < (30.0 + 600.0 * age) / fs {
                        click += 0.01 * (1.0 + 4.0 * age) * amp * -self.rng.unit().max(1e-6).ln() * self.rng.sign();
                    }
                    let scratches = (age * 4.0) as usize;
                    for &(pos, a) in &self.scratch[..scratches] {
                        let hit = if wrapped { pos >= was || pos < self.turn } else { pos >= was && pos < self.turn };
                        if hit {
                            click += a * amp;
                        }
                    }
                }
            }

            let g = gain(18.0 * drive);
            let comp = 0.3 / (0.3 * g).tanh();
            let k = self.k;
            for (s, x) in fr.iter_mut().take(2).enumerate() {
                let c = &mut self.chan[s];
                let v = if tape { (g * *x).tanh() * comp } else { *x };
                self.line[s].push(v + DENORM);
                let v = self.line[s].hermite(delay);
                let v = tpt(v, k.lp, &mut c.lp[0]);
                let v = tpt(v, k.lp, &mut c.lp[1]);
                c.hp = v - c.hp_prev + k.hp * c.hp;
                c.hp_prev = v;
                let w = self.rng.white();
                // En el vinilo, la mitad del ruido es común a los dos canales: el surco es uno.
                let n = level * k.noise(tape, c, if tape { w } else { std::f64::consts::FRAC_1_SQRT_2 * (common + w) });
                c.click += k.riaa[1] * (click - c.click);
                *x = duck * (c.hp + n + rumble + c.click);
            }
        }
    }

    fn reset(&mut self) {
        for p in [&mut self.age, &mut self.noise, &mut self.wow, &mut self.drive] {
            p.snap();
        }
        self.duck = Smoothed::new(1.0);
        if self.fs > 0.0 {
            self.enter();
        }
    }
}
