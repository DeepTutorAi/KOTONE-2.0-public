// Stubbed Tauri bridge for the Local AI Setup window in the browser harness (server.mjs). Not shipped.
// Nothing is downloaded: Install waits on window.__setupStub.starts, and window.__setupStub.progress()
// sends a runtime-setup-progress event. Query flags: lang=th|en, theme=system|dark|light, dev=1.
(function () {
  const query = new URLSearchParams(location.search);
  const MB = 1024 * 1024;
  const stub = { calls: [], listeners: {}, starts: [] };
  const settings = { close_to_tray: true, keep_awake_during_translation: true, developer_mode: query.get("dev") === "1", ui_language: query.get("lang") || "th", theme: query.get("theme") || "system" };
  const context = {
    selected_model: { model_id: "gemma-4-E4B-it-Q4_K_M", display_name: "Gemma 4 E4B Q4_K_M", quantization: "Q4_K_M", download_size_bytes: 5100000000, installed_size_estimate_bytes: 5100000000, installation_state: "not_installed" },
    active_model: { model_id: "gemma-4-E4B-it-Q4_K_M", display_name: "Gemma 4 E4B Q4_K_M" },
    install_target_dir: "\\\\?\\D:\\KotoneData\\models\\gemma-4-E4B-it-Q4_K_M",
    runtime_executable_path: "\\\\?\\D:\\KotoneData\\runtime\\llama-server.exe",
    model_file_path: "\\\\?\\D:\\KotoneData\\models\\gemma-4-E4B-it-Q4_K_M\\gemma-4-E4B-it-Q4_K_M.gguf",
  };
  const handlers = {
    get_app_settings: () => settings,
    get_runtime_setup_model: () => context,
    get_model_runtime_status: () => ({ active_model: context.active_model, loaded_state: "not_loaded", running_state: "not_running", health_state: "unknown", provider_state: "provider_not_ready" }),
    start_runtime_setup: () => new Promise((resolve, reject) => stub.starts.push({ resolve, reject })),
    pause_runtime_setup: () => null,
    show_control_center: () => null,
    finish_runtime_setup: () => null,
  };
  const win = {};
  for (const name of ["setIgnoreCursorEvents", "setFocusable", "setFocus", "show", "center", "hide"]) win[name] = () => { stub.calls.push(`window.${name}`); return Promise.resolve(); };
  window.__TAURI__ = {
    core: { invoke: (command, args) => { stub.calls.push(command); try { return Promise.resolve(handlers[command](args)); } catch (error) { return Promise.reject(error); } } },
    window: { getCurrentWindow: () => win },
    event: { listen: (name, fn) => { (stub.listeners[name] ||= []).push(fn); return Promise.resolve(() => {}); } },
  };
  stub.emit = (name, payload) => (stub.listeners[name] || []).forEach((fn) => fn({ payload }));
  stub.progress = (status, progress, bytes) => stub.emit("runtime-setup-progress", { status, progress, message: "", downloaded_bytes: bytes ? bytes[0] * MB : null, total_bytes: bytes ? bytes[1] * MB : null, speed_bps: bytes ? 12 * MB : null, eta_seconds: bytes ? 312 : null });
  stub.settings = settings;
  window.__setupStub = stub;
})();
