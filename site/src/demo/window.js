"use strict";
// The hero's interactive model of the application window. It is part of the page itself (no separate document), so it
// follows the site's light or dark theme with everything else, and it needs no messages: the rail of screens in the hero
// calls HeresiaWindow.show(), and the model says which screen it shows through HeresiaWindow.onScreen().
//
// Everything here is example data written in this file: the process names, paths, services, containers and readings are
// synthetic, and no part of the page reads the computer, the network or any storage. Actions that would change a real
// system (ending a process, changing a priority, stopping a container or a service) open the application's confirmation
// and then only say what would have happened. The window's own discs do harmless model things: Settings opens an accent
// chooser, Minimize and Close cover the frame with a way back, Maximize lets the frame take the hero's whole width.
(() => {
  const root = document.querySelector("[data-appwin]");
  if (!root) return;
  const $ = (selector, from = root) => from.querySelector(selector);
  const $$ = (selector, from = root) => [...from.querySelectorAll(selector)];
  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  const SVG = "http://www.w3.org/2000/svg";

  // ---------------------------------------------------------------------------------------------------- small helpers
  const el = (tag, className, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text != null) node.textContent = text;
    return node;
  };
  const svgEl = (tag) => document.createElementNS(SVG, tag);
  const icon = (template) => {
    const source = document.getElementById(template);
    const box = el("span", "w-rowicon");
    if (source) box.append(source.content.firstElementChild.cloneNode(true));
    return box;
  };
  const status = $("#w-status");
  const say = (text) => { status.textContent = text; };
  const bytes = (mib) => (mib >= 1024 ? `${(mib / 1024).toFixed(2)} GiB` : `${mib.toFixed(1)} MiB`);
  const number = (value) => String(Math.round(value)).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  const empty = (node, value) => (value == null ? "—" : node(value));

  // ---------------------------------------------------------------------------------------------------- example data
  const PROCESSES = [
    { pid: 1200, parent: null, name: "studio-ui", cpu: 2.5, gpu: 8, gpuMemory: 192, memory: 320, threads: 16,
      image: "/opt/example-studio/studio-ui", publisher: "Example Studio", started: "1795510834",
      command: "studio-ui --profile example-studio --workspace example-scene", uptime: "0d 04:18:07" },
    { pid: 1201, parent: 1200, name: "studio-renderer", cpu: 7.5, gpu: 25, gpuMemory: 384, memory: 256, threads: 8,
      image: "/opt/example-studio/studio-renderer", publisher: "Example Studio", started: "1795525236",
      command: "studio-renderer --project example-scene --quality high --threads 8", uptime: "0d 00:12:41" },
    { pid: 1220, parent: null, name: "studio-daemon", cpu: 0.5, gpu: null, gpuMemory: null, memory: 64, threads: 4,
      image: "/opt/example-studio/studio-daemon", publisher: "Example Studio", started: "1795500000",
      command: "studio-daemon --watch /srv/example-studio", uptime: "0d 07:03:12" },
    { pid: 1221, parent: 1220, name: "studio-indexer", cpu: 1.5, gpu: null, gpuMemory: null, memory: 96, threads: 3,
      image: "/opt/example-studio/studio-indexer", publisher: "Example Studio", started: "1795500000",
      command: "studio-indexer --root /srv/example-studio/assets", uptime: "0d 07:03:10" },
    { pid: 1250, parent: null, name: "audio-session", cpu: 0.2, gpu: null, gpuMemory: null, memory: 24, threads: 2,
      image: "/usr/lib/example-audio/audio-session", publisher: "Example Audio", started: "1795440000",
      command: "audio-session --device example-speakers", uptime: "0d 22:41:03" },
    { pid: 900, parent: null, name: "example-shell", cpu: 0.1, gpu: null, gpuMemory: null, memory: 48, threads: 6,
      image: "/usr/bin/example-shell", publisher: "Example Desktop", started: "1795440000",
      command: "example-shell --session", uptime: "0d 22:41:07" },
    { pid: 931, parent: null, name: "example-updater", cpu: 0, gpu: null, gpuMemory: null, memory: 18, threads: 3,
      image: "/usr/bin/example-updater", publisher: "Example Desktop", started: "1795446000",
      command: "example-updater --check-once", uptime: "0d 21:21:02" },
  ];
  const APP = { id: "example-studio", name: "Example Studio", root: 1200, members: [1200, 1201, 1220, 1221] };
  const BACKGROUND = [1250, 900, 931];
  const byPid = (pid) => PROCESSES.find((process) => process.pid === pid);
  const childrenOf = (pid) => PROCESSES.filter((process) => process.parent === pid);
  const descendants = (pid) => childrenOf(pid).flatMap((child) => [child, ...descendants(child.pid)]);
  const PRIORITIES = ["Low", "Below normal", "Normal", "Above normal", "High"];

  const SERVICES = [
    { name: "example-display", pid: 812, state: "active · running", description: "Example display manager", scope: "System" },
    { name: "example-network", pid: 703, state: "active · running", description: "Example network service", scope: "System" },
    { name: "example-print", pid: null, state: "inactive · dead", description: "Example printing bridge", scope: "System" },
    { name: "example-backup", pid: null, state: "failed", description: "Example nightly backup", scope: "System" },
    { name: "example-agent", pid: 1580, state: "active · running", description: "Example session agent", scope: "User" },
    { name: "example-keyring", pid: 1581, state: "active · running", description: "Example secret store bridge", scope: "User" },
  ];
  const CONTAINERS = [
    { name: "example-builder", image: "build-environment:example", engine: "Podman", state: "running", status: "Running",
      cpu: "6.4%", memory: "96.0 MiB", pidNamespace: "private", networkNamespace: "bridge",
      processes: [{ pid: 1, name: "build-supervisor" }, { pid: 17, name: "build-worker" }] },
    { name: "example-database", image: "database:example", engine: "Podman", state: "exited", status: "Exited",
      cpu: "—", memory: "—", pidNamespace: "private", networkNamespace: "bridge", processes: [] },
  ];

  const MODULES = [
    ["/opt/example-studio/libstudio.so.4", "7f31d0c40000-7f31d0c51000 · r--p"],
    ["/opt/example-studio/librender.so.2", "7f31d0c52000-7f31d0c64000 · r-xp"],
    ["/usr/lib/libexample-gl.so.1", "7f31d0c65000-7f31d0c76000 · r--p"],
  ];
  const MODULES_BACKGROUND = [
    ["/usr/lib/libexample-runtime.so.1", "7f31d0d10000-7f31d0d21000 · r--p"],
    ["/usr/lib/libexample-audio.so.2", "7f31d0d22000-7f31d0d33000 · r-xp"],
    ["/usr/lib/ld-example.so.3", "7f31d0d34000-7f31d0d45000 · r--p"],
  ];
  const THREADS = [["studio:main", "TID 1201 · Running"], ["studio:gpu", "TID 1222 · Running"], ["studio:io", "TID 1223 · Sleeping"]];
  const HANDLES = [["eventfd", "12 · read-write"], ["pipe", "45 · read"], ["drm:card0", "62 · read-write"]];

  // ---------------------------------------------------------------------------------------------------- generated graphs
  // A small deterministic generator seeds a minute of history, then every second moves each reading a little, around the
  // value it tends to sit at. A series may be missing a sample: the line breaks there instead of showing a zero.
  const seed = (() => { let state = 0x2f6e2b1; return () => ((state = (state * 1664525 + 1013904223) >>> 0) / 4294967296); })();
  const SERIES = [
    { id: "cpu.util", label: "Utilization", unit: "%", color: "accent", min: 0, max: 100, base: 19, step: 8 },
    { id: "cpu.freq", label: "Frequency", unit: "MHz", color: "mint", min: 900, max: 4200, base: 3600, step: 120 },
    { id: "cpu.temp", label: "Package temperature", unit: "°C", color: "amber", min: 34, max: 94, base: 69, step: 1.6 },
    { id: "mem.util", label: "Utilization", unit: "%", color: "accent", min: 0, max: 100, base: 41, step: 1.2 },
    { id: "gpu.util", label: "Utilization", unit: "%", color: "accent", min: 0, max: 100, base: 22, step: 9 },
    { id: "gpu.temp", label: "Temperature", unit: "°C", color: "amber", min: 32, max: 90, base: 54, step: 1.4 },
    { id: "gpu.mem", label: "Memory used", unit: "GiB", color: "violet", min: 0.4, max: 7.6, base: 1.02, step: 0.06 },
    { id: "disk.busy", label: "Active time", unit: "%", color: "accent", min: 0, max: 100, base: 9, step: 7 },
    { id: "disk.read", label: "Read", unit: "MiB/s", color: "mint", min: 0, max: 900, base: 9.6, step: 46 },
    { id: "disk.write", label: "Write", unit: "MiB/s", color: "violet", min: 0, max: 500, base: 3.2, step: 21 },
    { id: "net.rx", label: "Receive", unit: "MiB/s", color: "mint", min: 0, max: 120, base: 2.4, step: 3, gaps: true },
    { id: "net.tx", label: "Transmit", unit: "MiB/s", color: "amber", min: 0, max: 120, base: 0.7, step: 1.4, gaps: true },
  ];
  const SERIES_BY_ID = Object.fromEntries(SERIES.map((series) => [series.id, series]));
  for (const series of SERIES) {
    series.values = Array.from({ length: 60 }, (_, index) => {
      const wave = Math.sin(index / 7 + series.base) * series.step * 0.9;
      let value = series.base + wave + (seed() - 0.5) * series.step;
      value = Math.min(series.max, Math.max(series.min, value));
      if (series.gaps && index === 34) return null;
      return value;
    });
  }

  const DEVICES = [
    { id: "cpu", name: "CPU", kind: "CPU", description: "Example quad-core processor · 3.6 GHz",
      graphs: [["cpu.util", "cpu.temp"]],
      measures: [{ label: "Utilization", series: "cpu.util" }, { label: "Frequency", series: "cpu.freq" },
        { label: "Package temperature", series: "cpu.temp" }, { label: "Package power", text: "Unavailable" }, { label: "Cores", text: "4" }] },
    { id: "gpu", name: "GPU", kind: "GPU", description: "Example graphics adapter · 8 GiB",
      graphs: [["gpu.util", "gpu.temp"]],
      measures: [{ label: "Utilization", series: "gpu.util" }, { label: "Memory used", series: "gpu.mem" },
        { label: "Temperature", series: "gpu.temp" }, { label: "Board power", text: "Unavailable" }] },
    { id: "memory", name: "Memory", kind: "Memory", description: "Physical memory and swap · 16 GiB",
      graphs: [["mem.util"]],
      measures: [{ label: "Utilization", series: "mem.util" }, { label: "In use", series: "mem.util", text: () => bytes(16384 * SERIES_BY_ID["mem.util"].values.at(-1) / 100) },
        { label: "Swap", text: "128 MiB of 4 GiB" }] },
    { id: "nvme", name: "Example NVMe SSD A", kind: "Drive", description: "2000 GB · nvme0n1",
      graphs: [["disk.busy"], ["disk.read", "disk.write"]],
      measures: [{ label: "Active time", series: "disk.busy" }, { label: "Read", series: "disk.read" },
        { label: "Write", series: "disk.write" }, { label: "Composite", text: "45.9 °C" }] },
    { id: "network", name: "Example network interface", kind: "Network", description: "example0 · 1 Gbit/s",
      graphs: [["net.rx", "net.tx"]],
      measures: [{ label: "Receive", series: "net.rx" }, { label: "Transmit", series: "net.tx" },
        { label: "Link", text: "Up · 1 Gbit/s" }] },
  ];
  const DEVICE_BY_ID = Object.fromEntries(DEVICES.map((device) => [device.id, device]));

  function seriesValue(id, index = -1) {
    const values = SERIES_BY_ID[id].values;
    return values.at(index);
  }
  function formatValue(series, value) {
    if (value == null) return "Unavailable";
    if (series.unit === "%") return `${value.toFixed(1)}%`;
    if (series.unit === "°C") return `${value.toFixed(1)} °C`;
    if (series.unit === "MHz") return `${number(value)} MHz`;
    if (series.unit === "GiB") return `${value.toFixed(2)} GiB`;
    if (series.unit === "MiB/s") return `${value.toFixed(value < 10 ? 2 : 1)} MiB/s`;
    return `${value.toFixed(1)} ${series.unit}`;
  }
  function formatAxis(unit, value) {
    if (unit === "%") return `${value.toFixed(1)}%`;
    if (unit === "°C") return `${value.toFixed(1)} °C`;
    if (unit === "MHz") return `${number(value)}`;
    if (unit === "GiB") return `${value.toFixed(1)}`;
    if (unit === "MiB/s") return value >= 100 ? `${Math.round(value)}` : value.toFixed(1);
    return `${Math.round(value)}`;
  }
  function parseColour(colour) {
    const hex = colour.replace("#", "");
    if (/^[0-9a-f]{6}$/i.test(hex)) return [parseInt(hex.slice(0, 2), 16), parseInt(hex.slice(2, 4), 16), parseInt(hex.slice(4, 6), 16)];
    if (/^[0-9a-f]{3}$/i.test(hex)) return [...hex].map((value) => parseInt(value + value, 16));
    const match = colour.match(/rgba?\(([^)]+)\)/i);
    if (match) return match[1].split(/[\s,/]+/).slice(0, 3).map(Number);
    return null;
  }
  const colourCache = new Map();
  function colourOf(name) {
    if (!colourCache.has(name)) {
      const token = name === "accent" ? "--w-accent" : name === "mint" ? "--mint" : name === "amber" ? "--amber" : name === "violet" ? "--violet" : "--w-accent";
      const fallback = name === "accent" ? getComputedStyle(root).getPropertyValue("--accent").trim() : "";
      const value = getComputedStyle(root).getPropertyValue(token).trim();
      colourCache.set(name, parseColour(value) ? value : fallback || "#74C5EE");
    }
    return colourCache.get(name);
  }
  const forgetColours = () => colourCache.clear();

  function pathFor(values, bounds, close) {
    const width = 100;
    const span = Math.max(1e-9, bounds[1] - bounds[0]);
    const step = values.length > 1 ? width / (values.length - 1) : 0;
    let line = "";
    let area = "";
    let started = false;
    let first = null;
    values.forEach((value, index) => {
      if (value == null) { started = false; return; }
      const x = index * step;
      const y = 38 - ((value - bounds[0]) / span) * 36 + 1;
      line += `${started ? "L" : "M"}${x.toFixed(2)} ${y.toFixed(2)}`;
      if (first == null) first = x;
      area += `${area ? "L" : "M"}${x.toFixed(2)} ${y.toFixed(2)}`;
      started = true;
      if (index === values.length - 1) area += `L${x.toFixed(2)} 40`;
    });
    if (close && area && first != null) area = `${area}L${first.toFixed(2)} 40Z`;
    return { line, area };
  }
  function boundsOf(unit, ids) {
    if (unit === "%") return [0, 100];
    let low = Infinity;
    let high = -Infinity;
    for (const id of ids) {
      for (const value of SERIES_BY_ID[id].values) {
        if (value == null || !Number.isFinite(value)) continue;
        low = Math.min(low, value);
        high = Math.max(high, value);
      }
    }
    if (!Number.isFinite(low) || !Number.isFinite(high)) return [0, 1];
    if (unit === "°C") return [0, Math.ceil(high * 1.18)];
    if (high - low < 1e-6) return [low, low + 1];
    const pad = (high - low) * 0.08;
    return [low - pad, high + pad];
  }
  function paintSpark(svg, ids) {
    if (!svg) return;
    const line = svg.querySelector(".w-line");
    const area = svg.querySelector(".w-area");
    const series = SERIES_BY_ID[ids[0]];
    const bounds = [series.min, series.max];
    const paths = pathFor(series.values, bounds, true);
    line.setAttribute("d", paths.line);
    if (area) area.setAttribute("d", paths.area);
    line.setAttribute("stroke", colourOf(series.color));
    if (area) {
      area.setAttribute("fill", colourOf(series.color));
      area.setAttribute("fill-opacity", "0.14");
    }
  }

  // ---------------------------------------------------------------------------------------------------- state
  const state = {
    view: "apps",
    selected: null,          // {kind:"process"|"container"|"service", ...}
    dockTab: "Overview",
    expanded: new Set([APP.id]),
    closed: new Set(),       // collapsed process branches
    groups: new Set(),       // collapsed groups
    query: "",
    dialog: null,
    dialogReturn: null,
    cover: null,
    coverReturn: null,
    settingsReturn: null,
    menu: null,
    submenu: null,
    device: "cpu",
    devicesOpen: null,     // first Performance visit opens the default dock
    quick: false,
    pinned: new Set(["cpu.util", "cpu.temp", "mem.util", "gpu.util"]),
    compact: false,
    undocked: false,
    scope: "System",
    serviceState: null,
    engine: "All",
    containerState: null,
    inView: false,
    onScreen: null,
    dockSeries: [],
    measureRefs: [],
    graphRefs: [],
  };

  // ---------------------------------------------------------------------------------------------------- menus
  const menuEl = $("#w-menu");
  const submenuEl = $("#w-submenu");
  const menuWidth = () => 236;

  function menuButton(item, level) {
    const button = el("button", "w-menu-item");
    button.type = "button";
    button.setAttribute("role", item.checkable ? "menuitemcheckbox" : "menuitem");
    button.tabIndex = -1;
    button.append(el("span", null, item.title));
    if (item.children) {
      button.setAttribute("aria-haspopup", "menu");
      button.setAttribute("aria-expanded", "false");
      button.append(el("span", "w-hint", "›"));
    } else if (item.checkable) {
      button.setAttribute("aria-checked", item.checked ? "true" : "false");
      if (item.checked) button.append(el("span", "w-check", "✓"));
    } else if (item.hint) {
      button.append(el("span", "w-hint", item.hint));
    }
    if (item.disabled) button.disabled = true;
    return button;
  }

  function paintMenu(container, items, level) {
    container.replaceChildren();
    for (const item of items) {
      if (item.separator) { container.append(el("div", "w-menu-sep")); continue; }
      const row = el("div", "w-menu-row");
      row.setAttribute("role", "none");
      const button = menuButton(item, level);
      button.addEventListener("click", (event) => {
        event.stopPropagation();
        if (item.disabled) return;
        if (item.children) { openSubmenu(button, item); return; }
        closeMenu({ restore: false });
        if (item.run) item.run();
      });
      if (item.children) button.addEventListener("pointerenter", () => openSubmenu(button, item));
      row.append(button);
      container.append(row);
    }
  }

  function place(container, left, top) {
    const width = container.offsetWidth || menuWidth();
    const height = container.offsetHeight || 0;
    const maxLeft = Math.max(8, root.clientWidth - width - 8);
    const maxTop = Math.max(8, root.clientHeight - height - 8);
    container.style.left = `${Math.min(Math.max(8, left), maxLeft)}px`;
    container.style.top = `${Math.min(Math.max(8, top), maxTop)}px`;
  }

  function openMenu(items, { x, y, anchor, focus = true, label = "Actions" } = {}) {
    closeSubmenu();
    state.menu = { anchor: anchor || null };
    menuEl.setAttribute("aria-label", label);
    menuEl.hidden = false;
    paintMenu(menuEl, items, 0);
    place(menuEl, x, y);
    if (anchor && anchor.getAttribute && anchor.getAttribute("aria-haspopup")) anchor.setAttribute("aria-expanded", "true");
    if (focus) {
      const first = $$(".w-menu-item", menuEl).find((button) => !button.disabled);
      if (first) first.focus();
    }
    return menuEl;
  }

  function openSubmenu(branch, item) {
    state.submenu = { branch };
    submenuEl.hidden = false;
    paintMenu(submenuEl, item.children, 1);
    branch.setAttribute("aria-expanded", "true");
    for (const other of $$('.w-menu-item[aria-expanded="true"]', menuEl)) if (other !== branch) other.setAttribute("aria-expanded", "false");
    const itemBox = branch.getBoundingClientRect();
    const menuBox = menuEl.getBoundingClientRect();
    const rootBox = root.getBoundingClientRect();
    const wanted = menuBox.right - rootBox.left - 4;
    const left = wanted + menuWidth() <= root.clientWidth - 8 ? wanted : menuBox.left - rootBox.left - menuWidth() + 4;
    place(submenuEl, left, itemBox.top - rootBox.top - 9);
    const first = $$(".w-menu-item", submenuEl).find((button) => !button.disabled);
    if (first && document.activeElement && menuEl.contains(document.activeElement)) first.focus({ preventScroll: true });
  }

  function closeSubmenu() {
    if (state.submenu?.branch) state.submenu.branch.setAttribute("aria-expanded", "false");
    state.submenu = null;
    submenuEl.hidden = true;
    submenuEl.replaceChildren();
  }

  function closeMenu({ restore = true } = {}) {
    if (menuEl.hidden && submenuEl.hidden) { state.menu = null; return; }
    const anchor = state.menu?.anchor;
    closeSubmenu();
    menuEl.hidden = true;
    menuEl.replaceChildren();
    state.menu = null;
    for (const button of $$('[aria-haspopup="menu"]')) button.setAttribute("aria-expanded", "false");
    if (restore && anchor && anchor.isConnected) anchor.focus();
  }

  function focusItem(container, delta) {
    const items = $$(".w-menu-item", container).filter((button) => !button.disabled);
    if (!items.length) return;
    const at = items.indexOf(document.activeElement);
    const next = at < 0 ? 0 : (at + delta + items.length) % items.length;
    items[next].focus();
  }

  function menuKeys(event, container, level) {
    if (event.key === "ArrowDown") { event.preventDefault(); focusItem(container, 1); return; }
    if (event.key === "ArrowUp") { event.preventDefault(); focusItem(container, -1); return; }
    if (event.key === "Home") { event.preventDefault(); const items = $$(".w-menu-item", container).filter((b) => !b.disabled); items[0]?.focus(); return; }
    if (event.key === "End") { event.preventDefault(); const items = $$(".w-menu-item", container).filter((b) => !b.disabled); items.at(-1)?.focus(); return; }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (level === 1) { const branch = state.submenu?.branch; closeSubmenu(); branch?.focus(); }
      else closeMenu();
      return;
    }
    if (event.key === "ArrowLeft" && level === 1) {
      event.preventDefault();
      const branch = state.submenu?.branch;
      closeSubmenu();
      branch?.focus();
      return;
    }
    if (event.key === "ArrowRight" && level === 0) {
      const button = document.activeElement;
      if (button && button.getAttribute("aria-haspopup") === "menu") {
        event.preventDefault();
        button.click();
      }
      return;
    }
    if (event.key === "Tab") closeMenu({ restore: false });
  }

  menuEl.addEventListener("keydown", (event) => menuKeys(event, menuEl, 0));
  submenuEl.addEventListener("keydown", (event) => menuKeys(event, submenuEl, 1));

  document.addEventListener("pointerdown", (event) => {
    if (!state.menu) return;
    if (menuEl.contains(event.target) || submenuEl.contains(event.target)) return;
    closeMenu({ restore: false });
  });

  // ---------------------------------------------------------------------------------------------------- confirmation
  const dialogLayer = $("#w-dialog");
  const dialogTitle = $("#w-dialog-title");
  const dialogTarget = $("#w-dialog-target");
  const dialogCaution = $("#w-dialog-caution");
  const dialogCancel = $('[data-act="dialog-cancel"]');
  const dialogAccept = $('[data-act="dialog-accept"]');

  function openDialog(spec, { focus = true } = {}) {
    state.dialog = spec;
    state.dialogReturn = focus ? document.activeElement : null;
    dialogTitle.textContent = spec.title;
    dialogTarget.textContent = spec.target;
    dialogCaution.textContent = spec.caution;
    dialogAccept.textContent = spec.action;
    dialogLayer.hidden = false;
    if (focus) dialogCancel.focus();
    notify();
  }

  function closeDialog(restore = true) {
    if (!state.dialog) { dialogLayer.hidden = true; return; }
    state.dialog = null;
    dialogLayer.hidden = true;
    const back = state.dialogReturn;
    state.dialogReturn = null;
    if (restore) {
      const row = state.selected?.kind === "process" ? rowsBody.querySelector(`tr[data-process="${state.selected.pid}"]`) : null;
      if (back && back.isConnected) back.focus();
      else if (row) row.focus({ preventScroll: true });
    }
    notify();
  }

  dialogCancel.addEventListener("click", () => closeDialog());
  dialogAccept.addEventListener("click", () => {
    const spec = state.dialog;
    if (!spec) return;
    closeDialog(false);
    say(spec.outcome);
  });
  dialogLayer.addEventListener("keydown", (event) => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeDialog(); return; }
    if (event.key !== "Tab") return;
    const focusables = [dialogCancel, dialogAccept];
    const at = focusables.indexOf(document.activeElement);
    event.preventDefault();
    focusables[(at + (event.shiftKey ? focusables.length - 1 : 1)) % focusables.length].focus();
  });
  dialogLayer.addEventListener("pointerdown", (event) => {
    if (event.target === dialogLayer) closeDialog();
  });

  // ---------------------------------------------------------------------------------------------------- copy
  async function copy(text, what) {
    try {
      if (!navigator.clipboard) throw new Error("no clipboard");
      await navigator.clipboard.writeText(text);
      say(`Copied ${what} to the clipboard.`);
    } catch (error) {
      say("Copy is unavailable in this browser.");
    }
  }

  // ---------------------------------------------------------------------------------------------------- the Apps table
  const rowsBody = $("#w-rows");
  const appsEmpty = $("#w-empty");

  function matches(text) {
    const query = state.query.trim().toLowerCase();
    return !query || String(text).toLowerCase().includes(query);
  }

  function memberRows() {
    const members = new Set(APP.members);
    const roots = APP.members.filter((pid) => {
      const parent = byPid(pid).parent;
      return parent == null || !members.has(parent);
    });
    const rows = [];
    const walk = (pid, depth) => {
      rows.push({ pid, depth });
      if (!state.query && state.closed.has(pid)) return;
      for (const child of childrenOf(pid).filter((child) => members.has(child.pid))) walk(child.pid, depth + 1);
    };
    for (const pid of roots) walk(pid, 0);
    return rows;
  }

  function cell(text, className) {
    return el("td", className || null, text);
  }

  function processRow(process, depth) {
    const tr = el("tr");
    tr.dataset.process = String(process.pid);
    tr.tabIndex = 0;
    if (depth) tr.dataset.depth = String(depth);
    if (state.selected?.kind === "process" && state.selected.pid === process.pid) tr.setAttribute("aria-selected", "true");
    const nameCell = el("td");
    const name = el("div", "w-name");
    const branch = childrenOf(process.pid).length > 0;
    name.append(el("span", "w-twisty", branch ? (state.closed.has(process.pid) ? "▸" : "▾") : ""));
    name.append(icon("w-icon-program"));
    name.append(el("span", "w-name-text", process.name));
    nameCell.append(name);
    tr.append(nameCell);
    tr.append(cell(String(process.pid), "w-num w-col-pid"));
    tr.append(cell(bytes(process.memory), "w-num w-col-mem"));
    tr.append(cell(process.cpu.toFixed(2), "w-num w-col-cpu"));
    tr.append(cell(empty((value) => value.toFixed(2), process.gpu), "w-num w-col-gpu"));
    tr.append(cell(empty(bytes, process.gpuMemory), "w-num w-col-gpumem"));
    tr.append(cell(String(process.threads), "w-num w-col-threads"));
    return tr;
  }

  function appRow(expanded) {
    const members = APP.members.map(byPid);
    const cpu = members.reduce((sum, process) => sum + process.cpu, 0);
    const memory = members.reduce((sum, process) => sum + process.memory, 0);
    const threads = members.reduce((sum, process) => sum + process.threads, 0);
    const gpu = members.filter((process) => process.gpu != null).reduce((sum, process) => sum + process.gpu, 0);
    const gpuMemory = members.filter((process) => process.gpuMemory != null).reduce((sum, process) => sum + process.gpuMemory, 0);
    const gap = members.some((process) => process.gpu == null);
    const tr = el("tr", "w-approw");
    tr.dataset.app = APP.id;
    tr.tabIndex = 0;
    tr.setAttribute("aria-expanded", expanded ? "true" : "false");
    const nameCell = el("td");
    const name = el("div", "w-name");
    name.append(el("span", "w-twisty", expanded ? "▾" : "▸"));
    name.append(icon("w-icon-app"));
    name.append(el("span", "w-name-text", APP.name));
    nameCell.append(name);
    tr.append(nameCell);
    tr.append(cell("—", "w-num w-col-pid"));
    tr.append(cell(bytes(memory), "w-num w-col-mem"));
    tr.append(cell(cpu.toFixed(2), "w-num w-col-cpu"));
    tr.append(cell(`${gpu.toFixed(2)}${gap ? " +" : ""}`, "w-num w-col-gpu"));
    tr.append(cell(bytes(gpuMemory), "w-num w-col-gpumem"));
    tr.append(cell(String(threads), "w-num w-col-threads"));
    return tr;
  }

  function groupRow() {
    const collapsed = state.groups.has("background");
    const tr = el("tr", "w-group");
    tr.dataset.group = "background";
    const td = el("td");
    td.colSpan = 7;
    const button = el("button", null, `${collapsed ? "▸" : "▾"} Background processes · ${BACKGROUND.length}`);
    button.type = "button";
    button.setAttribute("aria-expanded", collapsed ? "false" : "true");
    td.append(button);
    tr.append(td);
    return tr;
  }

  function renderApps({ focus = null } = {}) {
    const query = state.query.trim();
    const visible = (process) => matches(process.name);
    const appMembers = APP.members.map(byPid);
    const inApp = appMembers.filter(visible);
    const background = BACKGROUND.map(byPid).filter(visible);
    rowsBody.replaceChildren();
    const expanded = state.expanded.has(APP.id) || query !== "";
    if (inApp.length) {
      rowsBody.append(appRow(expanded));
      if (expanded) {
        for (const { pid, depth } of memberRows()) {
          const process = byPid(pid);
          // A parent stays when one of its descendants matches, so the tree still reads as a tree.
          if (query && !visible(process) && !descendants(pid).some(visible)) continue;
          rowsBody.append(processRow(process, depth));
        }
      }
    }
    if (background.length) {
      rowsBody.append(groupRow());
      if (!state.groups.has("background")) {
        for (const process of background) rowsBody.append(processRow(process, 0));
      }
    }
    orderCells(rowsBody);
    const total = inApp.length + background.length;
    appsEmpty.hidden = total > 0;
    appsEmpty.textContent = query ? "No matching processes. Edit or clear the filter." : "No processes in this list.";
    if (focus != null) {
      const row = rowsBody.querySelector(`tr[data-process="${focus}"]`) || rowsBody.querySelector(`tr[data-app="${focus}"]`);
      if (row) row.focus({ preventScroll: true });
    }
    return { total };
  }

  // ---------------------------------------------------------------------------------------------------- the Properties dock
  const dock = $("#w-dock");

  function dockHead(title, template, onClose) {
    const head = el("div", "w-dock-head");
    head.append(icon(template));
    head.append(el("h2", "w-dock-title", title));
    const close = el("button", "w-icon");
    close.type = "button";
    close.setAttribute("aria-label", "Close properties");
    close.append(icon("w-icon-close"));
    close.addEventListener("click", onClose);
    head.append(close);
    return head;
  }

  function dockTabs(tabs) {
    const strip = el("div", "w-dock-tabs");
    for (const tab of tabs) {
      const button = el("button", "w-dock-tab", tab);
      button.type = "button";
      button.setAttribute("aria-pressed", state.dockTab === tab ? "true" : "false");
      button.addEventListener("click", () => { state.dockTab = tab; renderDock(); });
      strip.append(button);
    }
    return strip;
  }

  function factsTable(rows, caption) {
    const table = el("table", "w-facts");
    table.append(el("caption", null, caption));
    const cols = el("colgroup");
    cols.append(el("col"), el("col"), el("col"));
    table.append(cols);
    const body = el("tbody");
    for (const [name, value, copyable] of rows) {
      const tr = el("tr");
      const th = el("th", null, name);
      th.scope = "row";
      tr.append(th);
      tr.append(el("td", null, value));
      const cell = el("td", "w-copy");
      if (copyable != null) {
        const button = el("button", null, "Copy");
        button.type = "button";
        button.setAttribute("aria-label", `Copy ${name}`);
        button.addEventListener("click", () => copy(copyable, name.toLowerCase()));
        cell.append(button);
      }
      tr.append(cell);
      body.append(tr);
    }
    table.append(body);
    return table;
  }

  function measureFamily(process) {
    const base = Math.max(2, process.cpu * 2.4);
    const max = Math.max(24, base * 4);
    return [
      { name: "CPU", series: { min: 0, max, base, step: Math.max(1, max / 18), color: "accent", values: seeded(base, 0, max, Math.max(1, max / 18), 40) }, format: (v) => `${v.toFixed(1)}%` },
      { name: "Memory", series: { min: 0, max: process.memory * 1.4, base: process.memory, step: Math.max(1, process.memory / 18), color: "violet", values: seeded(process.memory, 0, process.memory * 1.4, Math.max(1, process.memory / 18), 40) }, format: bytes },
      process.gpu == null
        ? { name: "GPU", series: null, format: () => "Unavailable" }
        : { name: "GPU", series: { min: 0, max: 100, base: process.gpu, step: Math.max(1, process.gpu / 5), color: "mint", values: seeded(process.gpu, 0, 100, Math.max(1, process.gpu / 5), 40) }, format: (v) => `${v.toFixed(1)}%` },
    ];
  }
  function seeded(base, min, max, step, count) {
    return Array.from({ length: count }, (_, index) => {
      const value = base + Math.sin(index / 5 + base) * step * 1.5 + (seed() - 0.5) * step;
      return Math.min(max, Math.max(min, value));
    });
  }

  function resourcesSection(process) {
    const box = el("div", "w-resources");
    box.append(el("h3", "w-heading", "Resources"));
    const row = el("div", "w-res-row");
    state.dockSeries = [];
    for (const metric of measureFamily(process)) {
      const card = el("div", "w-res");
      card.append(el("span", "w-res-name", metric.name));
      const value = el("span", "w-res-value", metric.series ? metric.format(metric.series.values.at(-1)) : "Unavailable");
      card.append(value);
      const svg = svgEl("svg");
      svg.setAttribute("class", "w-spark");
      svg.setAttribute("viewBox", "0 0 100 24");
      svg.setAttribute("preserveAspectRatio", "none");
      svg.setAttribute("aria-hidden", "true");
      svg.setAttribute("focusable", "false");
      const area = svgEl("path");
      area.setAttribute("class", "w-area");
      const line = svgEl("path");
      line.setAttribute("class", "w-line");
      line.setAttribute("vector-effect", "non-scaling-stroke");
      svg.append(area, line);
      card.append(svg);
      if (metric.series) {
        line.setAttribute("stroke", colourOf(metric.series.color));
        area.setAttribute("fill", colourOf(metric.series.color));
        area.setAttribute("fill-opacity", "0.14");
        const draw = () => {
          const bounds = [metric.series.min, metric.series.max];
          const paths = pathFor(metric.series.values, bounds, true);
          line.setAttribute("d", paths.line);
          area.setAttribute("d", paths.area);
          value.textContent = metric.format(metric.series.values.at(-1));
        };
        draw();
        state.dockSeries.push({ series: metric.series, draw });
      }
      row.append(card);
    }
    box.append(row);
    return box;
  }

  function commandSection(process) {
    const box = el("div");
    const head = el("div", "w-cmd");
    head.append(el("h3", "w-heading", "Command line"));
    const button = el("button", "w-cmd-button", "Copy command line");
    button.type = "button";
    button.addEventListener("click", () => copy(process.command, "the command line"));
    head.append(button);
    box.append(head);
    box.append(el("p", "w-cmd-line", process.command));
    box.append(el("p", "w-fact-note", "Sensitive options and positional values are hidden."));
    return box;
  }

  function factsSection(process) {
    const parent = process.parent == null ? null : byPid(process.parent);
    const children = childrenOf(process.pid);
    const rows = [
      ["Image", process.image, process.image],
      ["Publisher", process.publisher, process.publisher],
      ["Identity", `PID ${process.pid} · start ${process.started}`, `PID ${process.pid} · start ${process.started}`],
      ["Parent process", parent ? `${parent.name} · ${parent.pid}` : "Unknown", parent ? `${parent.name} · ${parent.pid}` : null],
      ["Direct children", String(children.length), String(children.length)],
      ["State", "Running", "Running"],
      ["Execution scope", "User session", "User session"],
      ["Uptime", process.uptime, process.uptime],
      ["Physical RAM", `${((process.memory / 16384) * 100).toFixed(2)}%`, `${((process.memory / 16384) * 100).toFixed(2)}%`],
      ["Threads", String(process.threads), String(process.threads)],
      ["Read · interval", "0 B", "0 B"],
      ["Write · interval", "0 B", "0 B"],
      ["Sample interval", "1500 ms", "1500 ms"],
    ];
    return factsTable(rows, `Facts about ${process.name}`);
  }

  function subprocessSection(process) {
    const list = descendants(process.pid);
    const box = el("div");
    box.append(el("p", "w-subprocess", `Subprocesses · ${list.length}`));
    if (!list.length) {
      box.append(el("p", "w-subprocess", "No subprocesses"));
      return box;
    }
    const ul = el("ul", "w-list");
    for (const child of list) {
      const li = el("li", null, `${child.name} · ${child.pid}`);
      ul.append(li);
    }
    box.append(ul);
    return box;
  }

  function listSection(rows) {
    const box = el("div");
    box.append(el("p", "w-dock-note", `${rows.length} items`));
    const ul = el("ul", "w-list");
    for (const [name, detail] of rows) {
      const li = el("li");
      li.append(el("code", null, name));
      li.append(el("small", null, detail));
      ul.append(li);
    }
    box.append(ul);
    return box;
  }

  function selectProcess(pid, { tab = "Overview", focus = null } = {}) {
    state.selected = { kind: "process", pid };
    state.dockTab = tab;
    renderDock();
    renderApps({ focus });
    notify();
  }

  function serviceSpec(service, action) {
    const label = action === "start" ? "Start" : action === "stop" ? "Stop" : "Restart";
    const caution = action === "start"
      ? "Starting a service can make it run with the system's privileges."
      : "Stopping or disabling a service can interrupt features that depend on it. The system may ask for authorization.";
    return {
      title: `${label} service?`,
      target: `${service.name} · ${service.scope}`,
      caution,
      action: label,
      outcome: `${label} on ${service.name} would be requested from the example service manager. Nothing was changed in this model.`,
    };
  }

  function containerSpec(container, action) {
    const label = action === "start" ? "Start" : action === "stop" ? "Stop" : "Restart";
    const caution = action === "start"
      ? "The container will run its configured command with the engine's privileges."
      : "Processes inside the container can be terminated after five seconds.";
    return {
      title: `${label} container?`,
      target: `${container.name} · ${container.engine}`,
      caution,
      action: label,
      outcome: `${label} on ${container.name} would be sent to ${container.engine} on this computer. Nothing was changed in this model.`,
    };
  }

  function selectedModuleRows(pid) {
    return pid >= 1200 && pid < 1300 ? MODULES : MODULES_BACKGROUND;
  }

  function renderDock() {
    const selected = state.selected;
    if (!selected) { dock.hidden = true; dock.replaceChildren(); state.dockSeries = []; return; }
    dock.hidden = false;
    dock.replaceChildren();
    state.dockSeries = [];
    const close = () => {
      state.selected = null;
      renderDock();
      renderApps();
      renderServices();
      renderContainers();
      const panel = $(`[data-view="${state.view}"]`);
      panel?.focus({ preventScroll: true });
    };
    if (selected.kind === "process") {
      const process = byPid(selected.pid);
      if (!process) { state.selected = null; dock.hidden = true; return; }
      dock.append(dockHead(`${process.name} · PID ${process.pid}`, "w-icon-program", close));
      dock.append(dockTabs(["Overview", "Modules", "Threads", "Handles"]));
      const body = el("div", "w-dock-body");
      if (state.dockTab === "Overview") {
        body.append(resourcesSection(process));
        body.append(commandSection(process));
        body.append(factsSection(process));
        body.append(subprocessSection(process));
      } else if (state.dockTab === "Modules") {
        body.append(listSection(selectedModuleRows(process.pid)));
      } else if (state.dockTab === "Threads") {
        body.append(listSection(THREADS.map(([name, detail]) => [`${name} · ${process.pid}`, detail])));
      } else {
        body.append(listSection(HANDLES));
      }
      dock.append(body);
      if (state.dockTab === "Overview") {
        const foot = el("div", "w-dock-foot");
        for (const [label, action] of [["Suspend", "suspend"], ["End task", "end"]]) {
          const button = el("button", "w-button", label);
          button.type = "button";
          button.addEventListener("click", () => {
            if (action === "end") endTaskSpec(process, false);
            else say(`${process.name} · PID ${process.pid} would be paused with STOP. Nothing was changed in this model.`);
          });
          foot.append(button);
        }
        dock.append(foot);
      }
      return;
    }
    if (selected.kind === "container") {
      const container = CONTAINERS.find((item) => item.name === selected.name);
      if (!container) { state.selected = null; dock.hidden = true; return; }
      dock.append(dockHead("Container Properties", "w-icon-container", close));
      const body = el("div", "w-dock-body");
      body.append(el("p", "w-heading", container.name));
      body.append(factsTable([
        ["Engine", container.engine, container.engine],
        ["Image", container.image, container.image],
        ["Status", container.status, container.status],
        ["CPU", container.cpu, container.cpu],
        ["Memory", container.memory, container.memory],
        ["PID namespace", container.pidNamespace, container.pidNamespace],
        ["Network namespace", container.networkNamespace, container.networkNamespace],
      ], `Container ${container.name}`));
      body.append(el("h3", "w-heading", "Container processes"));
      if (container.processes.length) {
        const ul = el("ul", "w-list is-plain");
        for (const process of container.processes) {
          const li = el("li");
          li.append(el("code", null, String(process.pid)));
          li.append(el("small", null, process.name));
          ul.append(li);
        }
        body.append(ul);
      } else {
        body.append(el("p", "w-dock-note", "None listed while the container is stopped."));
      }
      dock.append(body);
      const foot = el("div", "w-dock-foot");
      for (const [label, action] of [["Start", "start"], ["Stop", "stop"], ["Restart", "restart"]]) {
        const button = el("button", "w-button", label);
        button.type = "button";
        const allowed = action === "start" ? container.state !== "running" : container.state === "running";
        button.disabled = !allowed;
        button.addEventListener("click", () => openDialog(containerSpec(container, action)));
        foot.append(button);
      }
      dock.append(foot);
      return;
    }
    const service = SERVICES.find((item) => item.name === selected.name && item.scope === selected.scope);
    if (!service) { state.selected = null; dock.hidden = true; return; }
    dock.append(dockHead("Service Properties", "w-icon-service", close));
    const body = el("div", "w-dock-body");
    body.append(el("p", "w-heading", service.name));
    body.append(factsTable([
      ["Scope", service.scope, service.scope],
      ["State", service.state, service.state],
      ["PID", service.pid == null ? "—" : String(service.pid), service.pid == null ? null : String(service.pid)],
      ["Description", service.description, service.description],
    ], `Service ${service.name}`));
    body.append(el("p", "w-dock-note", "Interruptive controls ask first; the system may ask for authorization."));
    dock.append(body);
    const foot = el("div", "w-dock-foot");
    for (const [label, action] of [["Start", "start"], ["Stop", "stop"], ["Restart", "restart"]]) {
      const button = el("button", "w-button", label);
      button.type = "button";
      const running = service.state.startsWith("active");
      button.disabled = action === "start" ? running : !running;
      button.addEventListener("click", () => openDialog(serviceSpec(service, action)));
      foot.append(button);
    }
    dock.append(foot);
  }

  // The ending entries of the Signal and End menus: the exact target and what the application would ask of the system, then the confirmation.
  function endTaskSpec(process, tree) {
    const list = tree ? [process, ...descendants(process.pid)] : [process];
    const title = tree ? "End process tree?" : "End task?";
    const caution = tree
      ? `${list.length === 1 ? "The process" : `The process and its ${list.length - 1} descendant${list.length === 2 ? "" : "s"}`} would receive TERM, children first.`
      : `${process.name} would receive TERM (SIGTERM) and be asked to exit; unsaved work could be lost.`;
    return {
      title,
      target: `${process.name} · PID ${process.pid}`,
      caution,
      action: tree ? "End process tree" : "End task",
      screen: "actions",
      outcome: tree
        ? `${list.map((item) => item.name).join(", ")} would receive TERM, children first. Nothing was changed in this model.`
        : `${process.name} · PID ${process.pid} would receive TERM and be asked to exit. Nothing was changed in this model.`,
    };
  }
  function forceSpec(process) {
    return {
      title: "Force end?",
      target: `${process.name} · PID ${process.pid}`,
      caution: "The process stops immediately without saving its work.",
      action: "Force end",
      screen: "actions",
      outcome: `${process.name} · PID ${process.pid} would receive KILL. Nothing was changed in this model.`,
    };
  }

  // ---------------------------------------------------------------------------------------------------- menus of the lists
  function processMenu(process) {
    const parent = process.parent == null ? null : byPid(process.parent);
    const signal = (label, hint, text) => ({ title: label, hint, run: () => say(`${process.name} · PID ${process.pid} ${text}. Nothing was changed in this model.`) });
    return [
      { title: "Signal", children: [
        { title: "End task", hint: "TERM", run: () => openDialog(endTaskSpec(process, false)) },
        { title: "End process tree", hint: "TERM", run: () => openDialog(endTaskSpec(process, true)) },
        { title: "Force end", hint: "KILL", run: () => openDialog(forceSpec(process)) },
        { separator: true },
        // The model's processes all run, so the one of Suspend and Resume offered is Suspend.
        signal("Suspend", "STOP", "would be paused (STOP)"),
        signal("Hang up", "HUP", "would receive HUP"),
        signal("Interrupt", "INT", "would receive INT"),
        signal("User signal 1", "USR1", "would receive USR1"),
        signal("User signal 2", "USR2", "would receive USR2"),
      ] },
      { title: "Priority", children: PRIORITIES.map((priority) => ({
        title: priority, checkable: true, checked: priority === "Normal",
        run: () => say(`Priority of ${process.name} would become ${priority}. Nothing was changed in this model.`),
      })) },
      { title: "Copy", children: [
        { title: "PID", run: () => copy(String(process.pid), "the PID") },
        { title: "Name", run: () => copy(process.name, "the name") },
        { title: "Command line", run: () => copy(process.command, "the command line") },
        { title: "Executable path", run: () => copy(process.image, "the executable path") },
      ] },
      { title: "Go to parent process", disabled: parent == null, run: () => { if (parent) selectProcess(parent.pid); } },
      { title: "Open file location", run: () => say(`${process.image}: the application would open the folder that holds this executable in your file manager.`) },
      { title: "Executable", children: [
        { title: "Inspect executable / API", run: () => say("The application would read the executable's structure on request; this model has no file to read.") },
        { title: "Compute SHA-256", run: () => say("The application would stream the executable's checksum on request; this model has no file to read.") },
      ] },
      { title: "Properties", run: () => selectProcess(process.pid) },
    ];
  }

  function appMenu(expanded) {
    const rootProcess = byPid(APP.root);
    const endAll = (force) => {
      const action = force ? "Force end all" : "End all";
      openDialog({
        title: force ? "Force end all processes?" : "End all processes?",
        target: `${APP.name} · ${APP.members.length} processes`,
        caution: force
          ? "These processes would stop immediately. Unsaved work could be lost."
          : "These processes would be asked to exit, children first.",
        action,
        screen: "actions",
        outcome: `The application would ask ${APP.members.length} processes to stop. Nothing was changed in this model.`,
      });
    };
    return [
      { title: expanded ? "Collapse" : "Expand", run: () => toggleApplication() },
      { title: "End", children: [
        { title: "End all processes", run: () => endAll(false) },
        { title: "Force end all processes", run: () => endAll(true) },
        { separator: true },
        { title: "End process tree", run: () => openDialog(endTaskSpec(rootProcess, true)) },
      ] },
      { title: "Copy", children: [
        { title: "Name", run: () => copy(APP.name, "the name") },
        { title: "Application ID", run: () => copy(APP.id, "the application ID") },
        { title: "Root PID", run: () => copy(String(APP.root), "the root PID") },
        { title: "All PIDs", run: () => copy(APP.members.join("\n"), "all PIDs") },
        { title: "Executable path", run: () => copy(rootProcess.image, "the executable path") },
      ] },
      { title: "Properties", run: () => selectProcess(APP.root) },
    ];
  }

  function containerMenu(container) {
    const running = container.state === "running";
    return [
      { title: "Start", disabled: running, run: () => openDialog(containerSpec(container, "start")) },
      { title: "Stop", disabled: !running, run: () => openDialog(containerSpec(container, "stop")) },
      { title: "Restart", disabled: !running, run: () => openDialog(containerSpec(container, "restart")) },
      { title: "Properties", run: () => selectContainer(container.name) },
    ];
  }

  function serviceMenu(service) {
    const running = service.state.startsWith("active");
    return [
      { title: "Start", disabled: running, run: () => openDialog(serviceSpec(service, "start")) },
      { title: "Stop", disabled: !running, run: () => openDialog(serviceSpec(service, "stop")) },
      { title: "Restart", disabled: !running, run: () => openDialog(serviceSpec(service, "restart")) },
      { title: "Properties", run: () => selectService(service.name, service.scope) },
    ];
  }

  function openRowMenu(event, row, items, label) {
    const box = root.getBoundingClientRect();
    const x = event ? event.clientX - box.left : 24;
    const y = event ? event.clientY - box.top : 60;
    openMenu(items, { x, y, anchor: row || null, label });
  }

  // ---------------------------------------------------------------------------------------------------- Services and Containers
  const serviceRows = $("#w-service-rows");
  const serviceEmpty = $("#w-service-empty");
  const containerRows = $("#w-container-rows");
  const containerEmpty = $("#w-container-empty");

  function serviceStateLabel() {
    return state.serviceState ? state.serviceState : "All states";
  }
  function containerStateLabel() {
    return state.containerState ? state.containerState : "All states";
  }

  function renderServices({ focus = null } = {}) {
    if (!serviceRows) return { total: 0 };
    for (const chip of $$("[data-scope]")) chip.setAttribute("aria-pressed", chip.dataset.scope === state.scope ? "true" : "false");
    const filter = $('[data-act="service-state"]');
    if (filter) filter.textContent = `State filter: ${serviceStateLabel()}`;
    const list = SERVICES.filter((service) => service.scope === state.scope)
      .filter((service) => !state.serviceState || service.state.includes(state.serviceState))
      .filter((service) => matches(`${service.name} ${service.description} ${service.state}`));
    serviceRows.replaceChildren();
    for (const service of list) {
      const tr = el("tr");
      tr.dataset.service = service.name;
      tr.dataset.scope = service.scope;
      tr.tabIndex = 0;
      if (state.selected?.kind === "service" && state.selected.name === service.name) tr.setAttribute("aria-selected", "true");
      const nameCell = el("td");
      const name = el("div", "w-name");
      name.append(icon("w-icon-service"));
      name.append(el("span", "w-service-name", service.name));
      nameCell.append(name);
      tr.append(nameCell);
      tr.append(cell(service.pid == null ? "—" : String(service.pid), "w-num w-col-pid"));
      const stateCell = cell(service.state, service.state === "failed" ? "w-state-bad" : service.state.startsWith("active") ? "w-state-ok" : null);
      tr.append(stateCell);
      tr.append(cell(service.description, "w-col-desc"));
      serviceRows.append(tr);
    }
    orderCells(serviceRows);
    serviceEmpty.hidden = list.length > 0;
    serviceEmpty.textContent = state.query ? "No matching services. Edit or clear the service filter." : "No services in this scope. Select another scope or refresh the list.";
    const note = $("#w-service-note");
    if (note) note.textContent = `${list.length} services · ${state.scope} scope · example data`;
    if (focus) serviceRows.querySelector(`tr[data-service="${CSS.escape(focus)}"]`)?.focus({ preventScroll: true });
    return { total: list.length };
  }

  function selectService(name, scope) {
    state.selected = { kind: "service", name, scope };
    renderDock();
    renderServices({ focus: name });
    notify();
  }

  function renderContainers({ focus = null } = {}) {
    if (!containerRows) return { total: 0 };
    for (const chip of $$("[data-engine]")) chip.setAttribute("aria-pressed", chip.dataset.engine === state.engine ? "true" : "false");
    const filter = $('[data-act="container-state"]');
    if (filter) filter.textContent = `State filter: ${containerStateLabel()}`;
    const list = CONTAINERS.filter((container) => state.engine === "All" || container.engine === state.engine)
      .filter((container) => !state.containerState || container.state === state.containerState)
      .filter((container) => matches(`${container.name} ${container.image} ${container.engine} ${container.state}`));
    containerRows.replaceChildren();
    for (const container of list) {
      const tr = el("tr");
      tr.dataset.container = container.name;
      tr.tabIndex = 0;
      if (state.selected?.kind === "container" && state.selected.name === container.name) tr.setAttribute("aria-selected", "true");
      const nameCell = el("td");
      const name = el("div", "w-name");
      name.append(icon("w-icon-container"));
      name.append(el("span", "w-container-name", container.name));
      nameCell.append(name);
      tr.append(nameCell);
      tr.append(cell(container.image, "w-col-image"));
      tr.append(cell(container.engine));
      tr.append(cell(container.state, container.state === "running" ? "w-state-ok" : "w-state-bad"));
      containerRows.append(tr);
    }
    orderCells(containerRows);
    containerEmpty.hidden = list.length > 0;
    containerEmpty.textContent = state.query ? "No matching containers. Edit or clear the filter." : "No containers in this filter. Select another engine or refresh the list.";
    const note = $("#w-container-note");
    if (note) note.textContent = `${list.length} container${list.length === 1 ? "" : "s"} · Docker: connected · Podman: connected · example data`;
    if (focus) containerRows.querySelector(`tr[data-container="${CSS.escape(focus)}"]`)?.focus({ preventScroll: true });
    return { total: list.length };
  }

  function selectContainer(name) {
    state.selected = { kind: "container", name };
    renderDock();
    renderContainers({ focus: name });
    notify();
  }

  // ---------------------------------------------------------------------------------------------------- Performance
  const deviceList = $("#w-device-list");
  const graphList = $("#w-graph-list");
  const measureRows = $("#w-measure-rows");

  function seriesPath(series) {
    const line = svgEl("path");
    line.setAttribute("class", "w-line");
    line.setAttribute("stroke", colourOf(series.color));
    line.setAttribute("vector-effect", "non-scaling-stroke");
    return line;
  }

  function deviceReading(ids) {
    return ids.map((id) => formatValue(SERIES_BY_ID[id], seriesValue(id))).filter(value => value !== "Unavailable").join(" · ") || "Unavailable";
  }

  function paintDeviceSpark(svg, ids) {
    const lines = svg.querySelectorAll(".w-line");
    ids.forEach((id, index) => {
      const series = SERIES_BY_ID[id];
      lines[index].setAttribute("d", pathFor(series.values, [series.min, series.max], false).line);
    });
  }

  function sparkFor(ids, device = false) {
    const svg = svgEl("svg");
    svg.setAttribute("class", "w-spark");
    svg.setAttribute("viewBox", "0 0 100 40");
    svg.setAttribute("preserveAspectRatio", "none");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("focusable", "false");
    if (device) {
      svg.append(...ids.map((id) => seriesPath(SERIES_BY_ID[id])));
      paintDeviceSpark(svg, ids);
    } else {
      const area = svgEl("path");
      area.setAttribute("class", "w-area");
      svg.append(area, seriesPath(SERIES_BY_ID[ids[0]]));
      paintSpark(svg, ids);
    }
    return svg;
  }

  function renderDevices() {
    deviceList.replaceChildren();
    const list = DEVICES.filter((device) => state.view !== "performance" || strongMatch(device));
    for (const device of list) {
      const button = el("button", "w-device");
      button.type = "button";
      button.setAttribute("aria-pressed", state.device === device.id ? "true" : "false");
      const ids = device.graphs[0];
      button.dataset.device = device.id;
      if (ids) button.append(sparkFor(ids, true));
      const words = el("span", "w-device-words");
      words.append(el("span", "w-device-name", device.name), el("span", "w-device-sum", device.description));
      if (ids) words.append(el("span", "w-device-reading", deviceReading(ids)));
      button.append(words);
      button.addEventListener("click", () => selectDevice(device.id));
      deviceList.append(button);
    }
    if (!list.length) deviceList.append(el("p", "w-dock-empty", "No matching devices"));
    return list;
  }

  function graphCard(ids) {
    const card = el("div", "w-graph");
    const head = el("div", "w-graph-head");
    const series = ids.map((id) => SERIES_BY_ID[id]);
    const units = Map.groupBy(series, (item) => item.unit);
    const grid = el("div", "w-plot-grid");
    const plot = el("div", "w-plot");
    const svg = svgEl("svg");
    svg.setAttribute("viewBox", "0 0 100 40");
    svg.setAttribute("preserveAspectRatio", "none");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("focusable", "false");
    plot.append(svg);
    grid.append(plot);
    const axes = [...units].map(([unit, entries], index) => {
      const labels = el("div", `w-ticks ${index ? "is-right" : "is-left"}`);
      labels.setAttribute("aria-label", `Scale: ${unit}`);
      labels.style.color = colourOf(entries[0].color);
      const ticks = Array.from({ length: 5 }, () => el("span"));
      labels.append(...ticks);
      index ? grid.append(labels) : grid.prepend(labels);
      return { unit, ticks, ids: entries.map((item) => item.id) };
    });
    const rows = series.map((item) => {
      const row = el("div", "w-series");
      const dot = el("i");
      dot.style.setProperty("--series", colourOf(item.color));
      const value = el("span", "w-series-value");
      const pin = el("button", "w-series-pin");
      pin.type = "button";
      function syncPin() {
        const pinned = state.pinned.has(item.id);
        pin.textContent = pinned ? "Remove quick graph" : "Add quick graph";
        pin.setAttribute("aria-pressed", String(pinned));
        pin.setAttribute("aria-label", `${pin.textContent}: ${item.label}`);
      }
      syncPin();
      pin.addEventListener("click", () => {
        if (!state.pinned.delete(item.id)) state.pinned.add(item.id);
        syncPin();
        renderQuick();
      });
      row.append(dot, el("span", "w-series-name", item.label), value, pin);
      head.append(row);
      const line = seriesPath(item);
      svg.append(line);
      return { item, line, value };
    });
    const caption = el("div", "w-caption");
    caption.append(el("span", null, "60 seconds ago"), el("span", null, "Latest sample"));
    card.append(head, grid, caption);
    const draw = () => {
      const bounds = new Map();
      for (const { unit, ticks, ids } of axes) {
        const range = boundsOf(unit, ids);
        bounds.set(unit, range);
        ticks.forEach((tick, index) => {
          tick.textContent = formatAxis(unit, range[1] - index * (range[1] - range[0]) / 4);
        });
      }
      for (const { item, line, value } of rows) {
        line.setAttribute("d", pathFor(item.values, bounds.get(item.unit), false).line);
        value.textContent = formatValue(item, item.values.at(-1));
      }
    };
    draw();
    return { card, draw };
  }

  function renderMeasures(device) {
    measureRows.replaceChildren();
    state.measureRefs = [];
    for (const measure of device.measures) {
      const tr = el("tr");
      tr.append(el("th", null, measure.label));
      const series = measure.series ? SERIES_BY_ID[measure.series] : null;
      const text = () => (series ? formatValue(series, series.values.at(-1)) : typeof measure.text === "function" ? measure.text() : measure.text || "Unavailable");
      const valueCell = el("td", "w-num", text());
      if (valueCell.textContent === "Unavailable") valueCell.classList.add("w-unavailable");
      tr.append(valueCell);
      measureRows.append(tr);
      if (series) state.measureRefs.push({ series, cell: valueCell });
    }
  }

  function renderPerformance({ focus = null } = {}) {
    const list = renderDevices();
    const chosen = DEVICE_BY_ID[state.device] && strongMatch(DEVICE_BY_ID[state.device]) ? DEVICE_BY_ID[state.device] : list[0];
    if (!chosen) {
      graphList.replaceChildren();
      measureRows.replaceChildren();
      $("#w-device-title").textContent = "No matching devices";
      $("#w-device-desc").textContent = "";
      state.graphRefs = [];
      return { total: 0 };
    }
    if (chosen.id !== state.device) state.device = chosen.id;
    for (const button of $$(".w-device", deviceList)) button.setAttribute("aria-pressed", String(button.dataset.device === chosen.id));
    $("#w-device-title").textContent = chosen.name;
    $("#w-device-desc").textContent = chosen.description;
    graphList.replaceChildren();
    state.graphRefs = chosen.graphs.map((group) => {
      const { card, draw } = graphCard(group);
      graphList.append(card);
      return draw;
    });
    renderMeasures(chosen);
    if (focus) {
      const button = $$(".w-device", deviceList).find((item) => item.querySelector(".w-device-name").textContent === focus);
      button?.focus({ preventScroll: true });
    }
    return { total: list.length };
  }

  function renderDeviceDock() {
    const open = Boolean(state.devicesOpen);
    const devices = $("#w-devices");
    devices.hidden = !open;
    const toggle = $('[data-act="devices"]');
    toggle.setAttribute("aria-pressed", String(open));
    toggle.setAttribute("aria-label", open ? "Hide hardware selector" : "Show hardware selector");
  }

  function strongMatch(device) {
    return matches(`${device.name} ${device.description}`);
  }

  function selectDevice(id) {
    state.device = id;
    const focus = DEVICE_BY_ID[id]?.name;
    if (state.view !== "performance") {
      state.query = "";
      findBox.textContent = "";
      view("performance", { deviceFocus: focus });
      return;
    }
    renderPerformance({ focus });
  }

  // ---------------------------------------------------------------------------------------------------- updates once a second
  function paintQuick() {
    for (const card of $$(".w-qcard", $("#w-quick"))) {
      const id = card.dataset.metric;
      const series = SERIES_BY_ID[id];
      paintSpark(card.querySelector(".w-spark"), [id]);
      card.querySelector(".w-qvalue").textContent = formatValue(series, series.values.at(-1));
    }
  }

  function renderQuick() {
    const quick = $("#w-quick");
    quick.hidden = !state.quick || !state.pinned.size;
    const toggle = $('[data-act="quick"]');
    if (toggle) toggle.setAttribute("aria-pressed", String(!quick.hidden));
    if (quick.hidden) return;
    quick.replaceChildren();
    for (const id of state.pinned) {
      const item = SERIES_BY_ID[id];
      const card = el("div", "w-qcard");
      card.dataset.metric = id;
      const kind = id.split(".")[0];
      card.append(el("span", "w-qname", `${kind === "mem" ? "Memory" : kind.toUpperCase()} · ${item.label}`),
        el("span", "w-qvalue"), sparkFor([id]));
      quick.append(card);
    }
    paintQuick();
  }

  function tick() {
    if (document.hidden || calm.matches) return;
    for (const series of SERIES) {
      const current = series.values.at(-1);
      const value = current == null ? series.base : current;
      let next = value + (series.base - value) * 0.06 + (Math.random() - 0.5) * series.step;
      if (Math.random() < 0.05) next += series.step * Math.random() * 1.6;
      next = Math.min(series.max, Math.max(series.min, next));
      if (series.gaps && Math.random() < 0.035) next = null;
      series.values.push(next);
      series.values.shift();
    }
    if (state.view === "performance") {
      for (const draw of state.graphRefs) draw();
      for (const { series, cell } of state.measureRefs) {
        cell.textContent = formatValue(series, series.values.at(-1));
        cell.classList.toggle("w-unavailable", cell.textContent === "Unavailable");
      }
      for (const button of $$(".w-device", deviceList)) {
        const ids = DEVICE_BY_ID[button.dataset.device]?.graphs[0];
        const spark = button.querySelector(".w-spark");
        if (ids && spark) {
          paintDeviceSpark(spark, ids);
          button.querySelector(".w-device-reading").textContent = deviceReading(ids);
        }
      }
    }
    if (state.quick) paintQuick();
    for (const item of state.dockSeries) {
      const series = item.series;
      const current = series.values.at(-1);
      const value = current == null ? series.base : current;
      let next = value + (series.base - value) * 0.08 + (Math.random() - 0.5) * series.step;
      next = Math.min(series.max, Math.max(series.min, next));
      series.values.push(next);
      series.values.shift();
      item.draw();
    }
  }
  setInterval(tick, 1000);

  // ---------------------------------------------------------------------------------------------------- the views and their tabs
  const tabs = $$(".appwin-tabs .w-tab");

  // Use measured slots, not the translated faces, while the pointer is captured.
  // This is a disposable model: keep the order across re-renders but never write preferences.
  const headerRows = $$(".w-apps thead tr, .w-services thead tr, .w-containers thead tr");
  for (const row of headerRows) {
    [...row.cells].forEach((cell, index) => {
      cell.dataset.column = index;
      cell.tabIndex = 0;
      cell.title = "Drag to move, or use Alt + Left / Right";
    });
  }
  function orderCells(body) {
    const order = [...body.closest("table").tHead.rows[0].cells].map(th => Number(th.dataset.column));
    if (order.every((index, i) => index === i)) return;
    for (const row of body.rows) {
      const cells = [...row.cells];
      if (cells.length === order.length) row.append(...order.map(index => cells[index]));
    }
  }
  function moveItem(source, target) {
    if (!target || source === target) return;
    const strip = source.parentElement;
    const before = [...strip.children].indexOf(source) > [...strip.children].indexOf(target);
    strip.insertBefore(source, before ? target : target.nextSibling);
    if (source.matches(".w-tab")) tabs.splice(0, tabs.length, ...strip.children);
    else if (strip.closest(".w-apps")) renderApps();
    else if (strip.closest(".w-services")) renderServices();
    else renderContainers();
    say("Moved " + source.textContent.trim() + (before ? " before " : " after ") + target.textContent.trim() + ".");
  }
  let drag = null;
  let suppressClick = false;
  function finishMove(commit) {
    if (!drag) return;
    const { source, target, slots, pointer, active } = drag;
    drag = null;
    if (source.hasPointerCapture(pointer)) source.releasePointerCapture(pointer);
    for (const { item } of slots) {
      item.classList.remove("w-lifted", "w-insert-before", "w-insert-after");
      item.style.removeProperty("transform");
    }
    if (active && commit) moveItem(source, target);
  }
  root.addEventListener("pointerdown", event => {
    if (!event.isPrimary || event.button !== 0 || drag) return;
    suppressClick = false;
    const source = event.target.closest(".w-tab, th[data-column]");
    if (!source) return;
    const slots = [...source.parentElement.children].filter(item => item.offsetWidth)
      .map(item => ({ item, box: item.getBoundingClientRect() }));
    if (slots.length < 2) return;
    source.setPointerCapture(event.pointerId);
    drag = { source, slots, x: event.clientX, y: event.clientY, pointer: event.pointerId };
  });
  root.addEventListener("pointermove", event => {
    if (!drag || drag.pointer !== event.pointerId) return;
    const { source, slots } = drag;
    const dx = event.clientX - drag.x, dy = event.clientY - drag.y;
    if (!drag.active && Math.hypot(dx, dy) < 5) return;
    drag.active = suppressClick = true;
    const top = slots[0].box.top, bottom = slots[0].box.bottom;
    const inside = event.clientY >= top - 15 && event.clientY <= bottom + 15 &&
      event.clientX >= slots[0].box.left - 10 && event.clientX <= slots.at(-1).box.right + 10;
    const to = inside ? slots.findIndex(({box}, i) => i === slots.length - 1 || event.clientX < (box.right + slots[i+1].box.left) / 2) : -1;
    const from = slots.findIndex(({item}) => item === source);
    drag.target = slots[to]?.item;
    source.classList.add("w-lifted");
    source.style.transform = "translate(" + dx + "px, " + Math.max(-6, Math.min(6, dy)) + "px)";
    slots.forEach(({item}, index) => {
      item.classList.toggle("w-insert-before", index === to && to < from);
      item.classList.toggle("w-insert-after", index === to && to > from);
    });
  });
  root.addEventListener("pointerup", event => { if (drag?.pointer === event.pointerId) finishMove(true); });
  root.addEventListener("lostpointercapture", event => { if (drag?.pointer === event.pointerId) finishMove(false); });
  window.addEventListener("blur", () => finishMove(false));
  root.addEventListener("click", event => {
    if (suppressClick && event.detail) { event.stopImmediatePropagation(); event.preventDefault(); }
    suppressClick = false;
  }, true);
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && drag) {
      event.preventDefault(); event.stopImmediatePropagation(); finishMove(false);
    }
  }, true);

  const panels = $$(".w-view");
  const findBar = $("#w-find");
  const findBox = $("#w-find-box");
  const PLACEHOLDERS = { apps: "Filter processes", performance: "Filter devices", services: "Filter services", containers: "Filter containers" };

  function view(name, { focus = false, deviceFocus = null } = {}) {
    state.view = name;
    if (name === "performance") state.devicesOpen ??= true;
    renderDeviceDock();
    // The properties panel belongs to the view that can select something: a process on Apps, a service on Services, a
    // container on Containers. Moving to another view closes a panel of the wrong kind, as the application's does.
    const wanted = name === "apps" ? "process" : name === "services" ? "service" : name === "containers" ? "container" : null;
    if (state.selected && state.selected.kind !== wanted) {
      state.selected = null;
      renderDock();
    }
    for (const tab of tabs) {
      const on = tab.dataset.view === name;
      tab.setAttribute("aria-selected", on ? "true" : "false");
      tab.tabIndex = on ? 0 : -1;
    }
    for (const panel of panels) panel.hidden = panel.dataset.view !== name;
    findBox.dataset.placeholder = PLACEHOLDERS[name] || "Filter this list";
    if (name === "apps") renderApps();
    else if (name === "performance") renderPerformance({ focus: deviceFocus });
    else if (name === "services") renderServices();
    else renderContainers();
    if (name !== "performance" && state.devicesOpen) renderDevices();
    if (focus) $(`#w-tab-${name}`)?.focus();
    say(HINTS[name] || HINTS.apps);
    notify();
  }

  function applyQuery() {
    state.query = findBox.textContent.replace(/\s+/g, " ").replace(/^\s+/, "");
    let result = { total: 0 };
    if (state.view === "apps") {
      result = renderApps();
      if (state.query) say(`${result.total} of ${PROCESSES.length} processes match “${state.query}”.`);
    } else if (state.view === "performance") {
      result = renderPerformance();
      if (state.query) say(`${result.total} of ${DEVICES.length} devices match “${state.query}”.`);
    } else if (state.view === "services") {
      result = renderServices();
      if (state.query) say(`${result.total} services match “${state.query}” in the ${state.scope} scope.`);
    } else {
      result = renderContainers();
      if (state.query) say(`${result.total} containers match “${state.query}”.`);
    }
  }

  function openFind({ focus = true } = {}) {
    findBar.hidden = false;
    $('[data-act="find"]')?.setAttribute("aria-expanded", "true");
    findBox.dataset.placeholder = PLACEHOLDERS[state.view] || "Filter this list";
    if (focus) {
      findBox.focus({ preventScroll: true });
      const range = document.createRange();
      range.selectNodeContents(findBox);
      range.collapse(false);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
    }
  }
  function closeFind({ restore = true } = {}) {
    const hadFocus = findBox.contains(document.activeElement);
    findBar.hidden = true;
    findBox.textContent = "";
    state.query = "";
    $('[data-act="find"]')?.setAttribute("aria-expanded", "false");
    if (state.view === "apps") renderApps();
    else if (state.view === "performance") renderPerformance();
    else if (state.view === "services") renderServices();
    else renderContainers();
    if (restore && hadFocus) $('[data-act="find"]')?.focus();
  }
  findBox.addEventListener("input", applyQuery);
  findBox.addEventListener("keydown", (event) => {
    if (event.key === "Enter") { event.preventDefault(); return; }
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeFind(); say("Search cleared."); }
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !root.contains(event.target)) {
      if (state.menu) { event.preventDefault(); closeMenu(); return; }
      if (state.dialog) { event.preventDefault(); closeDialog(); return; }
      if (!settingsLayer.hidden) { event.preventDefault(); closeSettings(); return; }
    }
    if (!((event.ctrlKey || event.metaKey) && !event.altKey && (event.key === "f" || event.key === "F"))) return;
    if (!(state.inView || root.contains(document.activeElement))) return;
    event.preventDefault();
    openFind();
  });

  // ---------------------------------------------------------------------------------------------------- window chrome
  const settingsLayer = $("#w-settings");
  const coverEl = $("#w-cover");
  const coverLine = $("#w-cover-line");
  const coverButton = $('[data-act="cover-restore"]');

  function syncAccentInk() {
    forgetColours();
    const colour = getComputedStyle(root).getPropertyValue("--w-accent").trim() || "#74C5EE";
    root.style.setProperty("--w-accent-ink", inkOn(colour));
  }
  function inkOn(colour) {
    const channels = parseColour(colour);
    if (!channels) return "#151A3A";
    const linear = (value) => { const channel = value / 255; return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4; };
    const luminance = 0.2126 * linear(channels[0]) + 0.7152 * linear(channels[1]) + 0.0722 * linear(channels[2]);
    const midnight = 0.2126 * linear(0x15) + 0.7152 * linear(0x1a) + 0.0722 * linear(0x3a);
    const onMidnight = (luminance + 0.05) / (midnight + 0.05);
    const onWhite = 1.05 / (luminance + 0.05);
    return onMidnight >= onWhite ? "#151A3A" : "#FFFFFF";
  }
  function redrawCharts() {
    syncAccentInk();
    if (state.view === "performance") renderPerformance();
    renderQuick();
    if (state.selected) renderDock();
  }

  $("#w-settings").addEventListener("click", (event) => {
    if (event.target === settingsLayer) closeSettings();
  });
  settingsLayer.addEventListener("keydown", (event) => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeSettings(); return; }
    if (event.key !== "Tab") return;
    const focusables = $$("button", settingsLayer);
    if (!focusables.length) return;
    const at = focusables.indexOf(document.activeElement);
    event.preventDefault();
    focusables[(at + (event.shiftKey ? focusables.length - 1 : 1)) % focusables.length].focus();
  });

  function openSettings() {
    state.settingsReturn = document.activeElement;
    settingsLayer.hidden = false;
    $('[data-act="settings"]')?.setAttribute("aria-pressed", "true");
    const chip = $(".w-swatch[aria-pressed='true']", settingsLayer) || $(".w-swatch", settingsLayer);
    chip?.focus();
  }
  function closeSettings() {
    settingsLayer.hidden = true;
    $('[data-act="settings"]')?.setAttribute("aria-pressed", "false");
    const back = state.settingsReturn;
    state.settingsReturn = null;
    if (back && back.isConnected) back.focus();
  }

  function cover(kind, from) {
    state.cover = kind;
    state.coverReturn = from || document.activeElement;
    coverLine.textContent = kind === "min"
      ? "Minimized. The real window would leave the screen; this model stays in the hero."
      : "Closed. The real application would quit; this page and the site stay where they are.";
    coverButton.textContent = kind === "min" ? "Restore the window" : "Open Heresia again";
    coverEl.hidden = false;
    root.classList.toggle("is-minimized", kind === "min");
    root.classList.toggle("is-closed", kind === "close");
    coverButton.focus();
    say(kind === "min" ? "Minimized in the model; nothing was closed." : "Closed in the model; nothing was quit.");
  }
  function uncover() {
    if (!state.cover) return;
    const back = state.coverReturn;
    const kind = state.cover;
    state.cover = null;
    state.coverReturn = null;
    coverEl.hidden = true;
    root.classList.remove("is-minimized", "is-closed");
    say(kind === "min" ? "Restored. The model is where it was." : "Opened again on example data.");
    if (back && back.isConnected) back.focus();
  }

  function toggleMaximize(from) {
    const maximize = !root.classList.contains("is-max");
    root.classList.toggle("is-max", maximize);
    document.getElementById("tour")?.classList.toggle("is-max", maximize);
    const button = $('[data-act="maximize"]');
    button.setAttribute("aria-pressed", maximize ? "true" : "false");
    button.setAttribute("aria-label", maximize ? "Restore window" : "Maximize window");
    void from;
    say(maximize ? "Maximized in the model: the window takes the hero's whole width. Restore it with the green disc." : "Restored to the hero's column.");
  }

  // ---------------------------------------------------------------------------------------------------- clicks and keys
  function toggleApplication() {
    if (state.query) { say("Clear the filter to collapse the application."); return; }
    if (state.expanded.has(APP.id)) state.expanded.delete(APP.id); else state.expanded.add(APP.id);
    renderApps({ focus: APP.id });
  }

  function anchorPoint(element) {
    const box = element.getBoundingClientRect();
    const frame = root.getBoundingClientRect();
    return { x: box.left - frame.left, y: box.top - frame.top + box.height + 4, right: box.right - frame.left };
  }

  root.addEventListener("click", (event) => {
    const action = event.target.closest("[data-act]");
    if (action && root.contains(action)) {
      const what = action.dataset.act;
      if (what === "devices") {
        state.devicesOpen = !state.devicesOpen;
        renderDeviceDock();
        if (state.devicesOpen) renderDevices();
        say(state.devicesOpen ? "Hardware selector shown." : "Hardware selector hidden.");
        return;
      }
      if (what === "quick") {
        state.quick = !state.quick;
        renderQuick();
        say(state.quick ? "Quick graphs pinned beside the view." : "Quick graphs hidden.");
        return;
      }
      if (what === "more") {
        const anchor = action;
        if (state.menu?.anchor === anchor) { closeMenu(); return; }
        const point = anchorPoint(anchor);
        openMenu([
          { title: "Properties docked", checkable: true, checked: !state.undocked, run: () => {
            state.undocked = !state.undocked;
            $(".appwin-main").classList.toggle("is-undocked", state.undocked);
            if (state.undocked && !state.selected) say("The properties panel now floats over the list; select a row to open it.");
            else say(state.undocked ? "Properties float over the list." : "Properties dock beside the list.");
            if (state.undocked && state.selected) renderDock();
          } },
          { title: "Compact rows", checkable: true, checked: state.compact, run: () => {
            state.compact = !state.compact;
            root.classList.toggle("is-compact", state.compact);
            say(state.compact ? "Compact rows." : "Standard row height.");
          } },
          { title: "Quick graphs", checkable: true, checked: state.quick, run: () => { state.quick = !state.quick; renderQuick(); } },
          { separator: true },
          { title: "Reset this view", run: () => show("apps") },
        ], { x: Math.max(8, point.right - menuWidth()), y: point.y, anchor, label: "Actions for this view" });
        return;
      }
      if (what === "find") { openFind(); return; }
      if (what === "find-close") { closeFind(); say("Search cleared."); return; }
      if (what === "bell") {
        if (state.menu?.anchor === action) { closeMenu(); return; }
        const point = anchorPoint(action);
        openMenu([
          { title: "No notifications", disabled: true },
          { title: "Notices about actions appear here.", disabled: true },
        ], { x: Math.max(8, point.right - menuWidth()), y: point.y, anchor: action, label: "Notifications" });
        return;
      }
      if (what === "settings") { openSettings(); return; }
      if (what === "settings-close") { closeSettings(); return; }
      if (what === "minimize") { cover("min", action); return; }
      if (what === "maximize") { toggleMaximize(action); return; }
      if (what === "close") { cover("close", action); return; }
      if (what === "cover-restore") { uncover(); return; }
      if (what === "service-state" || what === "container-state") {
        const service = what === "service-state";
        const states = service ? [null, "active", "failed"] : [null, "running", "exited"];
        const anchor = action;
        if (state.menu?.anchor === anchor) { closeMenu(); return; }
        const point = anchorPoint(anchor);
        openMenu(states.map((value) => ({
          title: value == null ? "All states" : value === "active" ? "Only active" : value === "failed" ? "Only failed" : value === "running" ? "Only running" : "Only exited",
          checkable: true,
          checked: (service ? state.serviceState : state.containerState) === value,
          run: () => {
            if (service) { state.serviceState = value; renderServices(); }
            else { state.containerState = value; renderContainers(); }
            say(value == null ? "Showing every state." : `Showing only ${value}.`);
          },
        })), { x: point.x, y: point.y, anchor, label: service ? "State filter" : "Container state filter" });
        return;
      }
      if (what === "service-refresh") {
        say("Services re-read on example data; nothing on this computer was contacted.");
        return;
      }
      if (what === "container-refresh") {
        say("Containers re-read on example data; no engine was contacted.");
        return;
      }
      return;
    }
    if (event.target.closest(".appwin-menu")) return;
    const scope = event.target.closest(".w-chip[data-scope]");
    if (scope) { state.scope = scope.dataset.scope; renderServices(); return; }
    const engine = event.target.closest(".w-chip[data-engine]");
    if (engine) { state.engine = engine.dataset.engine; renderContainers(); return; }
    const tab = event.target.closest(".w-tab");
    if (tab) { view(tab.dataset.view); return; }
    const swatch = event.target.closest("[data-accent]");
    if (swatch) {
      for (const other of $$(".w-swatch", settingsLayer)) other.setAttribute("aria-pressed", other === swatch ? "true" : "false");
      root.dataset.accent = swatch.dataset.accent;
      redrawCharts();
      say(`Accent set to ${swatch.dataset.accent}. The window's gear disc takes it too.`);
      return;
    }
    const group = event.target.closest("tr[data-group]");
    if (group) {
      if (state.groups.has("background")) state.groups.delete("background"); else state.groups.add("background");
      renderApps();
      rowsBody.querySelector("tr[data-group] button")?.focus({ preventScroll: true });
      return;
    }
    const appRow = event.target.closest("tr[data-app]");
    if (appRow) { toggleApplication(); return; }
    const processRow = event.target.closest("tr[data-process]");
    if (processRow) { selectProcess(Number(processRow.dataset.process), { focus: Number(processRow.dataset.process) }); return; }
    const serviceRow = event.target.closest("tr[data-service]");
    if (serviceRow) { selectService(serviceRow.dataset.service, serviceRow.dataset.scope); return; }
    const containerRow = event.target.closest("tr[data-container]");
    if (containerRow) { selectContainer(containerRow.dataset.container); return; }
  });

  root.addEventListener("contextmenu", (event) => {
    const row = event.target.closest("tr");
    if (!row) return;
    if (row.dataset.process) {
      const process = byPid(Number(row.dataset.process));
      if (!process) return;
      event.preventDefault();
      selectProcess(process.pid, { focus: process.pid });
      const fresh = rowsBody.querySelector(`tr[data-process="${process.pid}"]`);
      openRowMenu(event, fresh, processMenu(process), `Actions for ${process.name}`);
      return;
    }
    if (row.dataset.app) {
      event.preventDefault();
      openRowMenu(event, row, appMenu(state.expanded.has(APP.id)), `Actions for ${APP.name}`);
      return;
    }
    if (row.dataset.service) {
      const service = SERVICES.find((item) => item.name === row.dataset.service);
      if (!service) return;
      event.preventDefault();
      selectService(service.name, service.scope);
      const fresh = serviceRows.querySelector(`tr[data-service="${CSS.escape(service.name)}"]`);
      openRowMenu(event, fresh, serviceMenu(service), `Actions for ${service.name}`);
      return;
    }
    if (row.dataset.container) {
      const container = CONTAINERS.find((item) => item.name === row.dataset.container);
      if (!container) return;
      event.preventDefault();
      selectContainer(container.name);
      const fresh = containerRows.querySelector(`tr[data-container="${CSS.escape(container.name)}"]`);
      openRowMenu(event, fresh, containerMenu(container), `Actions for ${container.name}`);
    }
  });

  root.addEventListener("keydown", (event) => {
    const tab = event.target.closest(".w-tab");
    const movable = tab || event.target.closest("th[data-column]");
    if (movable && event.altKey && ["ArrowLeft", "ArrowRight"].includes(event.key)) {
      event.preventDefault();
      const shown = [...movable.parentElement.children].filter(item => item.offsetWidth);
      moveItem(movable, shown[shown.indexOf(movable) + (event.key === "ArrowLeft" ? -1 : 1)]);
      movable.focus({ preventScroll: true });
      return;
    }
    if (tab && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
      event.preventDefault();
      const at = tabs.indexOf(tab);
      const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : (at + (event.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length;
      tabs[next].focus();
      view(tabs[next].dataset.view, { focus: true });
      return;
    }
    const row = event.target.closest("tr");
    if (row && event.target === row) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const candidates = [...rowsBody.querySelectorAll("tr[data-process],tr[data-app]"), ...serviceRows.querySelectorAll("tr[data-service]"), ...containerRows.querySelectorAll("tr[data-container]")].filter((item) => item.offsetParent !== null);
        const at = candidates.indexOf(row);
        const next = candidates[at + (event.key === "ArrowDown" ? 1 : -1)];
        next?.focus();
        return;
      }
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        if (row.dataset.app) toggleApplication();
        else if (row.dataset.process) selectProcess(Number(row.dataset.process), { focus: Number(row.dataset.process) });
        else if (row.dataset.service) selectService(row.dataset.service, row.dataset.scope);
        else if (row.dataset.container) selectContainer(row.dataset.container);
        return;
      }
      if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        event.preventDefault();
        const point = anchorPoint(row);
        const at = { x: 12, y: point.y, anchor: row };
        if (row.dataset.process) {
          const process = byPid(Number(row.dataset.process));
          if (process) { selectProcess(process.pid, { focus: process.pid }); const fresh = rowsBody.querySelector(`tr[data-process="${process.pid}"]`); openMenu(processMenu(process), { ...at, anchor: fresh || row, label: `Actions for ${process.name}` }); }
        } else if (row.dataset.app) {
          openMenu(appMenu(state.expanded.has(APP.id)), { ...at, label: `Actions for ${APP.name}` });
        } else if (row.dataset.service) {
          const service = SERVICES.find((item) => item.name === row.dataset.service);
          if (service) { selectService(service.name, service.scope); const fresh = serviceRows.querySelector(`tr[data-service="${CSS.escape(service.name)}"]`); openMenu(serviceMenu(service), { ...at, anchor: fresh || row, label: `Actions for ${service.name}` }); }
        } else if (row.dataset.container) {
          const container = CONTAINERS.find((item) => item.name === row.dataset.container);
          if (container) { selectContainer(container.name); const fresh = containerRows.querySelector(`tr[data-container="${CSS.escape(container.name)}"]`); openMenu(containerMenu(container), { ...at, anchor: fresh || row, label: `Actions for ${container.name}` }); }
        }
        return;
      }
    }
    if (event.key === "Escape") {
      if (state.menu) { event.preventDefault(); closeMenu(); return; }
      if (state.dialog) { event.preventDefault(); closeDialog(); return; }
      if (!settingsLayer.hidden) { event.preventDefault(); closeSettings(); return; }
      if (state.cover) { event.preventDefault(); uncover(); return; }
      if (!findBar.hidden) { event.preventDefault(); closeFind(); say("Search cleared."); }
    }
  });

  // A press outside any open menu or overlay closes it, as the application's scrims do.
  root.addEventListener("pointerdown", (event) => {
    if (state.menu && !event.target.closest(".appwin-menu") && !event.target.closest("[data-act='more'],[data-act='bell'],[data-act='service-state'],[data-act='container-state']")) closeMenu({ restore: false });
  });

  // ---------------------------------------------------------------------------------------------------- screens and the outside world
  const HINTS = {
    apps: "Example data. Select a row for its Properties; right-click a row for the process menu.",
    performance: "These graphs are generated numbers; a gap stays a gap rather than becoming a zero.",
    services: "System and user services on example data; listing them changes nothing.",
    containers: "Docker and Podman on example data, through their local sockets only.",
    actions: "The exact target is named and Cancel is the default. Confirming changes nothing here.",
  };

  function show(name) {
    // A showcase can switch theme and capture the same view before the observer runs.
    syncAccentInk();
    closeMenu({ restore: false });
    closeDialog(false);
    settingsLayer.hidden = true;
    $('[data-act="settings"]')?.setAttribute("aria-pressed", "false");
    if (state.cover) uncover();
    findBar.hidden = true;
    findBox.textContent = "";
    state.query = "";
    if (name === "apps" || name === "actions") {
      state.expanded.add(APP.id);
      view("apps");
      if (name === "actions" || !matchMedia("(max-width: 620px)").matches) {
        selectProcess(1201, { tab: "Overview" });
      } else {
        state.selected = null;
        renderApps();
        renderDock();
      }
      if (name === "actions") openDialog(endTaskSpec(byPid(1201), false), { focus: false });
    } else if (name === "performance") {
      state.selected = null;
      renderDock();
      state.device = "cpu";
      state.devicesOpen = true;
      view("performance");
    } else if (name === "services") {
      state.selected = null;
      renderDock();
      state.scope = "System";
      state.serviceState = null;
      view("services");
    } else if (name === "containers") {
      state.engine = "All";
      state.containerState = null;
      view("containers");
      selectContainer("example-builder");
    }
    say(HINTS[name] || HINTS.apps);
    notify();
  }

  function screenName() {
    if (state.dialog?.screen === "actions") return "actions";
    return state.view;
  }

  function notify() {
    if (state.onScreen) state.onScreen(screenName());
  }

  window.HeresiaWindow = {
    show,
    screen: screenName,
    onScreen: (callback) => { state.onScreen = typeof callback === "function" ? callback : null; },
  };

  // ---------------------------------------------------------------------------------------------------- start
  if ("IntersectionObserver" in window) {
    new IntersectionObserver(([entry]) => { state.inView = entry.isIntersecting; }, { threshold: 0.5 }).observe(root);
  } else {
    state.inView = true;
  }
  const themeWatch = () => redrawCharts();
  matchMedia("(prefers-color-scheme: light)").addEventListener("change", themeWatch);
  new MutationObserver(themeWatch).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  calm.addEventListener("change", () => {
    if (state.view === "performance") renderPerformance();
  });
  syncAccentInk();
  state.expanded.add(APP.id);
  view("apps");
  // Do not cover the Apps table by default when the showcase is narrow.
  if (!matchMedia("(max-width: 620px)").matches) selectProcess(1201);
  say(HINTS.apps);
})();
