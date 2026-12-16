// Reproductor de la portada: la ventana principal de Kinamp, idéntica a la real. Todas sus piezas salen de
// player.webp, dibujada por el propio programa (test `player_sheet` de kinamp-app), y se colocan con
// las medidas del skin clásico (275×116). Suena intro.mp3, que no se descarga hasta pulsar play.
(() => {
  const box = document.querySelector(".kp");
  if (!box) return;
  const Z = 3, W = 275, H = 116, BARS = 19;
  const COLORS = ["#f05a3c", "#ef6940", "#ee7744", "#ed8648", "#ec954c", "#eba350", "#eab254", "#e9c158", "#dcc95d", "#c3ca64", "#aacb6a", "#92cc70", "#79cd77", "#60ce7d", "#48cf84", "#2fd08a"];
  const cv = box.querySelector("canvas"), g = cv.getContext("2d");
  const vol = box.querySelector(".vol"), pos = box.querySelector(".pos");
  const row = +box.dataset.row, len = +box.dataset.len;
  const still = matchMedia("(prefers-reduced-motion:reduce)").matches;
  const BTN = { prev: [16, 88, 23, 18], play: [39, 88, 23, 18], pause: [62, 88, 23, 18], stop: [85, 88, 23, 18], next: [108, 88, 22, 18], eject: [136, 89, 22, 16] };
  const audio = new Audio();
  audio.preload = "none";
  audio.volume = 0.7;
  let ctx, an, data, state = "stopped", down = "", held = null, raf = 0;
  const level = new Float32Array(BARS), peaks = new Float32Array(BARS);

  const img = new Image();
  // Copia de la hoja (x, y, ancho, alto) a (dx, dy), en unidades del skin.
  const put = (x, y, w, h, dx, dy, dw = w, dh = h) => g.drawImage(img, x * Z, y * Z, w * Z, h * Z, dx * Z, dy * Z, dw * Z, dh * Z);

  function spectrum() {
    if (an && state === "playing") {
      an.getByteFrequencyData(data);
      const hz = ctx.sampleRate / an.fftSize;
      for (let i = 0; i < BARS; i++) {
        // Bandas logarítmicas de 50 Hz a 16 kHz.
        const a = Math.floor((50 * Math.pow(320, i / BARS)) / hz), b = Math.max(a + 1, Math.floor((50 * Math.pow(320, (i + 1) / BARS)) / hz));
        let m = 0;
        for (let k = a; k < b && k < data.length; k++) m = Math.max(m, data[k]);
        level[i] = Math.max((m / 255) * 16, level[i] - 0.9);
        peaks[i] = Math.max(level[i], peaks[i] - 0.14);
      }
    } else if (state !== "paused") {
      for (let i = 0; i < BARS; i++) { level[i] = Math.max(0, level[i] - 0.9); peaks[i] = Math.max(0, peaks[i] - 0.4); }
    }
    for (let i = 0; i < BARS; i++) {
      const x = (24 + i * 4) * Z, base = 59 * Z;
      for (let py = Math.round((16 - level[i]) * Z); py < 16 * Z; py++) {
        g.fillStyle = COLORS[Math.min(15, Math.floor(py / Z))];
        g.fillRect(x, 43 * Z + py, 3 * Z, 1);
      }
      if (peaks[i] > 0.5) { g.fillStyle = "#d8e8f0"; g.fillRect(x, base - Math.round(peaks[i] * Z), 3 * Z, Z); }
    }
  }

  function draw(now) {
    raf = 0;
    const on = state !== "stopped";
    put(0, on ? H : 0, W, H, 0, 0);
    if (down) { const b = BTN[down]; put(b[0], 2 * H + b[1], b[2], b[3], b[0], b[1]); }
    // Estado y tiempo (en pausa parpadea).
    put(102, 26, 1, 14, 24, 26, 78, 14);
    put(state === "playing" ? 100 : state === "paused" ? 110 : 120, 348, 9, 9, 26, 28);
    if (on && !(state === "paused" && Math.floor(now / 500) % 2)) {
      const t = Math.floor(audio.currentTime), m = Math.floor(t / 60), s = t % 60;
      [Math.floor(m / 10), m % 10, Math.floor(s / 10), s % 10].forEach((d, i) => put(d * 9, 348, 9, 13, [48, 60, 78, 90][i], 26));
    }
    // Título: se desplaza sin fin, como en el programa.
    put(266, 26, 1, 8, 111, 26, 154, 8);
    g.save();
    g.beginPath(); g.rect(111 * Z, 27 * Z, 154 * Z, 6 * Z); g.clip();
    const off = still ? 0 : (now / 1000) * 25 % (len * 5);
    for (let i = Math.floor(off / 5); i * 5 < off + 154; i++) {
      const c = i % len;
      g.drawImage(img, (c % 55) * 5 * Z, (457 + row * 12 + Math.floor(c / 55) * 6) * Z, 5 * Z, 6 * Z, Math.round((111 + i * 5 - off) * Z), 27 * Z, 5 * Z, 6 * Z);
    }
    g.restore();
    spectrum();
    // Volumen: fondo liso, barra del color de su nivel y tirador.
    const v = vol.value / 100, f = Math.round(v * 27);
    put(174, 57, 1, 13, 107, 57, 67, 13);
    put((f % 4) * 68, 364 + Math.floor(f / 4) * 13, 68, 13, 107, 57);
    put(held === vol ? 222 : 205, 348, 14, 11, 107 + v * 54, 58);
    if (on) {
      const d = audio.duration || 0, p = held === pos ? pos.value / 1000 : d ? audio.currentTime / d : 0;
      put(held === pos ? 170 : 135, 348, 29, 10, 16 + p * 219, 72);
      if (held !== pos) pos.value = Math.round(p * 1000);
    }
    if (on || down || held || peaks.some((p) => p > 0) || (!still && visible)) kick();
  }
  const kick = () => { if (!raf && img.complete && img.naturalWidth) raf = requestAnimationFrame(draw); };
  // Fuera de la vista no se dibuja nada.
  let visible = true;
  new IntersectionObserver((e) => { visible = e[0].isIntersecting; if (visible) kick(); }).observe(box);

  function set(s) {
    state = s;
    pos.disabled = s === "stopped";
    if (s === "stopped") pos.value = 0;
    kick();
  }
  async function play() {
    if (!audio.src) audio.src = box.dataset.src;
    if (!ctx) {
      ctx = new (window.AudioContext || window.webkitAudioContext)();
      an = ctx.createAnalyser(); an.fftSize = 2048; an.smoothingTimeConstant = 0.5; an.minDecibels = -78; an.maxDecibels = -2;
      data = new Uint8Array(an.frequencyBinCount);
      ctx.createMediaElementSource(audio).connect(an); an.connect(ctx.destination);
    }
    if (ctx.state === "suspended") await ctx.resume();
    try { await audio.play(); } catch { return; /* bloqueado por el navegador */ }
    box.classList.add("started");
    set("playing");
  }
  const stop = () => { audio.pause(); if (audio.src) audio.currentTime = 0; set("stopped"); };
  const act = {
    play,
    pause: () => { if (state === "playing") { audio.pause(); set("paused"); } else if (state === "paused") play(); },
    stop,
    prev: () => { if (audio.src) audio.currentTime = 0; kick(); },
    next: stop,
  };
  for (const b of box.querySelectorAll("button,a")) {
    b.addEventListener("pointerdown", () => { down = b.className; kick(); });
    if (b.dataset.act) b.addEventListener("click", () => act[b.dataset.act]());
  }
  for (const r of [vol, pos]) r.addEventListener("pointerdown", () => { held = r; kick(); });
  for (const e of ["pointerup", "pointercancel"]) addEventListener(e, () => { down = ""; held = null; kick(); });
  vol.addEventListener("input", () => { audio.volume = vol.value / 100; kick(); });
  pos.addEventListener("change", () => { if (audio.duration) audio.currentTime = (pos.value / 1000) * audio.duration; kick(); });
  audio.addEventListener("ended", stop);
  // A los 10 s de escucha se despliegan las 5 funciones estrella.
  const reveal = document.querySelector(".reveal");
  audio.addEventListener("timeupdate", () => { if (reveal && audio.currentTime >= 10) reveal.classList.add("show"); });
  img.onload = kick;
  img.src = box.dataset.sheet;
})();
