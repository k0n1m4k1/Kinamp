//! Cadena de efectos DSP (plugins `dsp_*`), después del EQ y antes de la salida, la
//! grabación y el visualizador (se ve y se graba lo que se oye).
//!
//! - Orden = el de la configuración; cada módulo se activa/desactiva con un fundido de
//!   `FADE_MS` alineado con su latencia (sin clics ni ecos).
//! - Módulos desactivados no se llaman: con todo apagado la salida es bit a bit la entrada.
//! - Parámetros en vivo ([`Chain::set_param`]): el efecto suaviza internamente.
//! - Nada compensa el nivel: si un efecto sube el volumen, suena más fuerte.
//! - Limitador de seguridad al final, solo con algún efecto o el EQ activos: evita el recorte en
//!   seco a 0 dBFS. Cuenta con el volumen, que se aplica después: a media voz no hay nada que
//!   limitar ([`Chain::set_volume`]).

use kinamp_core::{DspEffect, PluginRegistry};

/// Módulo de la cadena tal como se guarda en la configuración.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DspSlot {
    /// "plugin/módulo", p. ej. "dsp_koni/crossfeed".
    pub key: String,
    pub enabled: bool,
    /// Parámetros (clave, valor) aplicados al crear la instancia.
    pub params: Vec<(String, String)>,
}

const FADE_MS: f64 = 20.0;
/// Techo del limitador por defecto y su recuperación.
pub const LIM_CEIL_DB: f64 = -0.3;
const LIM_RELEASE_MS: f64 = 80.0;

/// Limitador de picos sin latencia: ganancia común a todos los canales; baja al instante lo
/// justo para no pasar del techo y se recupera con `LIM_RELEASE_MS`. No actúa (ganancia 1)
/// mientras la señal no llega al techo.
struct Limiter {
    gain: f64,
    rel: f64,
    /// Techo (amplitud) a la salida; `None` = apagado.
    ceil: Option<f64>,
    /// Volumen que aplicará la salida.
    vol: f64,
}

fn db(v: f64) -> f64 {
    10f64.powf(v / 20.0)
}

impl Default for Limiter {
    fn default() -> Self {
        Limiter { gain: 1.0, rel: 0.0, ceil: Some(db(LIM_CEIL_DB)), vol: 1.0 }
    }
}

impl Limiter {
    fn prepare(&mut self, rate: u32) {
        self.rel = (-1.0 / (LIM_RELEASE_MS * 0.001 * f64::from(rate.max(1)))).exp();
        self.gain = 1.0;
    }

    fn run(&mut self, buf: &mut [f64], ch: usize) {
        let Some(ceil) = self.ceil.map(|c| c / self.vol) else { return };
        for fr in buf.chunks_exact_mut(ch.max(1)) {
            let peak = fr.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            self.gain = 1.0 - (1.0 - self.gain) * self.rel;
            if peak * self.gain > ceil {
                self.gain = ceil / peak;
            }
            if self.gain < 1.0 {
                fr.iter_mut().for_each(|v| *v *= self.gain);
            }
        }
    }
}

struct Slot {
    key: String,
    fx: Box<dyn DspEffect>,
    enabled: bool,
    /// Fundido en curso: (frames hechos, total, hacia activado).
    fade: Option<(u64, u64, bool)>,
    /// Últimos `latency` frames de entrada (señal seca alineada con la húmeda en fundidos). Se
    /// mantiene mientras el efecto suena, para que al quitarlo la señal seca sea la reciente.
    hist: Vec<f64>,
    hist_pos: usize,
}

impl Slot {
    fn running(&self) -> bool {
        self.enabled || self.fade.is_some()
    }

    /// Guarda `x` en el historial seco de `lat` muestras y devuelve la de hace `lat`.
    fn delayed(&mut self, x: f64, lat: usize) -> f64 {
        if self.hist.len() != lat {
            self.hist = vec![0.0; lat];
            self.hist_pos = 0;
        }
        let d = self.hist[self.hist_pos];
        self.hist[self.hist_pos] = x;
        self.hist_pos = (self.hist_pos + 1) % lat;
        d
    }
}

#[derive(Default)]
pub struct Chain {
    slots: Vec<Slot>,
    rate: u32,
    ch: usize,
    a: Vec<f64>,
    b: Vec<f64>,
    wet: Vec<f64>,
    lim: Limiter,
}

impl Chain {
    /// Limitador final: techo en dBFS, o `None` para quitarlo.
    pub fn set_limiter(&mut self, ceil_db: Option<f64>) {
        self.lim.ceil = ceil_db.map(|v| db(v.clamp(-12.0, 0.0)));
        if ceil_db.is_none() {
            self.lim.gain = 1.0;
        }
    }

    /// Volumen que la salida aplicará después (1 si se graba o se convierte a disco). Como mucho
    /// se cuenta con 12 dB, para que subirlo de golpe no encuentre picos enormes en el búfer.
    pub fn set_volume(&mut self, v: f64) {
        self.lim.vol = v.clamp(0.25, 1.0);
    }

    /// Solo el limitador, para la salida del EQ sin efectos.
    pub fn limit(&mut self, buf: &mut [f64]) {
        self.lim.run(buf, self.ch);
    }

    /// Rehace la cadena conservando las instancias existentes (misma clave): un cambio de
    /// orden o de activación no corta colas ni estados.
    pub fn configure(&mut self, slots: &[DspSlot], reg: &PluginRegistry) -> Vec<String> {
        let mut errors = Vec::new();
        let mut old = std::mem::take(&mut self.slots);
        for s in slots {
            let existing = old.iter().position(|o| o.key == s.key).map(|i| old.remove(i));
            let mut slot = match existing {
                Some(x) => x,
                None => match reg.create_effect(&s.key) {
                    Some(mut fx) => {
                        if self.rate > 0 {
                            fx.prepare(self.rate, self.ch);
                        }
                        for (k, v) in &s.params {
                            fx.set(k, v);
                        }
                        Slot { key: s.key.clone(), fx, enabled: false, fade: None, hist: Vec::new(), hist_pos: 0 }
                    }
                    None => {
                        if s.enabled {
                            errors.push(format!("efecto {} no disponible (plugin ausente o desactivado)", s.key));
                        }
                        continue;
                    }
                },
            };
            if s.enabled != slot.enabled {
                slot.enabled = s.enabled;
                if s.enabled && slot.fade.is_none() {
                    slot.fx.reset();
                }
                // Sin audio preparado todavía: el cambio es inmediato.
                slot.fade = (self.rate > 0).then(|| (0, ((FADE_MS / 1000.0) * self.rate as f64) as u64, s.enabled));
            }
            self.slots.push(slot);
        }
        errors
    }

    pub fn set_param(&mut self, key: &str, k: &str, v: &str) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.key == key) {
            s.fx.set(k, v);
        }
    }

    pub fn prepare(&mut self, rate: u32, ch: usize) {
        if rate == self.rate && ch == self.ch {
            return;
        }
        self.rate = rate;
        self.ch = ch;
        self.lim.prepare(rate);
        for s in &mut self.slots {
            s.fx.prepare(rate, ch);
            s.hist.clear();
            s.hist_pos = 0;
            if let Some(f) = s.fade.as_mut() {
                f.1 = ((FADE_MS / 1000.0) * rate as f64) as u64;
            }
        }
    }

    /// Hay algún efecto sonando (afecta al dither y a la ruta bit a bit).
    pub fn is_active(&self) -> bool {
        self.slots.iter().any(Slot::running)
    }

    /// Frames retenidos por la cadena (lookahead) para las fronteras de pista.
    pub fn pending_frames(&self) -> u64 {
        self.slots.iter().filter(|s| s.running()).map(|s| s.fx.latency_frames()).sum()
    }

    pub fn reset(&mut self) {
        self.lim.gain = 1.0;
        for s in &mut self.slots {
            s.fx.reset();
            s.hist.clear();
            s.hist_pos = 0;
            if let Some((_, _, on)) = s.fade.take() {
                s.enabled = on;
            }
        }
    }

    /// Procesa `input` y añade el resultado a `out`.
    pub fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        if !self.is_active() || self.ch == 0 {
            out.extend_from_slice(input);
            return;
        }
        let ch = self.ch;
        let mut a = std::mem::take(&mut self.a);
        let mut b = std::mem::take(&mut self.b);
        let mut wet = std::mem::take(&mut self.wet);
        a.clear();
        a.extend_from_slice(input);
        for s in self.slots.iter_mut().filter(|s| s.running()) {
            b.clear();
            match s.fade {
                None => {
                    s.fx.process(&a, &mut b);
                    let lat = s.fx.latency_frames() as usize * ch;
                    if lat > 0 {
                        for &x in a.iter() {
                            s.delayed(x, lat);
                        }
                    }
                }
                Some((done, total, to_on)) => {
                    wet.clear();
                    s.fx.process(&a, &mut wet);
                    let lat = s.fx.latency_frames() as usize * ch;
                    let frames = a.len() / ch;
                    let n = (wet.len() / ch).min(frames);
                    let total = total.max(1);
                    for f in 0..n {
                        let g = ((done + f as u64) as f64 / total as f64).min(1.0);
                        let g = if to_on { g } else { 1.0 - g };
                        for c in 0..ch {
                            let x = a[f * ch + c];
                            // Señal seca retrasada `lat` muestras (alineada con la húmeda).
                            let dry = if lat == 0 { x } else { s.delayed(x, lat) };
                            b.push(dry * (1.0 - g) + wet[f * ch + c] * g);
                        }
                    }
                    let d = done + n as u64;
                    s.fade = if d >= total { None } else { Some((d, total, to_on)) };
                    if s.fade.is_none() && !to_on {
                        s.fx.reset();
                        s.hist.clear();
                    }
                }
            }
            std::mem::swap(&mut a, &mut b);
        }
        self.lim.run(&mut a, ch);
        out.extend_from_slice(&a);
        self.a = a;
        self.b = b;
        self.wet = wet;
    }

    /// Fin de stream: entrega las colas (reverb, lookahead), cada una pasando por los
    /// efectos posteriores.
    pub fn finish(&mut self, input: &[f64], out: &mut Vec<f64>) {
        if !self.is_active() {
            out.extend_from_slice(input);
            return;
        }
        let mut cur = input.to_vec();
        for s in self.slots.iter_mut().filter(|s| s.running()) {
            let mut o = Vec::with_capacity(cur.len());
            s.fx.process(&cur, &mut o);
            s.fx.tail(&mut o);
            s.fade = None;
            cur = o;
        }
        self.lim.run(&mut cur, self.ch);
        out.extend_from_slice(&cur);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinamp_core::{DspModuleInfo, DspPlugin};
    use std::sync::Arc;

    /// Efecto de prueba: ganancia ×g con `lat` frames de retardo.
    struct Gain {
        g: f64,
        lat: usize,
        ch: usize,
        q: std::collections::VecDeque<f64>,
    }
    impl DspEffect for Gain {
        fn prepare(&mut self, _r: u32, ch: usize) {
            self.ch = ch;
            self.reset();
        }
        fn set(&mut self, k: &str, v: &str) {
            if k == "g" {
                self.g = v.parse().unwrap();
            }
        }
        fn process(&mut self, i: &[f64], o: &mut Vec<f64>) {
            for &x in i {
                self.q.push_back(x * self.g);
                o.push(self.q.pop_front().unwrap());
            }
        }
        fn latency_frames(&self) -> u64 {
            self.lat as u64
        }
        fn tail(&mut self, o: &mut Vec<f64>) {
            o.extend(self.q.drain(..));
            self.reset();
        }
        fn reset(&mut self) {
            self.q = std::iter::repeat_n(0.0, self.lat * self.ch).collect();
        }
    }
    struct P;
    impl DspPlugin for P {
        fn id(&self) -> &'static str {
            "dsp_t"
        }
        fn name(&self) -> &'static str {
            "t"
        }
        fn modules(&self) -> Vec<DspModuleInfo> {
            Vec::new()
        }
        fn create(&self, m: &str) -> Option<Box<dyn DspEffect>> {
            let lat = if m == "lat" { 10 } else { 0 };
            Some(Box::new(Gain { g: 0.5, lat, ch: 2, q: Default::default() }))
        }
    }

    fn reg() -> PluginRegistry {
        let mut r = PluginRegistry::default();
        r.add_dsp(Arc::new(P));
        r
    }

    fn slot(key: &str, on: bool) -> DspSlot {
        DspSlot { key: key.into(), enabled: on, params: vec![] }
    }

    #[test]
    fn all_off_is_bit_exact() {
        let mut c = Chain::default();
        c.prepare(48_000, 2);
        c.configure(&[slot("dsp_t/a", false)], &reg());
        let x: Vec<f64> = (0..2000).map(|i| (i as f64 * 0.37).sin() * 0.3).collect();
        let mut o = Vec::new();
        c.process(&x, &mut o);
        assert_eq!(o, x);
        assert!(!c.is_active());
    }

    #[test]
    fn fade_in_is_smooth_and_reaches_wet() {
        let mut c = Chain::default();
        c.prepare(48_000, 2);
        c.configure(&[slot("dsp_t/a", false)], &reg());
        c.configure(&[slot("dsp_t/a", true)], &reg());
        // 0,8: por debajo del techo del limitador (no actúa).
        let x = vec![0.8; 2 * 4800];
        let mut o = Vec::new();
        c.process(&x, &mut o);
        // 20 ms a 48 kHz = 960 frames de rampa de 0,8 a 0,4; después ×0,5 exacto.
        let max_step = o.chunks(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        assert!(max_step < 1e-3, "salto {max_step}");
        assert_eq!(o[2 * 1000], 0.4);
        assert!((o[0] - 0.8).abs() < 1e-3);
    }

    #[test]
    fn latency_alignment_during_fade() {
        // Impulso durante el fundido de un efecto con 10 frames de latencia: seco y húmedo
        // llegan en el mismo frame (sin eco).
        let mut c = Chain::default();
        c.prepare(1000, 1);
        c.configure(&[slot("dsp_t/lat", false)], &reg());
        c.configure(&[slot("dsp_t/lat", true)], &reg());
        let mut x = vec![0.0; 40];
        x[5] = 1.0;
        let mut o = Vec::new();
        c.process(&x, &mut o);
        let nz: Vec<usize> = o.iter().enumerate().filter(|(_, v)| v.abs() > 1e-12).map(|(i, _)| i).collect();
        assert_eq!(nz, vec![15], "{o:?}");
        assert_eq!(c.pending_frames(), 10);
    }

    /// Quitar un efecto con latencia tras un rato sonando: la señal seca del fundido es la entrada
    /// reciente (no ceros ni muestras viejas), así que una señal constante sigue constante.
    #[test]
    fn disabling_delayed_effect_keeps_constant_audio() {
        let mut c = Chain::default();
        c.prepare(1000, 1);
        c.configure(&[slot("dsp_t/lat", true)], &reg());
        c.reset(); // sin fundido de entrada
        c.set_param("dsp_t/lat", "g", "1.0");
        let mut o = Vec::new();
        c.process(&[0.25; 100], &mut o);
        assert!(o[10..].iter().all(|v| *v == 0.25), "{o:?}");
        c.configure(&[slot("dsp_t/lat", false)], &reg()); // fundido de 20 frames
        o.clear();
        c.process(&[0.25; 100], &mut o);
        assert!(o.iter().all(|v| (*v - 0.25).abs() < 1e-12), "{o:?}");
        assert!(!c.is_active());
    }

    #[test]
    fn params_live_and_order_preserves_instances() {
        let mut c = Chain::default();
        c.prepare(48_000, 1);
        c.configure(&[slot("dsp_t/a", true), slot("dsp_t/b", true)], &reg());
        c.reset(); // sin fundidos
        c.set_param("dsp_t/b", "g", "2.0");
        let mut o = Vec::new();
        c.process(&[0.5], &mut o);
        assert_eq!(o, vec![0.5]); // 0,5 × 2,0
        c.configure(&[slot("dsp_t/b", true), slot("dsp_t/a", true)], &reg());
        o.clear();
        c.process(&[0.5], &mut o);
        assert_eq!(o, vec![0.5]); // la instancia de b conserva g = 2,0
    }

    #[test]
    fn limiter_caps_peaks_only_when_needed() {
        let mut c = Chain::default();
        c.prepare(48_000, 1);
        c.configure(&[slot("dsp_t/b", true)], &reg());
        c.reset();
        c.set_param("dsp_t/b", "g", "2.0");
        // 0,4 × 2 = 0,8: intacto. 0,9 × 2 = 1,8: limitado al techo.
        let mut o = Vec::new();
        c.process(&[0.4; 10], &mut o);
        assert!(o.iter().all(|v| *v == 0.8));
        o.clear();
        c.process(&[0.9; 10], &mut o);
        assert!(o.iter().all(|v| *v <= db(LIM_CEIL_DB) + 1e-12), "{o:?}");
        // Otro techo, y sin limitador.
        for (ceil, max) in [(Some(-6.0), db(-6.0)), (None, 1.8)] {
            c.set_limiter(ceil);
            o.clear();
            c.process(&[0.9; 10], &mut o);
            assert!(o.iter().all(|v| (*v - max).abs() < 1e-12), "{ceil:?}: {o:?}");
        }
        // A medio volumen, 1,8 sale a 0,9: no hay nada que limitar. A volumen 1, sí.
        c.set_limiter(Some(LIM_CEIL_DB));
        for (vol, max) in [(0.5, 1.8), (1.0, db(LIM_CEIL_DB))] {
            c.set_volume(vol);
            o.clear();
            c.process(&[0.9; 10], &mut o);
            assert!(o.iter().all(|v| (*v - max).abs() < 1e-12), "{vol}: {o:?}");
        }
    }

    #[test]
    fn finish_flushes_tails_through_later_effects() {
        let mut c = Chain::default();
        c.prepare(1000, 1);
        c.configure(&[slot("dsp_t/lat", true), slot("dsp_t/a", true)], &reg());
        c.reset();
        let mut o = Vec::new();
        c.process(&[1.0; 5], &mut o);
        assert!(o.iter().all(|v| *v == 0.0));
        let mut t = Vec::new();
        c.finish(&[], &mut t);
        // Las 5 muestras retenidas salen ×0,5 (lat) ×0,5 (a).
        assert_eq!(&t[5..10], &[0.25; 5]);
    }
}
