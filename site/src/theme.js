"use strict";
// Runs in <head> before the page is drawn, so a stored choice of theme never flashes the other one. It does nothing else.
try {
  const stored = localStorage.getItem("heresia-theme");
  if (stored === "light" || stored === "dark") document.documentElement.dataset.theme = stored;
} catch (error) {
  // Storage is unavailable (private mode, blocked): the page follows the system setting.
}
