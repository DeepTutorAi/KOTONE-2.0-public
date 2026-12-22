// Stubbed Tauri bridge for the Control Center in the browser harness (server.mjs). Not shipped.
// Nothing is downloaded and no game folder is changed: every command answers from the data below.
// Query flags: idle (nothing translating), noai (AI not installed), online (exe pick gives an
// anti-cheat game), launcher (exe pick gives a Unity game with a launcher file), dev (developer
// mode on), en (English UI), dark|light (theme), install=<CODE> (install outcome), unitError
// (translation progress events carry a per-line error), installing (an install of gp_c runs),
// engine=<gemini|colab> (the AI that translates), key (a Gemini key is saved).
// window.__stub holds the calls, the event listeners and emit() for driving it from a console.
(function () {
  const params = new URLSearchParams(location.search);
  const flag = (name) => params.has(name);
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const activeModel = { model_id: "gemma-4-E4B", display_name: "Gemma 4 E4B Q4_K_M", provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp", source: "default", fallback_reason: null };
  const catalogModel = (modelId, name, recommendedUse, bytes, installed) => ({
    model_id: modelId, display_name: `${name} Q4_K_M`, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp",
    model_family: "harness", artifact_format: "gguf", quantization: "Q4_K_M", recommended_use: recommendedUse,
    capabilities: { text_generation: true, translation: true, local_only: true },
    download_size_bytes: bytes, installed_size_estimate_bytes: bytes, minimum_memory_mb: 6144,
    supported_target_languages: ["th"], context_window_tokens: 8192, min_recommended_context_for_vn: 4096, known_limitations: [],
    manifest_verification_state: "verified_production_manifest", installability_state: "existing_setup_flow_available",
    installation_state: installed ? "installed" : "not_installed",
    artifact_manifest: { artifact_url: null, sha256: null, license: null, exact_artifact_verified: true, launch_parameters_verified: true, local_compatibility_verified: true },
    runtime_launch_parameters: [], notes: [],
  });
  const runtimeStatus = {
    active_model: activeModel, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp",
    installed_state: "installed", active_state: "active", loaded_state: "not_loaded", running_state: "not_running",
    health_state: "unknown", provider_state: "provider_not_ready", status_detail: "Installed, not running.",
    diagnostics: { installation_state: "installed", active_model_verified_for_provider: true, owned_server_running: false, owned_server_identity_present: false, owned_server_model_matches_active: false, health_probe_attempted: false },
    compute_backend: null,
  };
  const admission = { decision: "denied_runtime_not_loaded", admitted: false, active_model: activeModel, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp", loaded_state: "not_loaded", running_state: "not_running", health_state: "unknown", provider_state: "provider_not_ready", generation_in_flight: false, status_detail: "Not loaded." };
  const op = (operation, label, requires_confirmation) => ({ operation, label, backend_status: "backend_tested_guarded", available_for_real_game: true, ui_action: "guarded_command", blocker_code: "x", command_name: operation === "build" ? "generate_k4_static_patch_artifact" : "run_static_patch_operation", command_available: true, requires_confirmation, disabled_reason: null });
  const pipeline = (installed) => ({
    overall_status: "blocked_model_runtime", backend_status: "backend_tested_guarded", real_ai_model_runtime: "not_proven", real_game_e2e: "not_proven", real_game_write: "not_performed",
    model_runtime_gate: { status: "blocked", target_language: "th", active_model: activeModel, runtime_status: { ...runtimeStatus, installed_state: installed ? "installed" : "not_installed" }, generation_admission: admission, supported_target_languages: ["th"], context_window_tokens: 8192, min_recommended_context_for_vn: 4096, limitations: [], reasons: [] },
    translation_engine: { engine: stub.state.engine, gemini_key: stub.state.geminiKey, gemini_key_error: null, gemini_model: "Gemini 4 Hydrogen" },
    stages: [], operations: [op("build", "Build", false), op("dry_run", "Dry-run", false), op("apply", "Apply", true), op("verify", "Verify", false), op("remove", "Remove", true)], blockers: [],
  });
  const profile = (id, name) => ({ profile_id: id, display_name: name, canonical_installation_path: `C:\\Games\\${name}`, canonical_executable_path: `C:\\Games\\${name}\\Game.exe`, executable_filename: "Game.exe", engine: "renpy", safety_classification: "safe_offline", capability_static_patch: "supported", capability_game_bridge: "manual_review", capability_overlay: "available", preferred_delivery_mode: "auto", installation_status: "available", source_language_override: null, last_seen_at: null, revision: 1, warnings: [] });
  const job = (id, profileId) => ({ job_id: id, profile_id: profileId, job_state: "ready_for_translation", patch_build_state: "not_started", model_identity: "Gemma 4 E4B", updated_at: "2026-11-15 10:00:00" });
  const characters = (profileId) => Array.from({ length: 3 }, (_, i) => ({ profile_id: profileId, speaker_name: `Speaker ${i + 1}`, display_name_th: null, gender: "female", honorific_usage: "san", first_seen_source: null, first_seen_line: null, bio_th: "bio", personality_th: "kind", analysis_confidence: "high", analysis_source: "parser_auto", evidence_count: 10 - i, extract_source: "parser_auto", user_verified: false, created_at: "t", updated_at: "t" }));
  const stub = { calls: [], listeners: {}, handlers: {}, state: {} };
  const h = stub.handlers;
  const emit = (name, payload) => (stub.listeners[name] || []).forEach((cb) => cb({ payload }));
  stub.emit = emit;
  stub.state.activeGeneration = flag("idle") ? null : { profile_id: "gp_a", job_id: "job_a", game_name: "Summer Pockets Reflection Blue", completed: 54, total: 120, status: "running" };
  stub.state.installed = !flag("noai");
  stub.state.engine = params.get("engine") || "local";
  stub.state.geminiKey = flag("key") ? "AIza...test" : null;
  stub.state.profiles = [
    profile("gp_a", "Summer Pockets Reflection Blue"),
    profile("gp_b", "Game B"),
    profile("gp_c", "ひぐらしのなく頃に"),
    profile("gp_d", "Doki Doki Literature Club"),
    { ...profile("gp_e", "Old Game"), installation_status: "missing" },
    profile("gp_f", "เกมทดสอบอัปเดต"),
  ];
  const jobsByProfile = { gp_a: "job_a", gp_c: "job_c", gp_d: "job_d", gp_f: "job_f" };
  const completedByJob = { job_a: 40, job_c: 120, job_d: 120, job_f: 120 };
  const totalByJob = {};
  const markers = {
    gp_d: { operation_status: "verified", target_language: "th", job_id: "job_d", profile_id: "gp_d", ownership_marker: "kotone_static_patch_game_marker" },
    gp_f: { operation_status: "verified", target_language: "th", job_id: "job_f_old", profile_id: "gp_f", ownership_marker: "kotone_static_patch_game_marker" },
  };
  const setupFacts = {};
  const lastResults = {};
  stub.state.installActive = flag("installing") ? { profile_id: "gp_c", game_name: "ひぐらしのなく頃に", mode: "install", step: "apply" } : null;

  h.get_runtime_readiness = () => ({ runtime_state: "installed_not_loaded", model_state: "installed", api_health: "unreachable", files_installed: true, server_running: false, health_ok: false, can_start_runtime: true, status_detail: "Installed" });
  h.get_model_runtime_status = () => ({ ...runtimeStatus, installed_state: stub.state.installed ? "installed" : "not_installed" });
  h.get_model_runtime_status_for_model = h.get_model_runtime_status;
  h.get_active_ai_source = () => ({ source_kind: "local", model_id: activeModel.model_id, display_name: activeModel.display_name });
  h.list_curated_cloud_models = () => [];
  h.list_configured_cloud_providers = () => [];
  h.list_models = () => [
    catalogModel("gemma-4-E4B", "Gemma 4 E4B", "recommended local VN translation: measured on 6-8 GB GPUs", 5100000000, stub.state.installed),
    catalogModel("qwen3-4b-instruct", "Qwen3 4B Instruct", "general local translation", 2684354560, false),
  ];
  h.get_active_model = () => activeModel;
  h.set_active_model = () => activeModel;
  // Start the AI now: the stub reports the installed model as loaded on the graphics card.
  h.start_installed_runtime = () => {
    Object.assign(runtimeStatus, { loaded_state: "loaded", running_state: "running", health_state: "healthy", provider_state: "provider_ready", compute_backend: { kind: "gpu", device_name: "Harness GPU", fallback_reason: null } });
    return runtimeStatus;
  };
  const settings = { close_to_tray: true, keep_awake_during_translation: true, developer_mode: flag("dev"), ui_language: flag("en") ? "en" : "th", theme: flag("dark") ? "dark" : flag("light") ? "light" : "system" };
  const updateKeys = { closeToTray: "close_to_tray", keepAwakeDuringTranslation: "keep_awake_during_translation", developerMode: "developer_mode", uiLanguage: "ui_language", theme: "theme" };
  h.get_app_settings = () => ({ ...settings });
  h.set_app_settings = ({ update }) => {
    for (const [key, value] of Object.entries(update)) {
      if (key === "translationEngine") {
        stub.state.engine = value;
        continue;
      }
      if (!(key in updateKeys)) throw "unknown field " + key;
      settings[updateKeys[key]] = value;
    }
    return { ...settings };
  };
  h.get_active_k4_generation = (args) => {
    const run = stub.state.activeGeneration;
    if (!run) return null;
    if (run.job_id === "" && !args?.includeStarting) return null;
    return { ...run };
  };
  h.list_game_profiles = () => stub.state.profiles;
  h.get_game_profile_patch_marker_status = ({ profileId }) => (markers[profileId]
    ? { profile_id: profileId, marker_path: "m", state: "current", blockers: [], marker: markers[profileId] }
    : { profile_id: profileId, marker_path: "m", state: "missing", blockers: [], marker: null });
  h.list_game_covers = () => [{ profile_id: "gp_b", file_path: null, source: "none_found", updated_at: "t" }];
  h.ensure_game_cover = ({ profileId }) => ({ profile_id: profileId, file_path: profileId === "gp_a" ? "assets/ui/kotone-dashboard-portrait.webp" : null, source: profileId === "gp_a" ? "auto" : "none_found", updated_at: "t" });
  h.choose_game_cover_file = ({ profileId }) => ({ profile_id: profileId, file_path: "assets/ui/kotone-status-success.webp", source: "user", updated_at: "t" });
  h.reset_game_cover = ({ profileId }) => ({ profile_id: profileId, file_path: null, source: "none_found", updated_at: "t" });
  h.get_k4_static_pipeline_status = () => pipeline(stub.state.installed);
  // Gemini: the key "bad" is refused and "empty" belongs to a project without credit.
  h.save_gemini_key = async ({ apiKey }) => {
    await wait(700);
    if (apiKey === "bad") throw "Google refused the key [CLOUD_KEY_REJECTED]";
    if (apiKey === "empty") throw "Your prepayment credits are depleted [CLOUD_NO_CREDIT]";
    stub.state.geminiKey = "AIza...test";
  };
  h.remove_cloud_provider_api_key = () => { stub.state.geminiKey = null; };
  h.open_gemini_key_page = () => null;
  h.estimate_gemini_run = () => ({ lines: 3258, requests: 41, paid_cost_usd: 1.42 });
  // Colab: a result file "arrives" when stub.state.colabResult is set.
  h.export_colab_notebook = async ({ profileId }) => {
    await wait(700);
    const file = `Kotone - ${stub.state.profiles.find((item) => item.profile_id === profileId).display_name} - 1a2b3c4d.ipynb`;
    return { path: `C:\\Users\\me\\Downloads\\${file}`, file_name: file, open_lines: 3105 };
  };
  h.open_colab = () => null;
  h.select_colab_result = () => "C:\\Users\\me\\Downloads\\other.json";
  h.import_colab_result = ({ path }) => {
    if (path) throw "Not a result [COLAB_RESULT_INVALID]";
    const found = stub.state.colabResult || null;
    stub.state.colabResult = null;
    return found;
  };
  h.list_translation_jobs = (args) => (jobsByProfile[args?.profileId] ? [job(jobsByProfile[args.profileId], args.profileId)] : []);
  h.get_translation_job_progress = ({ jobId }) => {
    const total = totalByJob[jobId] || 120;
    const done = completedByJob[jobId] || 0;
    return { job_id: jobId, total_unit_count: total, completed_unit_count: done, accepted_unit_count: done, failed_unit_count: 0, review_unit_count: 0 };
  };
  h.get_k4_static_patch_artifact_status = ({ jobId }) => {
    const owner = Object.keys(jobsByProfile).find((key) => jobsByProfile[key] === jobId) || "gp_b";
    return { job: job(jobId, owner), artifact_ready: false, artifact_root: "r", manifest_path: "m", manifest: null, blockers: [{ code: "artifact_manifest_missing", reason: "missing" }] };
  };
  h.list_character_metadata = ({ profileId }) => (profileId === "gp_b" ? [] : characters(profileId));
  h.upsert_character_metadata = ({ request }) => ({ ...characters(request?.profileId || "x")[0], user_verified: true });
  h.get_app_storage_stats = () => ({ app_local_data_dir: "D:\\KotoneData", total_bytes: 5368709120, ai_runtime_bytes: 104857600, model_bytes: 5100000000, translation_cache_bytes: 2097152, skipped_entries: 0 });
  h.get_app_storage_diagnostics = () => ({
    app_local_data_dir: "D:\\KotoneData",
    cache: { database_path: "D:\\KotoneData\\kotone.sqlite3", integrity_check: "ok", connection_autocommit: true, profile_count: 6, translation_job_count: 4, character_metadata_count: 12, durable_profile_count: 6, durable_translation_job_count: 4, durable_character_metadata_count: 12, durable_read_error: null },
  });
  h.clear_translation_cache = () => ({ removed_rows: 42 });
  h.get_third_party_notices = () => "THIRD-PARTY SOFTWARE NOTICES";
  h.enter_mini_mode = () => null;
  h.save_manual_correction = () => ({ stored: true, updated_units: 1, rejected: [] });
  h.run_static_patch_operation = ({ jobId, operation }) => ({ job: job(jobId, "gp_c"), operation, status: operation === "dry_run" ? "ready" : "applied", blockers: [], planned_paths: [], hashes_checked: [], manifest: null, game_marker: null });

  // Translation run: registered at once (status starting), then counts lines, then finishes.
  let generationControl = null;
  h.control_k4_static_generation = ({ action }) => {
    if (generationControl) generationControl.stop = action;
    return { was_active: Boolean(generationControl), message: "Pause requested." };
  };
  h.generate_k4_static_patch_artifact = ({ profileId }) => new Promise((resolve, reject) => {
    const game = stub.state.profiles.find((item) => item.profile_id === profileId);
    const jobId = jobsByProfile[profileId] || `job_${profileId}`;
    const total = 40;
    const control = { stop: null };
    generationControl = control;
    stub.state.activeGeneration = { profile_id: profileId, job_id: "", game_name: game.display_name, completed: 0, total: 0, status: "starting" };
    emit("k4-generation-progress", { profile_id: profileId, job_id: "", status: "running", checkpoint: "runtime_starting", last_error: "Starting the local AI [K4_RUNTIME_STARTING]", requested_unit_count: 0, completed_unit_count: 0 });
    let completed = completedByJob[jobId] || 0;
    const tick = async () => {
      await wait(completed === 0 ? 2500 : 900);
      if (control.stop) {
        generationControl = null;
        stub.state.activeGeneration = null;
        jobsByProfile[profileId] = jobId;
        completedByJob[jobId] = completed;
        totalByJob[jobId] = total;
        emit("k4-generation-progress", { profile_id: profileId, job_id: jobId, status: "paused", checkpoint: "translation_paused", requested_unit_count: total, completed_unit_count: completed, accepted_unit_count: completed, last_error: "Paused by the user" });
        reject("Translation stopped [K4_GENERATION_STOPPED]");
        return;
      }
      completed = Math.min(total, completed + 4);
      const done = completed >= total;
      stub.state.activeGeneration = { profile_id: profileId, job_id: jobId, game_name: game.display_name, completed, total, status: "running" };
      emit("k4-generation-progress", {
        profile_id: profileId, job_id: jobId, status: done ? "completed" : "running", checkpoint: done ? "translation_completed" : "translation_in_progress",
        requested_unit_count: total, completed_unit_count: completed, accepted_unit_count: completed, failed_unit_count: 0, review_unit_count: 0,
        last_error: flag("unitError") && !done ? "output_validation_failed: The translated line lost a placeholder token {name}" : null,
      });
      if (!done) { void tick(); return; }
      await wait(800);
      generationControl = null;
      stub.state.activeGeneration = null;
      jobsByProfile[profileId] = jobId;
      completedByJob[jobId] = total;
      totalByJob[jobId] = total;
      resolve({ requested_unit_count: total, accepted_unit_count: total, unit_results: [], build_result: { job: job(jobId, profileId), can_build: true, blockers: [], artifact: { artifact_id: "a" } } });
    };
    void tick();
  });

  // One-press install, update and removal.
  const MODE_STEPS = { install: ["build", "dry_run", "apply", "verify"], update: ["remove", "build", "dry_run", "apply", "verify"], uninstall: ["remove"] };
  const REFUSALS = ["NOT_TRANSLATED_YET", "TRANSLATION_RUNNING", "ANOTHER_INSTALL_RUNNING", "GAME_FOLDER_MISSING", "GAME_MARKER_UNREADABLE", "OLDER_TRANSLATION_INSTALLED", "NOT_INSTALLED"];
  const FAIL_STEP = { BUILD_FAILED: "build", GAME_FILES_CHANGED: "build", CHECK_FAILED: "dry_run", APPLY_FAILED_RESTORED: "apply", APPLY_FAILED_INCOMPLETE: "apply", VERIFY_FAILED: "verify", REMOVE_FAILED: "remove" };
  const FOLDER = { APPLY_FAILED_RESTORED: "unchanged", APPLY_FAILED_INCOMPLETE: "mixed", VERIFY_FAILED: "unknown", REMOVE_FAILED: "unknown", BUILD_FAILED: "unchanged", CHECK_FAILED: "unchanged", GAME_FILES_CHANGED: "unchanged" };
  stub.state.installOutcome = params.get("install") || "";
  h.get_k4_translation_install_status = ({ profileId } = {}) => ({ active: stub.state.installActive, last_result: profileId ? lastResults[profileId] || null : null });
  h.run_k4_translation_install = async ({ profileId, mode }) => {
    const outcome = stub.state.installOutcome || (mode === "uninstall" ? "REMOVE_DONE" : "INSTALL_DONE");
    const base = { profile_id: profileId, mode, job_id: null, detail: null };
    if (REFUSALS.includes(outcome)) return { ...base, code: outcome, succeeded: false, game_folder: "unchanged", failed_step: null, detail: "refused: detail for developers" };
    const game = stub.state.profiles.find((item) => item.profile_id === profileId);
    const failStep = FAIL_STEP[outcome] || null;
    let folder = mode === "uninstall" ? "original" : "translated";
    for (const step of MODE_STEPS[mode]) {
      stub.state.installActive = { profile_id: profileId, game_name: game.display_name, mode, step };
      emit("k4-translation-install-progress", { profile_id: profileId, mode, step, status: "running", code: null });
      await wait(1200);
      if (step === failStep) {
        emit("k4-translation-install-progress", { profile_id: profileId, mode, step, status: "failed", code: outcome });
        folder = mode === "update" && step !== "remove" && FOLDER[outcome] === "unchanged" ? "original" : FOLDER[outcome];
        break;
      }
      emit("k4-translation-install-progress", { profile_id: profileId, mode, step, status: "done", code: null });
    }
    stub.state.installActive = null;
    const succeeded = !failStep;
    const jobId = jobsByProfile[profileId];
    if (succeeded && mode !== "uninstall") markers[profileId] = { operation_status: "verified", target_language: "th", job_id: jobId, profile_id: profileId, ownership_marker: "kotone_static_patch_game_marker" };
    if (succeeded && mode === "uninstall") delete markers[profileId];
    if (outcome === "APPLY_FAILED_INCOMPLETE") markers[profileId] = { operation_status: "applied", target_language: "th", job_id: jobId, profile_id: profileId, ownership_marker: "kotone_static_patch_game_marker" };
    const result = { ...base, job_id: jobId, code: succeeded ? (mode === "uninstall" ? "REMOVE_DONE" : "INSTALL_DONE") : outcome, succeeded, game_folder: folder, failed_step: failStep, detail: succeeded ? null : "apply_failed_not_restored: 2 of 5 files" };
    lastResults[profileId] = result;
    emit("k4-translation-install-finished", result);
    return result;
  };

  // D3 wizard.
  h.get_game_setup_facts = ({ profileId }) => ({ profile_id: profileId, characters_analyzed_at: "2026-11-15 10:00:00", character_review: profileId === "gp_b" ? null : "reviewed", ...setupFacts[profileId] });
  h.finish_character_review = ({ profileId, review }) => { setupFacts[profileId] = { ...setupFacts[profileId], character_review: review }; return h.get_game_setup_facts({ profileId }); };
  h.select_game_executable = () => (flag("online") ? "C:\\Games\\Arena\\Arena.exe" : flag("launcher") ? "C:\\Games\\Starlight\\Starlight.exe" : "\\\\?\\C:\\Games\\Moon Story\\MoonStory.exe");
  h.select_game_directory = () => "C:\\Games\\Moon Story";
  h.analyze_game_path = async ({ path }) => {
    await wait(1500);
    const online = path.includes("Arena");
    const launcher = path.includes("Starlight");
    const engine = online ? "unity_il2_cpp" : launcher ? "unity_mono" : "rpg_maker";
    const safety = online
      ? { classification: "online_or_anti_cheat_risk", risk_signals: [{ level: "blocking", name: "Easy Anti-Cheat", path: "eac.sys", reason: "x" }] }
      : launcher
        ? { classification: "unknown_mixed", risk_signals: [{ level: "warning", name: "Launcher/service component", path: "StarlightLauncher.exe", reason: "x" }, { level: "warning", name: "Online/server component", path: "multiplayer/x.dll", reason: "x" }] }
        : { classification: "safe_offline", risk_signals: [] };
    return {
      analysis_id: "analysis-1", canonical_path: path,
      identity: { root_dir: path.replace(/\\[^\\]+\.exe$/, ""), name: online ? "Arena Online" : launcher ? "Starlight" : "Moon Story" },
      engine: { detected_engine: engine, confidence: "high", evidence: [] },
      executable: { canonical_path: path, filename: "Game.exe", architecture: "x64" },
      safety,
      capabilities: { static_patch: online || launcher ? "manual_review" : "candidate", game_bridge: "manual_review", overlay: "available" },
      translation_support: online ? "unsafe_game" : launcher ? "engine_not_supported" : "ready",
      warnings: [],
    };
  };
  h.cancel_game_analysis = () => null;
  h.match_game_profile = () => ({ kind: "no_match", profile_id: null, reason: "none" });
  h.create_game_profile = ({ request }) => {
    const created = { ...profile("gp_new", request.displayName), canonical_installation_path: request.canonicalInstallationPath };
    stub.state.profiles = [...stub.state.profiles, created];
    setupFacts.gp_new = { characters_analyzed_at: null, character_review: null };
    return { profile: created, settings: {}, match_result: null };
  };
  h.relink_game_profile = ({ request }) => {
    const index = stub.state.profiles.findIndex((item) => item.profile_id === request.profileId);
    stub.state.profiles[index] = { ...stub.state.profiles[index], revision: stub.state.profiles[index].revision + 1, installation_status: "available" };
    return { profile: stub.state.profiles[index], settings: {}, match_result: null };
  };
  h.refresh_character_metadata_from_profile = async ({ profileId }) => { await wait(1200); setupFacts[profileId] = { ...setupFacts[profileId], characters_analyzed_at: "2026-11-15 10:00:00" }; return characters(profileId); };
  h.set_runtime_setup_model = () => null;
  h.open_runtime_setup_window = () => null;
  h.delete_game_profile = ({ request }) => { stub.state.profiles = stub.state.profiles.filter((item) => item.profile_id !== request.profileId); return { deleted_profile_id: request.profileId }; };
  h.launch_game_profile = () => null;

  window.__stub = stub;
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        stub.calls.push({ cmd, args });
        const fn = stub.handlers[cmd];
        if (!fn) throw `stub: ${cmd} not implemented`;
        return fn(args);
      },
      convertFileSrc: (p) => p,
    },
    event: { listen: async (name, cb) => { (stub.listeners[name] ||= []).push(cb); return () => {}; } },
    app: { getVersion: async () => "0.1.5" },
  };
})();
