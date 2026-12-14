# opus-decoder 0.1.1 — parche de Kinamp

Origen: crates.io `opus-decoder` 0.1.1 (git 82fe31d5, `crates/opus-decoder`), licencia
`MIT OR Apache-2.0` según su `Cargo.toml`. El paquete publicado **no incluye ficheros
LICENSE***, así que aquí no hay ninguno que conservar. Se usa vía
`[patch.crates-io]` en el `Cargo.toml` raíz.

Medidas: release, Windows 11, `kinamp_bench.rs` (copia del ejemplo temporal usado; para
repetirlas, copiarlo a `crates/plugins/in_ogg/examples/opus_bench.rs` y ejecutar
`cargo run --release -p in_ogg --example opus_bench -- 21`). Mediana de N decodificaciones
completas a través de `in_ogg` (incluye demux de Symphonia y conversión a f64).

## Cambios

| # | Fichero | Cambio | Efecto medido |
|---|---------|--------|---------------|
| 1 | `celt/kiss_fft.rs`, `celt/mdct.rs` | La FFT N/4 del MDCT inverso era una DFT O(n²) con `sin_cos` f64 por término (`flat_fft_forward`). Ahora `FftPlan`: FFT mixed radix 2/3/4/5 (480 = 4·4·2·3·5), DIT al estilo kiss_fft, permutación de dígitos y twiddles (f64→f32) precalculados una vez por tamaño (60/120/240/480). La pre-rotación escribe directamente en la posición permutada; buffer de trabajo en pila. Pre/post-rotación y ventana sin cambios aritméticos. Quitados los bloques de traza muertos (`lm0_trace = false`, etc.). | Perfil base: FFT = 96,8 % del tiempo. Estéreo ×3,5 → ×145. Precisión (error máx / √n frente a DFT exacta f64, n = 480): 0.1.1 3,3e-4, nueva 7,0e-7. La DFT de 0.1.1 usaba π **f32** promovido a f64, de ahí su error. Error RMS frente a libopus en tone.opus: −113,1 → −132,4 dBFS. |
| 2 | `lib.rs`, `celt/mod.rs`, `celt/bands.rs` | 24 aperturas `OpenOptions::new().create(true).append(true).open("/Users/tadeusz/Opus/Rasopus/.cursor/debug-*.log")`, varias **incondicionales** en cada trama CELT, pasan por `kinamp_debug_log_disabled()`, que devuelve `Err` sin tocar el disco; el compilador elimina los bloques. | Tras el cambio 1: 49,9 % del tiempo, una llamada al sistema fallida por trama. Si la ruta existiera (en Windows `C:\Users\tadeusz\...`), escribiría logs. ×145 → ×279. |
| 3 | `celt/cwrs.rs`, `celt/vq.rs` | Decodificación PVQ (CWRS): 0.1.1 recalculaba la fila U(n,·) por banda (O(n·k)), con un `uprev` por dimensión y 2 `Vec`. Ahora usa una tabla U(m,i) mod 2³² (m ≤ 176, i ≤ 130; 92,7 KB en heap, `OnceLock`) con la misma recurrencia y aritmética envolvente, más los pulsos en pila. Fuera de rango vuelve a la vía antigua. | `cwrs_decode` 31,6 % del perfil. ×279 → ×396. Salida **idéntica bit a bit** en los 7 fixtures; test `table_cwrsi_matches_0_1_1`: 7 864 960 casos idénticos (exhaustivo n,k ≤ 12 + muestreo hasta n = 176, k = 129). |
| 4 | `celt/vq.rs`, `celt/bands.rs` | **Bug** `extract_collapse_mask`: `u8` con `1 << i` e i ≥ 8 → pánico con overflow-checks (`vq.rs:118`). En release, `1u8 << 8` daba 1 (bit equivocado, no 0). Ahora `u32` y `1u32 << i`, como el `unsigned` de libopus. | 10 llamadas con b > 8 en una pasada por los 7 fixtures. Salida antes/después **idéntica bit a bit** en los 7, porque los bits ≥ 8 no llegan a la salida en estos ficheros. Los tests `opus_barrido`, `opus_51_orden_wave` y `opus_seek_barrido` pasan ya en debug. |
| 5 | `celt/bands.rs` | `(de)interleave_hadamard`: buffer temporal en pila (≤ 176) en vez de `Vec` por llamada. | Asignaciones por paquete en clicks.opus: 155 → 78; tiempo de clicks.opus 13,20 → 12,31 ms (−7 %). En los demás fixtures, dentro del ruido. |
| 6 | `kprof.rs` + marcas | Cronometraje por sección solo con `RUSTFLAGS="--cfg kinamp_opus_prof"` (vuelca el acumulado al soltar cada `OpusDecoder`). Sin el cfg, son ZST/no-op (coste cero). | — |
| 7 | `Cargo.toml` | Quitados los `[[test]]` (necesitan `testdata/opus_testvectors`, que no viene en el paquete) y la dev-dependency `criterion`. `check-cfg` para `kinamp_opus_prof`. | — |

## Resultado (release, mediana de 21)

| Fixture | 0.1.1 | parche | % núcleo antes → después | seek+primer read antes → después |
|---|---|---|---|---|
| tone.opus (estéreo) | ×3,5 | ×413–418 | 28,2 → 0,24 % | 96,2 → 0,71 ms |
| tone51.opus (5.1) | ×1,2 | ×132–136 | 84,7 → 0,74 % | 289,9 → 2,11 ms |
| tone_mono.opus | ×7,0 | ×796–823 | 14,3 → 0,12 % | 48,3 → 0,37 ms |
| clicks.opus | ×4,1 | ×307–310 | 24,3 → 0,32 % | 80,6 → 1,01 ms |
| chirp.opus | ×3,5 | ×361–365 | 28,5 → 0,27 % | 96,1 → 0,79 ms |

`target/release/in_ogg.dll`: 2 166 272 → 2 151 936 bytes (−14 336 B).

Perfil final (`kinamp_opus_prof`, todos los fixtures): bandas/PVQ 52 %, síntesis IMDCT
16 % (FFT 10 %), deénfasis + i16 15 %, energía/asignación 5 %, SILK 3 %.

## Descartado (medido)

- `rustfft` 6.4.1 en lugar de `FftPlan`: FFT de 480 puntos en 396–458 ns frente a 2,27 µs.
  Decodificación: tone ×404 → ×468, tone51 ×136 → ×144, chirp ×364 → ×384. Coste:
  `in_ogg.dll` +314 KB (+14,6 %), 7 crates más en el DLL (rustfft, num-complex, num-traits, num-integer, primal-check, strength_reduce, transpose) y `unsafe` (SIMD) en la ruta de
  decodificación de un crate `forbid(unsafe_code)`. Diferencia de salida con `FftPlan`:
  ≤ 1 LSB. Ganancia absoluta: ≈ 0,04 puntos de un núcleo. No compensa.
- `FftPlan` con twiddles contiguos por etapa: 480 → 2,06 µs (−11 %), 240 y 60 más
  lentos. Dentro del ruido; no se incorpora.
- `float_to_i16` con trunc + fracción: idéntico en los 2³² patrones f32, pero 5,3 frente a
  1,9 ns/muestra. Más lento; descartado.

## No corregido

- `OpusMultistreamDecoder` lee el tamaño auto-delimitado como prefijo del sub-paquete
  (RFC 6716 ap. B lo sitúa tras el TOC). Corregirlo exige reconstruir cada sub-paquete
  (copia) y reescribir el parser de los códigos 0–3; no es trivial. Kinamp lo sortea en
  `in_symphonia_common/src/opus.rs`.
- La salida interna sigue siendo i16, con suelo de −101 dBFS (cuantización de i16) y
  recorte antes de la ganancia. Una vía f32 exige tocar `write_output_channel_i16`, la
  mezcla SILK/CELT en i16 (`lib.rs`), PLC y multistream. No es barata; no se hace.
