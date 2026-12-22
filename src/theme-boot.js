// Runs before the first paint so a window opens in the saved theme and language. The
// values mirror the app settings in SQLite, which stay the source of truth once loaded.
(() => {
  try {
    const theme = localStorage.getItem("kotone.theme");
    if (theme === "dark" || theme === "light") document.documentElement.dataset.theme = theme;
    const language = localStorage.getItem("kotone.uiLanguage");
    if (language === "th" || language === "en") document.documentElement.lang = language;
  } catch (error) {
    // Storage can be unavailable; the defaults (follow Windows, Thai) apply until settings load.
    console.warn("[Kotone] Saved appearance could not be read:", error);
  }
})();
