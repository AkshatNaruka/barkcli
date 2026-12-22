// Apply the saved appearance before paint. The app reads the full
// appearance object later; this only prevents a dark flash on Paper.
try {
  var preset = null;
  var raw = localStorage.getItem("barkcli-appearance-v1");
  if (raw) preset = JSON.parse(raw);
  var theme = preset && preset.theme;
  if (!theme) theme = localStorage.getItem("barkcli-theme");
  var light =
    theme === "light" ||
    (theme === "system" &&
      window.matchMedia &&
      window.matchMedia("(prefers-color-scheme: light)").matches);
  var mode = light ? "light" : "black";
  document.documentElement.setAttribute("data-theme", mode);
  document.documentElement.style.colorScheme = mode;
} catch (e) {}
