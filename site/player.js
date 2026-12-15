// Mini reproductor de la portada: suena intro.mp3 (solo al pulsar ▶; nada se descarga antes)
// con un espectro en vivo como el de Kinamp. Sin dependencias.
(() => {
  const box = document.querySelector(".kp");
  if (!box) return;
  const audio = new Audio();
  audio.preload = "none";
  const src = box.dataset.src;
  const $ = (s) => box.querySelector(s);
  const time = $(".kp-time"), title = $(".kp-title span"), seek = $(".kp-seek"), knob = $(".kp-seek i"),
    cv = $("canvas"), g = cv.getContext("2d"), state = $(".kp-state");
  let ctx, an, data, raf = 0;
  const peaks = new Float32Array(19);

  const fmt = (s) => { s = Math.max(0, Math.floor(s || 0)); return String(Math.floor(s / 60)).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0"); };
  function ui() {
    time.textContent = fmt(audio.currentTime);
    const d = audio.duration || 0;
    const pc = d ? (audio.currentTime / d) * 100 : 0;
    knob.style.left = `calc(${pc}% - ${pc * 0.3}px)`;
    box.classList.toggle("playing", !audio.paused);
    state.textContent = audio.paused ? (audio.currentTime > 0 ? "❚❚" : "■") : "▶";
  }
  function bars() {
    const w = cv.width, h = cv.height, n = peaks.length, bw = Math.floor(w / n);
    g.clearRect(0, 0, w, h);
    g.fillStyle = "rgba(36,82,75,.55)";
    for (let y = 1; y < h; y += 2) for (let x = 0; x < w; x += 2) g.fillRect(x, y, 1, 1);
    if (an) {
      an.getByteFrequencyData(data);
      for (let i = 0; i < n; i++) {
        // Bandas logarítmicas, como el analizador de Kinamp.
        const a = Math.floor(Math.pow(data.length, i / n)), b = Math.max(a + 1, Math.floor(Math.pow(data.length, (i + 1) / n)));
        let m = 0;
        for (let k = a; k < b && k < data.length; k++) m = Math.max(m, data[k]);
        const v = audio.paused ? 0 : m / 255;
        peaks[i] = Math.max(v, peaks[i] - 0.02);
        const bh = Math.round(v * h);
        const grd = g.createLinearGradient(0, h, 0, 0);
        grd.addColorStop(0, "#2fd08a"); grd.addColorStop(0.5, "#e8c85a"); grd.addColorStop(1, "#f05a3c");
        g.fillStyle = grd;
        g.fillRect(i * bw, h - bh, bw - 1, bh);
        g.fillStyle = "#e9efef";
        g.fillRect(i * bw, h - Math.round(peaks[i] * h) - 1, bw - 1, 1);
      }
    }
    ui();
    if (!audio.paused || peaks.some((p) => p > 0)) raf = requestAnimationFrame(bars); else raf = 0;
  }
  function kick() { if (!raf) raf = requestAnimationFrame(bars); }
  async function play() {
    if (!audio.src) audio.src = src;
    if (!ctx) {
      ctx = new (window.AudioContext || window.webkitAudioContext)();
      an = ctx.createAnalyser(); an.fftSize = 1024; an.smoothingTimeConstant = 0.6;
      data = new Uint8Array(an.frequencyBinCount);
      ctx.createMediaElementSource(audio).connect(an); an.connect(ctx.destination);
    }
    if (ctx.state === "suspended") await ctx.resume();
    try { await audio.play(); } catch (e) { /* bloqueado por el navegador */ }
    box.classList.add("started");
    kick();
  }
  const act = {
    play,
    pause: () => { audio.paused ? play() : audio.pause(); },
    stop: () => { audio.pause(); audio.currentTime = 0; ui(); kick(); },
    prev: () => { audio.currentTime = 0; ui(); },
    next: () => { act.stop(); },
  };
  box.querySelectorAll("[data-act]").forEach((b) => b.addEventListener("click", () => act[b.dataset.act]()));
  seek.addEventListener("click", (e) => {
    if (!audio.duration) return;
    const r = seek.getBoundingClientRect();
    audio.currentTime = ((e.clientX - r.left) / r.width) * audio.duration;
    ui();
  });
  audio.addEventListener("ended", () => { ui(); kick(); });
  // A los 10 s de escucha se despliegan las 5 funciones estrella.
  const reveal = document.querySelector(".reveal");
  audio.addEventListener("timeupdate", () => {
    ui();
    if (reveal && audio.currentTime >= 10) reveal.classList.add("show");
  });
  title.textContent = box.dataset.title;
  bars();
})();
