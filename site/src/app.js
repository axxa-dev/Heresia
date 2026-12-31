"use strict";
// Shared page controls. No cookies, no requests, no third-party code, and nothing kept in the browser.
// Each part below finds its own elements and does nothing without them; one failing never stops the others.
const root = document.documentElement;
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const parts = [];

// The Ko-fi button plays its scene while it is in sight and motion is welcome: the row of blades, all of one height,
// and the one that refuses. The same as in the application (settings_view/about/support.rs), numbers included.
parts.push(() => {
  const button = document.querySelector("a.kofi");
  const still = button?.querySelector("svg");
  if (!still) return;
  const canvas = document.createElement("canvas");
  const pen = canvas.getContext("2d");
  if (!pen) return;
  canvas.setAttribute("aria-hidden", "true");
  canvas.hidden = true;
  still.after(canvas);
  const ROUND = 7.6, REFUSES = .7, PASSES = .11, ORDERED = 5.2, LAST = 6.5, PITCH = 13, WIDE = 6, HEAD = 11, EMBERS = 14;
  const FLOOR = 79, TALLEST = 64, HIGH = 98;
  const seed = Math.floor(Math.random() * 997);
  const style = getComputedStyle(root);
  const channels = name => {
    pen.fillStyle = style.getPropertyValue(name).trim();
    return pen.fillStyle.match(/[0-9a-f]{2}/gi).map(part => parseInt(part, 16));
  };
  const surface = channels("--sunk"), text = channels("--text"), accent = channels("--accent");
  const mixed = (a, b, part) => a.map((one, at) => one * part + b[at] * (1 - part));
  const ink = color => "rgb(" + color.map(Math.round).join(" ") + ")";
  const within = (value, low, high) => Math.min(high, Math.max(low, value));
  const eased = part => { part = within(part, 0, 1); return part * part * (3 - 2 * part); };
  const part = value => value - Math.floor(value);
  const lit = light => mixed(text, mixed(accent, surface, .24 + .76 * Math.min(1, light / .7)), within((light - .7) / .3, 0, 1) * .7);
  let wide = 0, frame = 0, began = 0, seen = false;

  const paint = seconds => {
    const round = Math.floor(seconds / ROUND) + seed;
    const now = seconds % ROUND;
    const chance = index => part(Math.sin(index * 12.99 + round * 7.23) * 437.58);
    const count = Math.floor(wide / PITCH);
    pen.clearRect(0, 0, wide, HIGH);
    if (count < 5) return;
    const from = (wide - count * PITCH + PITCH - WIDE) / 2;
    const heretic = Math.floor((.22 + .56 * chance(977)) * count);
    for (let index = 0; index < count; index++) {
      const far = Math.abs(index - heretic);
      const since = now - REFUSES - far * PASSES;
      const ends = far ? LAST - .3 - (LAST - .3 - ORDERED) * far / count : LAST;
      const bows = 1 - eased((now - ends) / .6);
      const raised = eased(since / .35) * bows;
      const sprung = since > 0 ? 1 - Math.exp(-4.5 * since) * Math.cos(8 * since) : 0;
      const own = far ? .44 + .38 * chance(index) + .05 * Math.sin(now * (1.6 + 2.4 * chance(index + 100))) : 1;
      const high = (.34 + (own - .34) * sprung * bows) * TALLEST;
      const light = raised * (far ? .5 + .5 * Math.exp(-2.2 * Math.max(0, since)) : 1);
      const x = from + index * PITCH, shoulder = FLOOR - high + Math.min(HEAD * raised, high);
      const point = x + (index < heretic ? WIDE : index > heretic ? 0 : WIDE / 2);
      const color = lit(light);
      pen.fillStyle = ink(color);
      pen.beginPath();
      pen.moveTo(x, FLOOR); pen.lineTo(x, shoulder); pen.lineTo(point, FLOOR - high);
      pen.lineTo(x + WIDE, shoulder); pen.lineTo(x + WIDE, FLOOR);
      pen.fill();
      pen.fillStyle = ink(mixed(color, surface, .22));
      pen.fillRect(x, FLOOR + 2, WIDE, high * .16);
    }
    const x = from + heretic * PITCH + WIDE / 2;
    for (let index = 0; index < EMBERS; index++) {
      const lasts = 1.1 + .9 * chance(index + 200);
      const first = REFUSES + .15 + lasts * chance(index + 300);
      const age = now - first;
      if (age < 0 || first + Math.floor(age / lasts) * lasts > LAST) continue;
      const gone = part(age / lasts), side = chance(index + 400) - .5;
      const size = 3.2 * (1 - gone) + .6;
      pen.fillStyle = ink(mixed(lit(1 - .4 * gone), surface, 1 - gone));
      pen.beginPath();
      pen.arc(x + side * 58 * gone + 3 * Math.sin(age * 5 + index), FLOOR - TALLEST + 8 - 26 * gone - 20 * Math.abs(side) * gone, size / 2, 0, 7);
      pen.fill();
    }
  };
  const fit = () => {
    const scale = Math.min(3, devicePixelRatio || 1);
    wide = canvas.clientWidth;
    canvas.width = Math.round(wide * scale);
    canvas.height = Math.round(HIGH * scale);
    pen.setTransform(scale, 0, 0, scale, 0, 0);
  };
  const step = time => {
    began ||= time;
    if (canvas.clientWidth !== wide) fit();
    paint((time - began) / 1000);
    frame = requestAnimationFrame(step);
  };
  const follow = () => {
    const plays = seen && !calm.matches;
    if (!calm.matches === canvas.hidden) {
      canvas.hidden = calm.matches;
      still.style.display = calm.matches ? "" : "none";
    }
    if (plays && !frame) frame = requestAnimationFrame(step);
    if (!plays && frame) { cancelAnimationFrame(frame); frame = 0; }
  };
  calm.addEventListener("change", follow);
  new IntersectionObserver(([entry]) => { seen = entry.isIntersecting; follow(); }).observe(button);
});

// Filter only local markup. No search terms or extension data leave the page.
parts.push(() => {
  const query = document.getElementById("catalog-query");
  if (!query) return;
  const list = document.getElementById("catalog-list");
  const kind = document.getElementById("catalog-kind");
  const sort = document.getElementById("catalog-sort");
  const cards = [...list.querySelectorAll("[data-extension]")].map(card => ({
    card, text: card.textContent.toLowerCase(), name: card.querySelector("h3").textContent,
    size: card.dataset.size ? Number(card.dataset.size) : Infinity,
  }));
  const filter = () => {
    const terms = query.value.toLowerCase().trim().split(/\s+/);
    let count = 0;
    for (const {card, text} of cards) {
      card.hidden = (kind.value && card.dataset.extension !== kind.value) || !terms.every(term => text.includes(term));
      if (!card.hidden) count++;
    }
    document.getElementById("catalog-empty").hidden = count !== 0;
    document.getElementById("catalog-count").textContent = count + " of " + cards.length + " shown";
  };
  const order = () => {
    cards.sort((a, b) => (sort.value === "size" && a.size - b.size) || a.name.localeCompare(b.name, "en"));
    list.append(...cards.map(entry => entry.card));
  };
  query.closest(".catalog-search").hidden = false;
  query.addEventListener("input", filter);
  kind.addEventListener("change", filter);
  sort.addEventListener("change", order);
  document.getElementById("catalog-reset").addEventListener("click", () => {
    query.value = kind.value = "";
    filter();
    query.focus();
  });
  order();
  filter();
});

// The menu of a narrow screen.
parts.push(() => {
  const button = document.querySelector(".menu");
  const nav = document.getElementById("nav");
  if (!button || !nav) return;
  const show = (open) => {
    nav.classList.toggle("open", open);
    button.setAttribute("aria-expanded", String(open));
  };
  button.addEventListener("click", () => show(!nav.classList.contains("open")));
  nav.addEventListener("click", () => show(false));
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !nav.classList.contains("open")) return;
    show(false);
    button.focus();
  });
});

// The first page's picture moves by its style alone; the document says when it may: `paused` while the page is hidden or after
// Pause, `unseen` while the picture is scrolled away. No IntersectionObserver: while one waits, Chromium wakes this thread at
// every frame in which something moves.
parts.push(() => {
  const art = document.querySelector(".art");
  const button = document.getElementById("motion");
  let stopped = false;
  const state = () => root.classList.toggle("paused", stopped || document.hidden);
  button?.addEventListener("click", () => {
    stopped = !stopped;
    button.title = `${stopped ? "Resume" : "Pause"} background animation`;
    button.setAttribute("aria-label", button.title);
    button.querySelector("path").setAttribute("d", stopped ? "M4 2l9 6-9 6Z" : "M5 2v12M11 2v12");
    state();
  });
  document.addEventListener("visibilitychange", state);
  state();
  if (!art) return;
  const look = () => root.classList.toggle("unseen", scrollY >= art.offsetHeight * 0.95);
  addEventListener("scroll", look, { passive: true });
  look();
});

// ---- The rail drives the interactive model (src/demo/window.js). ----
// A rail card asks the model for a screen; the model says which screen it shows, so the rail marks it too. Unless motion is
// reduced, the rail goes through the screens on its own until someone uses the model; a pointer resting on it, a focused
// control or a hidden tab holds that. The model is part of this page, so this is one function call, not a message.
parts.push(() => {
  const tour = document.getElementById("tour");
  const model = document.getElementById("window-model");
  const demo = window.HeresiaWindow;
  if (!tour || !model || !demo) return;
  const cards = [...tour.querySelectorAll(".rail-card")];
  const order = cards.map((card) => card.dataset.screen);
  const byScreen = new Map(cards.map((card) => [card.dataset.screen, card]));
  if (!cards.length) return;
  const STAY = 6200;
  let at = 0;
  let timer = 0;
  let auto = !calm.matches;
  let inView = false;
  let held = false;
  let touched = false;

  const running = () => auto && !touched && inView && !held && !calm.matches && !document.hidden && !tour.classList.contains("is-max");
  const mark = (name, stay = STAY) => {
    const card = byScreen.get(name);
    if (!card) return;
    at = order.indexOf(name);
    tour.style.setProperty("--stay", `${stay}ms`);
    for (const other of cards) {
      const on = other === card;
      other.setAttribute("aria-current", on ? "true" : "false");
      other.classList.remove("is-playing");
      if (on && running()) {
        void other.offsetWidth;
        other.classList.add("is-playing");
      }
    }
  };
  const schedule = (wait = STAY) => {
    clearTimeout(timer);
    tour.classList.toggle("is-paused", !running());
    if (!running()) return;
    timer = setTimeout(() => demo.show(order[(at + 1) % order.length]), wait);
  };

  demo.onScreen((name) => { mark(name); if (!touched) schedule(); });
  for (const card of cards) {
    card.addEventListener("click", () => {
      touched = true;
      demo.show(card.dataset.screen);
      mark(card.dataset.screen);
      schedule();
    });
  }
  // Using the model is a decision: the automatic tour stops for good, and the rail follows what is shown.
  model.addEventListener("pointerdown", () => { touched = true; schedule(); }, true);
  model.addEventListener("keydown", () => { touched = true; schedule(); }, true);
  model.addEventListener("pointerenter", () => { held = true; schedule(); });
  model.addEventListener("pointerleave", () => { held = false; schedule(); });
  model.addEventListener("focusin", () => { held = true; schedule(); });
  model.addEventListener("focusout", () => { held = false; schedule(); });
  document.addEventListener("visibilitychange", () => schedule());
  calm.addEventListener("change", () => schedule());
  // On its own only while a good part of it is on the screen.
  const look = () => {
    const box = tour.getBoundingClientRect();
    const seen = box.top < innerHeight * 0.7 && box.bottom > innerHeight * 0.3;
    if (seen === inView) return;
    inView = seen;
    schedule();
  };
  addEventListener("scroll", look, { passive: true });
  addEventListener("resize", look);
  look();
  tour.classList.add("is-live");
  mark(demo.screen());
  schedule();
});

// ---- Commands can be copied (blocks marked data-copy). Trailing comments are left out, so a paste runs in any shell. ----
parts.push(() => {
  if (!navigator.clipboard) return;
  for (const block of document.querySelectorAll(".term[data-copy]")) {
    const bar = block.querySelector(".term-bar");
    const code = block.querySelector("pre code");
    if (!bar || !code) continue;
    const plain = () => {
      const clone = code.cloneNode(true);
      clone.querySelectorAll(".c").forEach((note) => note.remove());
      return clone.textContent.split("\n").map((line) => line.replace(/[ \t]+$/, "")).join("\n").trim();
    };
    const button = document.createElement("button");
    button.type = "button";
    button.className = "term-copy";
    button.textContent = "Copy";
    button.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(plain());
        button.textContent = "Copied";
      } catch (error) {
        button.textContent = "Not copied";
      }
      setTimeout(() => { button.textContent = "Copy"; }, 1800);
    });
    bar.append(button);
  }
});

// ---- The wind in her hair. The picture is drawn again at every frame with each point moved a little: not at all at the roots,
// most at the ends, in waves that run along the strands. How far is in a small map beside the picture (tools/make-art.py).
// Only where a graphics card does it; otherwise, and with reduced motion, the still picture stays.
parts.push(async () => {
  const still = document.getElementById("woman");
  if (!still || calm.matches) return;
  const map = new Image();
  map.src = still.dataset.sway;
  await Promise.all([still.decode(), map.decode()]);
  const canvas = document.createElement("canvas");
  canvas.width = still.naturalWidth;
  canvas.height = still.naturalHeight;
  canvas.className = "woman";
  const gl = canvas.getContext("webgl", { alpha: true, antialias: false, depth: false, failIfMajorPerformanceCaveat: true });
  if (!gl) return;
  const program = gl.createProgram();
  for (const [kind, source] of [
    [gl.VERTEX_SHADER, "attribute vec2 at;varying vec2 uv;void main(){uv=vec2(at.x,1.-at.y);gl_Position=vec4(at*2.-1.,0.,1.);}"],
    [gl.FRAGMENT_SHADER, `precision highp float;varying vec2 uv;uniform sampler2D picture,sway;uniform vec2 size;uniform float time;
      void main(){
        vec2 p=uv*size;vec2 far=texture2D(sway,uv).rg;
        float gust=.72+.28*sin(time*.43)*sin(time*.29+1.);
        float along=p.x*.021+p.y*.006-time*1.75;
        float hang=p.y*.026-time*1.35;
        vec2 move=far.r*gust*vec2(4.*sin(along*.7+2.),10.*sin(along)+4.5*sin(along*2.1+p.y*.023+1.));
        move+=far.g*gust*vec2(6.*sin(hang)+2.5*sin(hang*2.3+.8),1.5*sin(hang+1.));
        gl_FragColor=texture2D(picture,uv-move/size);
      }`],
  ]) {
    const shader = gl.createShader(kind);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return;
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
  const at = gl.getAttribLocation(program, "at");
  gl.enableVertexAttribArray(at);
  gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
  for (const [unit, name, image] of [[0, "picture", still], [1, "sway", map]]) {
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
    for (const [key, value] of [["WRAP_S", "CLAMP_TO_EDGE"], ["WRAP_T", "CLAMP_TO_EDGE"], ["MIN_FILTER", "LINEAR"], ["MAG_FILTER", "LINEAR"]]) {
      gl.texParameteri(gl.TEXTURE_2D, gl[`TEXTURE_${key}`], gl[value]);
    }
    gl.uniform1i(gl.getUniformLocation(program, name), unit);
  }
  gl.uniform2f(gl.getUniformLocation(program, "size"), canvas.width, canvas.height);
  const clock = gl.getUniformLocation(program, "time");
  let time = 0;
  let last = 0;
  let asked = 0;
  const draw = (now) => {
    asked = 0;
    // After a rest the wind goes on from where it was.
    time += Math.min(now - last, 50) / 1000;
    last = now;
    gl.uniform1f(clock, time);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    go();
  };
  const go = () => {
    const rests = root.classList.contains("paused") || root.classList.contains("unseen") || calm.matches || gl.isContextLost();
    if (!asked && !rests) asked = requestAnimationFrame(draw);
  };
  new MutationObserver(go).observe(root, { attributeFilter: ["class"] });
  calm.addEventListener("change", go);
  canvas.addEventListener("webglcontextlost", () => {
    still.classList.remove("blown");
    canvas.remove();
  });
  draw(performance.now());
  still.after(canvas);
  still.classList.add("blown");
});

for (const part of parts) {
  try { Promise.resolve(part()).catch((error) => console.error(error)); } catch (error) { console.error(error); }
}
