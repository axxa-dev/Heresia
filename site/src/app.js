"use strict";
// Shared page controls. No cookies, no requests, no third-party code. The one thing it keeps is the visitor's choice of
// light or dark in this browser's local storage (key heresia-theme); it is never sent anywhere.
// Each part below finds its own elements and does nothing without them; one failing never stops the others.
const root = document.documentElement;
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const parts = [];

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

// ---- Theme: the header's button. The page follows the system until the button is used. ----
parts.push(() => {
  const button = document.getElementById("theme");
  if (!button) return;
  button.hidden = false;
  const dark = () => {
    const explicit = root.dataset.theme;
    return explicit ? explicit === "dark" : !matchMedia("(prefers-color-scheme: light)").matches;
  };
  const label = () => {
    const next = dark() ? "light" : "dark";
    button.setAttribute("aria-label", `Switch to the ${next} theme`);
    button.title = `Switch to the ${next} theme`;
  };
  button.addEventListener("click", () => {
    const next = dark() ? "light" : "dark";
    root.dataset.theme = next;
    try { localStorage.setItem("heresia-theme", next); } catch (error) { /* the choice lasts for this page only */ }
    label();
  });
  matchMedia("(prefers-color-scheme: light)").addEventListener("change", label);
  label();
});

// ---- Sections arrive as they are scrolled to. Nothing is hidden unless this runs; with reduced motion nothing is hidden. ----
parts.push(() => {
  const items = document.querySelectorAll(".reveal");
  if (!items.length || calm.matches || !("IntersectionObserver" in window)) return;
  root.classList.add("js");
  const watcher = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      entry.target.classList.add("is-in");
      watcher.unobserve(entry.target);
    }
  }, { rootMargin: "0px 0px -6% 0px", threshold: 0.05 });
  items.forEach((item) => watcher.observe(item));
});

// ---- The lifeline's bright point rests while it is out of view. ----
parts.push(() => {
  const lines = document.querySelectorAll("[data-pulse]");
  if (!lines.length || !("IntersectionObserver" in window)) return;
  const watcher = new IntersectionObserver((entries) => {
    for (const entry of entries) entry.target.classList.toggle("is-idle", !entry.isIntersecting);
  });
  lines.forEach((line) => watcher.observe(line));
});

// ---- The hero's rail drives the interactive model (src/demo/window.js). ----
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
  let inView = true;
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
  if ("IntersectionObserver" in window) {
    new IntersectionObserver(([entry]) => { inView = entry.isIntersecting; schedule(); }, { threshold: 0.3 }).observe(tour);
  }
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

for (const part of parts) {
  try { part(); } catch (error) { console.error(error); }
}
