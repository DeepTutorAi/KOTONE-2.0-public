pub mod cloud_provider_smoke;
mod colab;
pub mod credential_store;
pub mod game_analysis;
pub mod game_covers;
pub mod keep_awake;
mod native_text;
pub mod profiles;
pub mod source_capability;
pub mod sse_chat_stream;
pub mod token_validation;
pub mod translation_install;
pub mod translation_job;
pub mod translation_project;
mod translation_run;
pub mod translator;

#[cfg(test)]
pub mod tests;

use native_text::NativeText;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio_util::sync::CancellationToken;
use translation_run::{GeminiRunEnd, GeminiRunStep, LineOutcome, RunLedger};
use translator::cache::{TranslationCache, TranslationEngine, UiLanguage};
use translator::client::{
    BatchContextLine, BatchGlossaryEntry, BatchTranslationContext, BatchTranslationInput,
    RejectedTranslation, TranslationClient, TranslationRequestError, K4_PROMPT_VERSION,
    K4_UNIT_FALLBACK_PROMPT_VERSION,
};
use translator::gemini::GeminiNotice;
use translator::runtime::SendHandle;

/// Process-wide counter that makes profile operation IDs unique in the logs.
static PIPELINE_GENERATION: AtomicU64 = AtomicU64::new(0);
static RUNTIME_SETUP_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static RUNTIME_SETUP_FINISHING: AtomicBool = AtomicBool::new(false);
static CONTROL_CENTER_REOPENING: AtomicBool = AtomicBool::new(false);

const SETUP_WINDOW_LABEL: &str = "runtime-setup";
const CONTROL_CENTER_LABEL: &str = "control-center";
const TRAY_ID: &str = "kotone-tray";
const APP_NAME: &str = "Kotone";
const TRAY_IDLE_TOOLTIP: &str = APP_NAME;
/// Longest game name shown in the tray tooltip, which Windows limits to 127 characters.
const TRAY_TOOLTIP_GAME_NAME_MAX_CHARS: usize = 60;
const TRAY_MENU_OPEN: &str = "open";
const TRAY_MENU_PAUSE: &str = "pause";
const TRAY_MENU_QUIT: &str = "quit";
const AI_SOURCE_LOCKED_MESSAGE: &str =
    "Pause or finish the translation before changing the AI model. [AI_SOURCE_LOCKED_DURING_TRANSLATION]";
const K4_RUNTIME_STARTING_MESSAGE: &str = "Starting the local AI...";
const K4_RUNTIME_BUSY_MESSAGE: &str =
    "Kotone is still setting up or starting the local AI. Try again when it finishes.";
const K4_MODEL_NOT_INSTALLED_MESSAGE: &str =
    "The selected local AI model is not installed. Open Setup to install it.";
const K4_STOPPED_BEFORE_TRANSLATION_MESSAGE: &str =
    "Translation stopped before any line was translated [K4_GENERATION_STOPPED]";
const RUNTIME_SETUP_INSTALLED_DURING_TRANSLATION: &str =
    "The model is installed. Start it after the translation finishes. [AI_SOURCE_LOCKED_DURING_TRANSLATION]";
const MANUAL_CORRECTION_MODEL_ID: &str = "user_correction";
const K4_INSTALL_RUNNING_MESSAGE: &str =
    "Kotone is changing this game's files. Try again when it finishes. [K4_INSTALL_RUNNING]";
const K4_ARTIFACT_OUTDATED_REASON: &str =
    "This patch does not include the latest translated lines. Build the patch again before applying it.";
const THIRD_PARTY_NOTICES_PATH: &str = "licenses/third-party/THIRD_PARTY_NOTICES.txt";
const THIRD_PARTY_NOTICES_MISSING: &str =
    "The third-party license notices are missing from this installation. Reinstall Kotone to restore them.";
const SETUP_WINDOW_WIDTH: f64 = 920.0;
const SETUP_WINDOW_HEIGHT: f64 = 680.0;
const SETUP_WINDOW_MIN_WIDTH: f64 = 760.0;
const SETUP_WINDOW_MIN_HEIGHT: f64 = 560.0;
const K4_STATIC_TARGET_LANGUAGE: &str = "th";
const GEMINI_PROVIDER_ID: &str = "gemini";
const GEMINI_KEY_PAGE: &str = "https://aistudio.google.com/apikey";
const COLAB_PROVIDER_ID: &str = "google-colab";
const K4_GENERATION_PROGRESS_EVENT: &str = "k4-generation-progress";
/// Progress is reported after each group of lines, but not more often than this, because lines
/// that need no model finish in a burst.
const K4_GENERATION_PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(250);
const K4_GENERATION_BATCH_UNITS: usize = 4;
/// Earlier lines of the same source file sent as read-only context with each batch.
const K4_CONTEXT_PREVIOUS_LINES: usize = 6;
/// Automatic restarts of a local runtime that stopped answering during a K4 run.
const K4_RUNTIME_RESTARTS_PER_CHUNK: usize = 1;
const K4_RUNTIME_RESTARTS_PER_RUN: usize = 3;
/// Delay before each crash-restart attempt; the length bounds the attempts.
const LOCAL_RUNTIME_RESTART_DELAYS_MS: [u64; 2] = [500, 2_000];

fn normalize_k4_target_language(target_language: Option<String>) -> Result<String, String> {
    let requested = target_language
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(K4_STATIC_TARGET_LANGUAGE)
        .to_ascii_lowercase();
    if requested == K4_STATIC_TARGET_LANGUAGE {
        Ok(requested)
    } else {
        Err(format!(
            "Unsupported K4 target language '{requested}'; only Thai (th) is supported [K4_TARGET_LANGUAGE_UNSUPPORTED]"
        ))
    }
}

pub fn next_generation_id() -> u64 {
    PIPELINE_GENERATION.fetch_add(1, Ordering::SeqCst)
}

/// Shows the Control Center. After background mode destroyed it, it is recreated from
/// its tauri.conf.json window config on a worker thread, because building a webview on
/// the main thread deadlocks on Windows. If that fails, an open setup window is shown
/// again so Kotone stays visible.
fn show_control_center_window(app: &tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(CONTROL_CENTER_LABEL) {
        return focus_window(&window);
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|config| config.label == CONTROL_CENTER_LABEL)
        .cloned()
        .ok_or_else(|| {
            "Control Center window is not available [CONTROL_CENTER_MISSING]".to_string()
        })?;
    if CONTROL_CENTER_REOPENING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(());
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let reopened = tauri::WebviewWindowBuilder::from_config(&app, &config)
            .and_then(|builder| builder.build())
            .map_err(|error| error.to_string())
            .and_then(|window| focus_window(&window));
        CONTROL_CENTER_REOPENING.store(false, Ordering::SeqCst);
        if let Err(error) = reopened {
            eprintln!("[Kotone] The Control Center could not be reopened: {error}");
            if let Some(setup) = app.get_webview_window(SETUP_WINDOW_LABEL) {
                let _ = focus_window(&setup);
            }
        }
    });
    Ok(())
}

fn focus_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())?;
    window.unminimize().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

pub struct AppState {
    pub cache: Mutex<TranslationCache>,
    pub client: Mutex<Option<TranslationClient>>,
    pub server_process: Mutex<Option<(std::process::Child, SendHandle)>>,
    pub server_identity: Mutex<Option<translator::runtime::ServerIdentity>>,
    /// Launch of the owned runtime, reused unchanged by a crash restart.
    pub local_runtime_session: Mutex<Option<translator::runtime::LocalRuntimeSession>>,
    pub setup_model_id: Mutex<Option<String>>,
    pub active_ai_source: Mutex<ActiveAiSource>,
    pub chat_test_requests: Mutex<HashMap<String, CancellationToken>>,
    pub k4_generation_requests: Mutex<HashMap<String, K4GenerationRun>>,
    pub profile_operations: Arc<Mutex<HashSet<String>>>,
    pub game_analysis: Mutex<game_analysis::GameAnalysisState>,
    /// Copy of the saved settings, read by the window close handler without the cache lock.
    pub app_settings: Mutex<translator::cache::AppSettings>,
    pub keep_awake: Mutex<keep_awake::KeepAwake>,
    pub covers: game_covers::CoverStore,
    pub translation_installs: translation_install::InstallRegistry,
    /// True after the user started the local AI themselves. Otherwise it stops as soon as no
    /// translation uses it, because it fills the graphics card a game needs.
    pub keep_local_ai: AtomicBool,
    /// True while a Local AI setup downloads, checks or starts its files.
    pub runtime_setup_running: AtomicBool,
    /// Colab result files that were read, and when they were last changed then.
    pub colab_results_read: Mutex<HashMap<PathBuf, std::time::SystemTime>>,
}

/// The one K4 generation in `AppState::k4_generation_requests`, keyed by profile ID. It is
/// registered before the local AI starts; its job ID stays empty until the game is scanned.
pub struct K4GenerationRun {
    run_id: u64,
    cancel_token: CancellationToken,
    profile_id: String,
    job_id: String,
    game_name: String,
    completed: usize,
    total: usize,
    status: &'static str,
    keeps_awake: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct ActiveK4Generation {
    profile_id: String,
    job_id: String,
    game_name: String,
    completed: usize,
    total: usize,
    status: &'static str,
}

/// Status of a registered generation whose game is not scanned yet: the local AI may
/// still be starting.
const K4_GENERATION_STARTING_STATUS: &str = "starting";

/// The registered generation, including one whose job is not known yet; that one has an
/// empty job ID and the status "starting".
fn active_k4_generation(state: &AppState) -> Result<Option<ActiveK4Generation>, String> {
    let runs = state
        .k4_generation_requests
        .lock()
        .map_err(|_| "Translation state is unavailable.".to_string())?;
    Ok(runs.values().next().map(|run| ActiveK4Generation {
        profile_id: run.profile_id.clone(),
        job_id: run.job_id.clone(),
        game_name: run.game_name.clone(),
        completed: run.completed,
        total: run.total,
        status: if run.job_id.is_empty() {
            K4_GENERATION_STARTING_STATUS
        } else {
            run.status
        },
    }))
}

/// The generation the Control Center reattaches to: only once its job is known, because
/// the reattached panel follows the run by job ID.
fn reattachable_k4_generation(state: &AppState) -> Result<Option<ActiveK4Generation>, String> {
    Ok(active_k4_generation(state)?.filter(|run| !run.job_id.is_empty()))
}

/// Unreadable state counts as running, so nothing that would stop a run goes ahead.
fn k4_generation_running(state: &AppState) -> bool {
    state
        .k4_generation_requests
        .lock()
        .map_or(true, |runs| !runs.is_empty())
}

fn ensure_ai_source_unlocked(state: &AppState) -> Result<(), String> {
    if k4_generation_running(state) {
        Err(AI_SOURCE_LOCKED_MESSAGE.to_string())
    } else {
        Ok(())
    }
}

/// Registers a generation. Only one runs at a time: every run shares the one local AI
/// runtime, and a restart after a crash in one run would stop the other. A game whose
/// files the one-press install is changing is not translated; the install lock is held
/// while registering, so such an install cannot start meanwhile.
fn register_k4_generation(state: &AppState, run: K4GenerationRun) -> Result<(), String> {
    let installs = state.translation_installs.lock();
    if installs.running_for(&run.profile_id) {
        return Err(K4_INSTALL_RUNNING_MESSAGE.to_string());
    }
    let mut runs = state
        .k4_generation_requests
        .lock()
        .map_err(|e| e.to_string())?;
    if runs.contains_key(&run.profile_id) {
        return Err(
            "A translation is already running for this game [K4_GENERATION_ALREADY_RUNNING]"
                .to_string(),
        );
    }
    if let Some(running) = runs.values().next() {
        return Err(format!(
            "A translation for {} is running. Pause it before translating another game.",
            running.game_name
        ));
    }
    if run.keeps_awake {
        state
            .keep_awake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .acquire();
    }
    runs.insert(run.profile_id.clone(), run);
    Ok(())
}

/// Records the job and line count of run `run_id` once the game is scanned. False when
/// the run was paused or stopped meanwhile and is no longer registered.
fn attach_k4_generation_job(state: &AppState, run_id: u64, job_id: &str, total: usize) -> bool {
    let mut runs = state
        .k4_generation_requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    match runs.values_mut().find(|run| run.run_id == run_id) {
        Some(run) => {
            run.job_id = job_id.to_string();
            run.total = total;
            true
        }
        None => false,
    }
}

/// Unregisters the generation `select` picks and drops its keep-awake hold.
fn remove_k4_generation(
    state: &AppState,
    select: impl Fn(&K4GenerationRun) -> bool,
) -> Option<K4GenerationRun> {
    let mut runs = state
        .k4_generation_requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let profile_id = runs
        .iter()
        .find(|(_, run)| select(run))
        .map(|(profile_id, _)| profile_id.clone())?;
    let run = runs.remove(&profile_id)?;
    if run.keeps_awake {
        state
            .keep_awake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .release();
    }
    Some(run)
}

/// Stops the generation of `job_id` the same way for the Control Center and the tray:
/// the run is unregistered and cancelled, and its untranslated lines stay resumable.
fn pause_k4_generation(state: &AppState, job_id: &str) -> bool {
    match remove_k4_generation(state, |run| !run.job_id.is_empty() && run.job_id == job_id) {
        Some(run) => {
            run.cancel_token.cancel();
            true
        }
        None => false,
    }
}

/// Pauses every registered generation, including one that is still starting.
fn pause_all_k4_generations(state: &AppState) {
    while let Some(run) = remove_k4_generation(state, |_| true) {
        run.cancel_token.cancel();
    }
}

/// Tray Pause and a confirmed Quit stop the running translation like the UI pause.
fn pause_k4_generations_from_tray(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        pause_all_k4_generations(&state);
    }
    refresh_k4_background_status(app);
}

fn record_k4_generation_progress(state: &AppState, event: &K4GenerationProgressEvent) {
    let mut runs = state
        .k4_generation_requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(run) = runs.values_mut().find(|run| run.run_id == event.run_id) {
        run.completed = event.completed_unit_count;
        run.total = event.requested_unit_count;
        run.status = event.status;
    }
}

/// Unregisters a K4 generation when its command returns for any reason, so the tray,
/// the AI source lock and keep-awake never outlive the run.
struct K4GenerationRegistration<'a> {
    app: &'a tauri::AppHandle,
    run_id: u64,
}

impl Drop for K4GenerationRegistration<'_> {
    fn drop(&mut self) {
        if let Some(state) = self.app.try_state::<AppState>() {
            remove_k4_generation(&state, |run| run.run_id == self.run_id);
        }
        refresh_k4_background_status(self.app);
        // Stopping the process waits for it to exit, so it does not happen on this thread.
        let app = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<AppState>();
            if !state.keep_local_ai.load(Ordering::SeqCst) {
                stop_unused_local_ai(&state);
            }
        });
    }
}

/// Stops the local AI to free the graphics card and memory, unless a translation, a setup or a
/// start uses it. The run registry stays locked meanwhile, so a translation that starts now
/// finds the AI stopped and starts it again.
fn stop_unused_local_ai(state: &AppState) {
    let runs = state
        .k4_generation_requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if !runs.is_empty() || RUNTIME_SETUP_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let local_ai_active = matches!(
        *state
            .active_ai_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
        ActiveAiSource::Local { .. }
    );
    if !local_ai_active {
        return;
    }
    let stopped = shutdown_owned_local_runtime(state)
        .and_then(|()| set_active_ai_source(state, ActiveAiSource::None));
    match stopped {
        Ok(_) => state.keep_local_ai.store(false, Ordering::SeqCst),
        Err(error) => eprintln!("[Kotone] The local AI could not be stopped: {error}"),
    }
}

fn k4_tray_tooltip(active: Option<&ActiveK4Generation>, language: UiLanguage) -> String {
    let Some(run) = active else {
        return TRAY_IDLE_TOOLTIP.to_string();
    };
    let mut game_name = run
        .game_name
        .chars()
        .take(TRAY_TOOLTIP_GAME_NAME_MAX_CHARS)
        .collect::<String>();
    if run.game_name.chars().count() > TRAY_TOOLTIP_GAME_NAME_MAX_CHARS {
        game_name.push_str("...");
    }
    let completed = run.completed.min(run.total);
    let percent = (completed * 100).checked_div(run.total).unwrap_or(0);
    let translating = NativeText::TrayTranslating.text(language);
    format!(
        "{TRAY_IDLE_TOOLTIP} - {translating} {game_name}: {completed}/{} ({percent}%)",
        run.total
    )
}

/// Open, Pause and Quit, in the tray menu's order.
fn tray_menu_texts(language: UiLanguage) -> [&'static str; 3] {
    [
        NativeText::TrayOpen,
        NativeText::TrayPause,
        NativeText::TrayQuit,
    ]
    .map(|text| text.text(language))
}

/// The tray menu items, kept so their text follows the UI language and Pause follows
/// whether a translation runs.
struct TrayControls {
    open_item: tauri::menu::MenuItem<tauri::Wry>,
    pause_item: tauri::menu::MenuItem<tauri::Wry>,
    quit_item: tauri::menu::MenuItem<tauri::Wry>,
}

/// The language of the tray, the native dialogs and the setup window title: the saved UI
/// language, Thai until settings are read.
fn native_language(app: &tauri::AppHandle) -> UiLanguage {
    app.try_state::<AppState>()
        .map(|state| current_app_settings(&state).ui_language)
        .unwrap_or_default()
}

fn native_text(app: &tauri::AppHandle, text: NativeText) -> &'static str {
    text.text(native_language(app))
}

/// Updates the tray tooltip and the Pause item from the generation registry.
fn refresh_k4_background_status(app: &tauri::AppHandle) {
    let active = app
        .try_state::<AppState>()
        .and_then(|state| active_k4_generation(&state).ok().flatten());
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let tooltip = k4_tray_tooltip(active.as_ref(), native_language(app));
        if let Err(error) = tray.set_tooltip(Some(tooltip)) {
            eprintln!("[Kotone] Tray tooltip update failed: {error}");
        }
    }
    if let Some(controls) = app.try_state::<TrayControls>() {
        if let Err(error) = controls.pause_item.set_enabled(active.is_some()) {
            eprintln!("[Kotone] Tray menu update failed: {error}");
        }
    }
}

/// Shows the tray menu, the tray tooltip and an open setup window's title in the UI
/// language after it changed.
fn follow_ui_language(app: &tauri::AppHandle) {
    let language = native_language(app);
    if let Some(controls) = app.try_state::<TrayControls>() {
        let items = [
            &controls.open_item,
            &controls.pause_item,
            &controls.quit_item,
        ];
        for (item, text) in items.into_iter().zip(tray_menu_texts(language)) {
            if let Err(error) = item.set_text(text) {
                eprintln!("[Kotone] Tray menu update failed: {error}");
            }
        }
    }
    if let Some(setup) = app.get_webview_window(SETUP_WINDOW_LABEL) {
        if let Err(error) = setup.set_title(NativeText::SetupWindowTitle.text(language)) {
            eprintln!("[Kotone] Setup window title update failed: {error}");
        }
    }
    refresh_k4_background_status(app);
}

fn k4_game_display_name(profile: &profiles::GameProfile) -> String {
    let stored = profile.display_name.trim();
    if !stored.is_empty() && !stored.eq_ignore_ascii_case("game") {
        return stored.to_string();
    }
    Path::new(&profile.canonical_installation_path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Saved game".to_string())
}

fn current_app_settings(state: &AppState) -> translator::cache::AppSettings {
    *state
        .app_settings
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlCenterCloseAction {
    /// Destroy the Control Center to free memory and keep running in the tray.
    EnterMiniMode,
    Exit,
}

/// Running background work always keeps the app alive, whatever the setting says.
fn control_center_close_action(
    close_to_tray: bool,
    background_work_running: bool,
) -> ControlCenterCloseAction {
    if close_to_tray || background_work_running {
        ControlCenterCloseAction::EnterMiniMode
    } else {
        ControlCenterCloseAction::Exit
    }
}

/// A translation, a translation install or a Local AI setup, which closing the window must not
/// stop.
fn background_work_running(state: &AppState) -> bool {
    k4_generation_running(state)
        || state.translation_installs.any_running()
        || state.runtime_setup_running.load(Ordering::SeqCst)
}

fn handle_control_center_close(app: &tauri::AppHandle) {
    let (close_to_tray, background_work_running) = match app.try_state::<AppState>() {
        Some(state) => (
            current_app_settings(&state).close_to_tray,
            background_work_running(&state),
        ),
        None => (false, false),
    };
    match control_center_close_action(close_to_tray, background_work_running) {
        ControlCenterCloseAction::EnterMiniMode => {
            if let Err(error) = enter_background_mode(app) {
                eprintln!("[Kotone] Background mode failed: {error}");
            }
        }
        ControlCenterCloseAction::Exit => {
            // RunEvent::Exit stops llama-server and releases keep-awake.
            if let Some(setup) = app.get_webview_window(SETUP_WINDOW_LABEL) {
                let _ = setup.close();
            }
            app.exit(0);
        }
    }
}

/// Destroys the Control Center to free memory. A game analysis started from it has no
/// window left to report to and is cancelled; K4 generations keep running.
fn enter_background_mode(app: &tauri::AppHandle) -> Result<(), String> {
    let Some(window) = app.get_webview_window(CONTROL_CENTER_LABEL) else {
        return Ok(());
    };
    if let Some(state) = app.try_state::<AppState>() {
        cancel_active_game_analysis_for_cleanup(&state);
    }
    window.destroy().map_err(|error| error.to_string())
}

/// Quits at once when no translation runs; otherwise asks first, and on confirm stops
/// the translation the same way Pause does before exiting. While an install changes game
/// files it does not quit, because stopping it partway would leave the game half-changed.
fn request_quit(app: &tauri::AppHandle) {
    if refuse_quit_while_files_change(app) {
        return;
    }
    let running = app
        .try_state::<AppState>()
        .is_some_and(|state| k4_generation_running(&state));
    if !running {
        app.exit(0);
        return;
    }
    let language = native_language(app);
    let app_for_answer = app.clone();
    app.dialog()
        .message(NativeText::QuitConfirmMessage.text(language))
        .title(NativeText::QuitConfirmTitle.text(language))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            NativeText::QuitConfirmQuit.text(language).to_string(),
            NativeText::QuitConfirmCancel.text(language).to_string(),
        ))
        .show(move |confirmed| {
            // An install may have started while the question was open.
            if confirmed && !refuse_quit_while_files_change(&app_for_answer) {
                pause_k4_generations_from_tray(&app_for_answer);
                app_for_answer.exit(0);
            }
        });
}

/// Explains that Kotone does not quit while it changes a game's files, and returns true then.
fn refuse_quit_while_files_change(app: &tauri::AppHandle) -> bool {
    let changing_files = app
        .try_state::<AppState>()
        .is_some_and(|state| state.translation_installs.any_running());
    if changing_files {
        let language = native_language(app);
        app.dialog()
            .message(NativeText::QuitBusyMessage.text(language))
            .title(NativeText::QuitBusyTitle.text(language))
            .kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::OkCustom(
                NativeText::QuitBusyOk.text(language).to_string(),
            ))
            .show(|_| {});
    }
    changing_files
}

#[derive(Debug, Clone, serde::Serialize)]
struct RuntimeSetupModelContext {
    selected_model: translator::model_catalog::ModelDescriptor,
    active_model: translator::model_catalog::ActiveModelSelection,
    install_target_dir: String,
    runtime_executable_path: String,
    model_file_path: String,
}

#[derive(Debug, Clone, serde::Serialize)]
struct AppStorageStats {
    app_local_data_dir: String,
    total_bytes: u64,
    ai_runtime_bytes: u64,
    model_bytes: u64,
    translation_cache_bytes: u64,
    skipped_entries: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
struct AppStorageDiagnostics {
    app_local_data_dir: String,
    cache: translator::cache::CacheStorageDiagnostics,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "source_kind", rename_all = "snake_case")]
pub enum ActiveAiSource {
    None,
    Local {
        model_id: String,
        display_name: String,
    },
    Cloud {
        provider_kind: cloud_provider_smoke::CloudProviderKind,
        provider_label: String,
        model_id: String,
        display_name: String,
    },
}

impl Default for ActiveAiSource {
    fn default() -> Self {
        Self::None
    }
}

fn set_active_ai_source(
    state: &AppState,
    source: ActiveAiSource,
) -> Result<ActiveAiSource, String> {
    let mut guard = state
        .active_ai_source
        .lock()
        .map_err(|_| "Active AI source state is unavailable.".to_string())?;
    *guard = source.clone();
    Ok(source)
}

fn normalize_chat_test_request_id(request_id: &str) -> Result<String, String> {
    let trimmed = request_id.trim();
    if trimmed.is_empty() {
        return Err("Chat test request ID is required.".to_string());
    }
    if trimmed.len() > 80
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err("Chat test request ID contains invalid characters.".to_string());
    }
    Ok(trimmed.to_string())
}

fn register_chat_test_request(
    state: &AppState,
    request_id: &str,
) -> Result<CancellationToken, String> {
    let normalized_id = normalize_chat_test_request_id(request_id)?;
    let token = CancellationToken::new();
    let mut guard = state
        .chat_test_requests
        .lock()
        .map_err(|_| "Chat test cancellation state is unavailable.".to_string())?;
    if guard.contains_key(&normalized_id) {
        return Err("Chat test request ID is already active.".to_string());
    }
    guard.insert(normalized_id, token.clone());
    Ok(token)
}

fn finish_chat_test_request(state: &AppState, request_id: &str) {
    if let Ok(normalized_id) = normalize_chat_test_request_id(request_id) {
        if let Ok(mut guard) = state.chat_test_requests.lock() {
            guard.remove(&normalized_id);
        }
    }
}

fn cancel_active_k4_generations_for_cleanup(state: &AppState) {
    let mut runs = state
        .k4_generation_requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for run in runs.values() {
        run.cancel_token.cancel();
    }
    runs.clear();
    state
        .keep_awake
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .release_all();
}

fn clear_runtime_setup_model_id(state: &AppState) -> Result<(), String> {
    let mut setup_model_id = state
        .setup_model_id
        .lock()
        .map_err(|_| "Runtime setup model state is unavailable.".to_string())?;
    *setup_model_id = None;
    Ok(())
}

fn shutdown_owned_local_runtime(state: &AppState) -> Result<(), String> {
    {
        let mut session_guard = state
            .local_runtime_session
            .lock()
            .map_err(|_| "Runtime session state is unavailable.".to_string())?;
        *session_guard = None;
    }
    stop_owned_local_runtime_process(state)?;
    clear_runtime_setup_model_id(state)?;
    Ok(())
}

/// Stops the owned llama-server and clears its identity and client. The runtime
/// session is kept so a crash restart can relaunch the same spec.
fn stop_owned_local_runtime_process(state: &AppState) -> Result<(), String> {
    let owned_process = {
        let mut guard = state
            .server_process
            .lock()
            .map_err(|_| "Runtime process state is unavailable.".to_string())?;
        guard.take()
    };
    if let Some((mut child, job)) = owned_process {
        translator::runtime::shutdown_llama_server(&mut child, job);
    }

    {
        let mut id_guard = state
            .server_identity
            .lock()
            .map_err(|_| "Runtime identity state is unavailable.".to_string())?;
        *id_guard = None;
    }
    {
        let mut client_guard = state
            .client
            .lock()
            .map_err(|_| "Translation client state is unavailable.".to_string())?;
        *client_guard = None;
    }
    Ok(())
}

/// Cheap liveness check of the owned llama-server process (no HTTP request).
pub(crate) fn owned_local_runtime_alive(state: &AppState) -> Result<bool, String> {
    let mut guard = state
        .server_process
        .lock()
        .map_err(|_| "Runtime process state is unavailable.".to_string())?;
    match guard.as_mut() {
        Some((child, _job)) => child
            .try_wait()
            .map(|exit_status| exit_status.is_none())
            .map_err(|error| format!("server process state is unavailable: {}", error)),
        None => Ok(false),
    }
}

fn collect_directory_size(path: &Path, total_bytes: &mut u64, skipped_entries: &mut u64) {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => {
            *skipped_entries = skipped_entries.saturating_add(1);
            return;
        }
    };

    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        *skipped_entries = skipped_entries.saturating_add(1);
        return;
    }
    if metadata.is_file() {
        *total_bytes = total_bytes.saturating_add(metadata.len());
        return;
    }
    if !metadata.is_dir() {
        *skipped_entries = skipped_entries.saturating_add(1);
        return;
    }

    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => {
            *skipped_entries = skipped_entries.saturating_add(1);
            return;
        }
    };

    for entry in entries {
        match entry {
            Ok(entry) => collect_directory_size(&entry.path(), total_bytes, skipped_entries),
            Err(_) => *skipped_entries = skipped_entries.saturating_add(1),
        }
    }
}

pub(crate) fn directory_size_bytes(path: &Path) -> (u64, u64) {
    let mut total_bytes = 0;
    let mut skipped_entries = 0;
    collect_directory_size(path, &mut total_bytes, &mut skipped_entries);
    (total_bytes, skipped_entries)
}

#[tauri::command]
fn get_app_storage_stats(app: tauri::AppHandle) -> Result<AppStorageStats, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let ai_runtime_dir = translator::runtime::get_ai_runtime_dir(&local_data_dir);
    let model_dir = translator::runtime::get_models_dir(&local_data_dir);
    let translation_cache_path = local_data_dir.join("translation_cache.db");

    let (total_bytes, total_skipped) = directory_size_bytes(&local_data_dir);
    let (ai_runtime_bytes, _) = directory_size_bytes(&ai_runtime_dir);
    let (model_bytes, _) = directory_size_bytes(&model_dir);
    let translation_cache_bytes = fs::metadata(&translation_cache_path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);

    Ok(AppStorageStats {
        app_local_data_dir: local_data_dir.to_string_lossy().to_string(),
        total_bytes,
        ai_runtime_bytes,
        model_bytes,
        translation_cache_bytes,
        skipped_entries: total_skipped,
    })
}

#[tauri::command]
async fn get_app_storage_diagnostics(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<AppStorageDiagnostics, String> {
    let app_local_data_dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();
    let live = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache.storage_diagnostics().map_err(|e| e.to_string())?
    };
    let cache = tokio::task::spawn_blocking(move || live.with_durable_snapshot())
        .await
        .map_err(|_| {
            "Storage diagnostics worker failed [STORAGE_DIAGNOSTICS_WORKER]".to_string()
        })?;

    Ok(AppStorageDiagnostics {
        app_local_data_dir,
        cache,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SetupWindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub(crate) fn center_setup_window_in_work_area(
    work_x: i32,
    work_y: i32,
    work_width: u32,
    work_height: u32,
    scale_factor: f64,
) -> SetupWindowBounds {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };

    let work_width_logical = work_width as f64 / scale;
    let work_height_logical = work_height as f64 / scale;
    let work_x_logical = work_x as f64 / scale;
    let work_y_logical = work_y as f64 / scale;

    let width = SETUP_WINDOW_WIDTH.min(work_width_logical).max(360.0);
    let height = SETUP_WINDOW_HEIGHT.min(work_height_logical).max(420.0);

    let x = work_x_logical + ((work_width_logical - width) / 2.0).max(0.0);
    let y = work_y_logical + ((work_height_logical - height) / 2.0).max(0.0);

    SetupWindowBounds {
        x,
        y,
        width,
        height,
    }
}

#[tauri::command]
async fn open_runtime_setup_window(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    model_id: Option<String>,
) -> Result<(), String> {
    RUNTIME_SETUP_FINISHING.store(false, Ordering::SeqCst);

    let setup_context = runtime_setup_model_context(&app, &state, model_id.as_deref())
        .map_err(|error| error.message)?;
    set_runtime_setup_model_id(&state, &setup_context.selected_model.model_id)
        .map_err(|error| error.message)?;

    if let Some(window) = app.get_webview_window(SETUP_WINDOW_LABEL) {
        window.show().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())?;
        let _ = window.emit("runtime-setup-model-changed", setup_context);
        return Ok(());
    }

    let target_monitor = if let Some(cc_window) = app.get_webview_window(CONTROL_CENTER_LABEL) {
        cc_window
            .current_monitor()
            .map_err(|e| e.to_string())?
            .or(app.primary_monitor().map_err(|e| e.to_string())?)
    } else {
        app.primary_monitor().map_err(|e| e.to_string())?
    }
    .ok_or_else(|| "No monitor available for setup window".to_string())?;

    let work_area = target_monitor.work_area();
    let bounds = center_setup_window_in_work_area(
        work_area.position.x,
        work_area.position.y,
        work_area.size.width,
        work_area.size.height,
        target_monitor.scale_factor(),
    );

    let window = tauri::WebviewWindowBuilder::new(
        &app,
        SETUP_WINDOW_LABEL,
        tauri::WebviewUrl::App("setup.html".into()),
    )
    .title(native_text(&app, NativeText::SetupWindowTitle))
    .decorations(true)
    .resizable(true)
    .fullscreen(false)
    .always_on_top(false)
    .inner_size(bounds.width, bounds.height)
    .min_inner_size(SETUP_WINDOW_MIN_WIDTH, SETUP_WINDOW_MIN_HEIGHT)
    .position(bounds.x, bounds.y)
    .focused(true)
    .skip_taskbar(false)
    .focusable(true)
    .build()
    .map_err(|e| e.to_string())?;

    let window_clone = window.clone();
    let app_for_setup_close = app.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            if RUNTIME_SETUP_FINISHING.load(Ordering::SeqCst) {
                return;
            }
            api.prevent_close();
            if show_control_center_window(&app_for_setup_close).is_ok() {
                let _ = window_clone.hide();
            }
        }
    });

    window
        .set_ignore_cursor_events(false)
        .map_err(|e| e.to_string())?;
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())?;
    let _ = window.emit("runtime-setup-model-changed", setup_context);
    Ok(())
}

#[tauri::command]
fn show_control_center(app: tauri::AppHandle) -> Result<(), String> {
    show_control_center_window(&app)
}

#[tauri::command]
fn finish_runtime_setup(app: tauri::AppHandle) -> Result<(), String> {
    show_control_center_window(&app)?;
    if let Some(window) = app.get_webview_window(CONTROL_CENTER_LABEL) {
        let _ = window.emit("runtime-setup-finished", ());
    }
    if let Some(window) = app.get_webview_window(SETUP_WINDOW_LABEL) {
        RUNTIME_SETUP_FINISHING.store(true, Ordering::SeqCst);
        if let Err(error) = window.close() {
            RUNTIME_SETUP_FINISHING.store(false, Ordering::SeqCst);
            return Err(error.to_string());
        }
    }
    Ok(())
}

#[tauri::command]
async fn get_runtime_readiness(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<translator::runtime::RuntimeReadinessStatus, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let setup_context =
        runtime_setup_model_context(&app, &state, None).map_err(|error| error.message)?;
    let files_installed = translator::runtime::check_runtime_status_for_model(
        &local_data_dir,
        &setup_context.selected_model.model_id,
    )?;
    let expected_model_path = translator::runtime::get_installed_model_path_for_id(
        &local_data_dir,
        &setup_context.selected_model.model_id,
    )?;

    let server_running = owned_local_runtime_alive(&state)?;

    let identity = {
        let guard = state
            .server_identity
            .lock()
            .map_err(|_| "Failed to lock identity".to_string())?;
        guard.clone()
    };

    let health_error = if files_installed && server_running {
        match identity {
            Some(id) if id.model_path == expected_model_path => {
                translator::runtime::check_llama_health_on_port(id.port, &id.session_token)
                    .await
                    .err()
            }
            Some(_) => Some("server identity model does not match selected model".to_string()),
            None => Some("server identity is missing".to_string()),
        }
    } else {
        None
    };

    Ok(translator::runtime::describe_runtime_readiness_for_model(
        files_installed,
        server_running,
        health_error.as_deref(),
        &setup_context.selected_model.model_id,
    ))
}

#[tauri::command]
fn list_models(
    app: tauri::AppHandle,
) -> Result<Vec<translator::model_catalog::ModelDescriptor>, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    Ok(translator::model_catalog::list_model_catalog(
        &local_data_dir,
    ))
}

#[tauri::command]
fn get_active_model(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<
    translator::model_catalog::ActiveModelSelection,
    translator::model_catalog::ModelSelectionError,
> {
    let local_data_dir = app
        .path()
        .app_local_data_dir()
        .map_err(translator::model_catalog::ModelSelectionError::persistence_unavailable)?;
    let catalog = translator::model_catalog::list_model_catalog(&local_data_dir);
    let cache = state.cache.lock().map_err(|_| {
        translator::model_catalog::ModelSelectionError::persistence_unavailable(
            "cache mutex is unavailable",
        )
    })?;
    let fallback = translator::model_catalog::get_active_model_selection(&cache, &catalog)?;
    runtime_session_active_selection(&state, &catalog, fallback)
}

#[tauri::command]
fn set_active_model(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    model_id: String,
) -> Result<
    translator::model_catalog::SetActiveModelResult,
    translator::model_catalog::ModelSelectionError,
> {
    let local_data_dir = app
        .path()
        .app_local_data_dir()
        .map_err(translator::model_catalog::ModelSelectionError::persistence_unavailable)?;
    select_active_local_model(&state, &local_data_dir, &model_id)
}

fn select_active_local_model(
    state: &AppState,
    local_data_dir: &Path,
    model_id: &str,
) -> Result<
    translator::model_catalog::SetActiveModelResult,
    translator::model_catalog::ModelSelectionError,
> {
    ensure_ai_source_unlocked(state).map_err(|message| {
        translator::model_catalog::ModelSelectionError {
            code:
                translator::model_catalog::ModelSelectionErrorCode::AiSourceLockedDuringTranslation,
            message,
        }
    })?;
    let catalog = translator::model_catalog::list_model_catalog(local_data_dir);
    let cache = state.cache.lock().map_err(|_| {
        translator::model_catalog::ModelSelectionError::persistence_unavailable(
            "cache mutex is unavailable",
        )
    })?;
    translator::model_catalog::set_active_model_selection(&cache, &catalog, model_id)
}

fn set_runtime_setup_model_id(
    state: &AppState,
    model_id: &str,
) -> Result<(), translator::model_catalog::ModelSelectionError> {
    let mut setup_model_id = state.setup_model_id.lock().map_err(|_| {
        translator::model_catalog::ModelSelectionError::persistence_unavailable(
            "setup model mutex is unavailable",
        )
    })?;
    *setup_model_id = Some(model_id.to_string());
    Ok(())
}

fn runtime_setup_model_context(
    app: &tauri::AppHandle,
    state: &AppState,
    requested_model_id: Option<&str>,
) -> Result<RuntimeSetupModelContext, translator::model_catalog::ModelSelectionError> {
    let local_data_dir = app
        .path()
        .app_local_data_dir()
        .map_err(translator::model_catalog::ModelSelectionError::persistence_unavailable)?;
    let catalog = translator::model_catalog::list_model_catalog(&local_data_dir);
    let active_model = {
        let cache = state.cache.lock().map_err(|_| {
            translator::model_catalog::ModelSelectionError::persistence_unavailable(
                "cache mutex is unavailable",
            )
        })?;
        translator::model_catalog::get_active_model_selection(&cache, &catalog)?
    };
    let stored_model_id = if requested_model_id.is_none() {
        state
            .setup_model_id
            .lock()
            .map_err(|_| {
                translator::model_catalog::ModelSelectionError::persistence_unavailable(
                    "setup model mutex is unavailable",
                )
            })?
            .clone()
    } else {
        None
    };
    let setup_model = translator::model_catalog::find_setup_model(
        &catalog,
        requested_model_id.or(stored_model_id.as_deref()),
        &active_model.model_id,
    )?;
    let model_dir =
        translator::runtime::get_model_dir_for_id(&local_data_dir, &setup_model.model_id)
            .map_err(translator::model_catalog::ModelSelectionError::persistence_unavailable)?;
    Ok(RuntimeSetupModelContext {
        selected_model: setup_model.clone(),
        active_model,
        install_target_dir: model_dir.to_string_lossy().to_string(),
        runtime_executable_path: translator::runtime::get_server_path(&local_data_dir)
            .to_string_lossy()
            .to_string(),
        model_file_path: translator::runtime::get_model_path_for_id(
            &local_data_dir,
            &setup_model.model_id,
        )
        .map_err(translator::model_catalog::ModelSelectionError::persistence_unavailable)?
        .to_string_lossy()
        .to_string(),
    })
}

fn runtime_session_active_selection(
    state: &AppState,
    catalog: &[translator::model_catalog::ModelDescriptor],
    fallback: translator::model_catalog::ActiveModelSelection,
) -> Result<
    translator::model_catalog::ActiveModelSelection,
    translator::model_catalog::ModelSelectionError,
> {
    let stored_model_id = state
        .setup_model_id
        .lock()
        .map_err(|_| {
            translator::model_catalog::ModelSelectionError::persistence_unavailable(
                "setup model mutex is unavailable",
            )
        })?
        .clone();
    let Some(model_id) = stored_model_id else {
        return Ok(fallback);
    };
    let model =
        translator::model_catalog::find_setup_model(catalog, Some(&model_id), &fallback.model_id)?;
    Ok(translator::model_catalog::ActiveModelSelection {
        model_id: model.model_id.clone(),
        display_name: model.display_name.clone(),
        provider_id: model.provider_id.clone(),
        provider_kind: model.provider_kind,
        source: translator::model_catalog::ActiveModelSelectionSource::Session,
        fallback_reason: None,
    })
}

#[tauri::command]
fn get_runtime_setup_model(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<RuntimeSetupModelContext, translator::model_catalog::ModelSelectionError> {
    let context = runtime_setup_model_context(&app, &state, None)?;
    set_runtime_setup_model_id(&state, &context.selected_model.model_id)?;
    Ok(context)
}

#[tauri::command]
fn set_runtime_setup_model(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    model_id: String,
) -> Result<RuntimeSetupModelContext, translator::model_catalog::ModelSelectionError> {
    let context = runtime_setup_model_context(&app, &state, Some(&model_id))?;
    set_runtime_setup_model_id(&state, &context.selected_model.model_id)?;
    Ok(context)
}

#[tauri::command]
async fn get_model_runtime_status(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<
    translator::model_catalog::ModelRuntimeStatus,
    translator::model_catalog::ModelRuntimeStatusError,
> {
    snapshot_model_runtime_status_for_model(&app, &*state, None, true).await
}

#[tauri::command]
async fn get_model_runtime_status_for_model(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    model_id: String,
) -> Result<
    translator::model_catalog::ModelRuntimeStatus,
    translator::model_catalog::ModelRuntimeStatusError,
> {
    snapshot_model_runtime_status_for_model(&app, &*state, Some(model_id.as_str()), false).await
}

async fn snapshot_model_runtime_status(
    app: &tauri::AppHandle,
    state: &AppState,
) -> Result<
    translator::model_catalog::ModelRuntimeStatus,
    translator::model_catalog::ModelRuntimeStatusError,
> {
    snapshot_model_runtime_status_for_model(app, state, None, true).await
}

async fn snapshot_model_runtime_status_for_model(
    app: &tauri::AppHandle,
    state: &AppState,
    requested_model_id: Option<&str>,
    prefer_loaded_identity: bool,
) -> Result<
    translator::model_catalog::ModelRuntimeStatus,
    translator::model_catalog::ModelRuntimeStatusError,
> {
    let local_data_dir = app
        .path()
        .app_local_data_dir()
        .map_err(translator::model_catalog::ModelRuntimeStatusError::status_unavailable)?;
    let catalog = translator::model_catalog::list_model_catalog(&local_data_dir);
    let selected_model = if let Some(model_id) = requested_model_id {
        translator::model_catalog::active_model_selection_for_model_id(&catalog, model_id)
            .map_err(translator::model_catalog::ModelRuntimeStatusError::from)?
    } else {
        let cache = state.cache.lock().map_err(|_| {
            translator::model_catalog::ModelRuntimeStatusError::active_selection_unavailable(
                "cache mutex is unavailable",
            )
        })?;
        let fallback = translator::model_catalog::get_active_model_selection(&cache, &catalog)
            .map_err(translator::model_catalog::ModelRuntimeStatusError::from)?;
        runtime_session_active_selection(state, &catalog, fallback)
            .map_err(translator::model_catalog::ModelRuntimeStatusError::from)?
    };
    let owned_server_running = owned_local_runtime_alive(state)
        .map_err(translator::model_catalog::ModelRuntimeStatusError::status_unavailable)?;
    let compute_backend = state
        .local_runtime_session
        .lock()
        .map_err(|_| {
            translator::model_catalog::ModelRuntimeStatusError::status_unavailable(
                "runtime session mutex is unavailable",
            )
        })?
        .as_ref()
        .map(|session| session.compute_backend.clone());
    let owned_server_identity = {
        let guard = state.server_identity.lock().map_err(|_| {
            translator::model_catalog::ModelRuntimeStatusError::status_unavailable(
                "server identity mutex is unavailable",
            )
        })?;
        guard.clone()
    };
    let health_probe_result = if owned_server_running {
        match owned_server_identity.as_ref() {
            Some(identity) => Some(
                translator::runtime::check_llama_health_on_port(
                    identity.port,
                    &identity.session_token,
                )
                .await,
            ),
            None => None,
        }
    } else {
        None
    };
    let active_model = if prefer_loaded_identity && owned_server_running {
        if let Some(identity) = owned_server_identity.as_ref() {
            translator::model_catalog::active_model_selection_from_runtime_identity(
                &local_data_dir,
                &catalog,
                identity,
            )?
            .unwrap_or(selected_model)
        } else {
            selected_model
        }
    } else {
        selected_model
    };

    translator::model_catalog::get_model_runtime_status(
        &local_data_dir,
        &catalog,
        active_model,
        translator::model_catalog::LocalRuntimeObservation {
            owned_server_running,
            owned_server_identity,
            health_probe_result,
            compute_backend,
        },
    )
    .await
}

#[derive(Debug, Clone, serde::Serialize)]
struct ConfiguredCloudProviderStatus {
    provider_kind: cloud_provider_smoke::CloudProviderKind,
    configured: bool,
    key_fingerprint: Option<String>,
}

#[tauri::command]
fn list_curated_cloud_models() -> Vec<cloud_provider_smoke::CuratedCloudProviderCatalog> {
    cloud_provider_smoke::curated_cloud_model_catalog()
}

#[tauri::command]
fn get_active_ai_source(state: tauri::State<'_, AppState>) -> Result<ActiveAiSource, String> {
    state
        .active_ai_source
        .lock()
        .map(|source| source.clone())
        .map_err(|_| "Active AI source state is unavailable.".to_string())
}

#[tauri::command]
fn clear_active_ai_source(state: tauri::State<'_, AppState>) -> Result<ActiveAiSource, String> {
    clear_ai_source(&state)
}

fn clear_ai_source(state: &AppState) -> Result<ActiveAiSource, String> {
    ensure_ai_source_unlocked(state)?;
    shutdown_owned_local_runtime(state)?;
    state.keep_local_ai.store(false, Ordering::SeqCst);
    set_active_ai_source(state, ActiveAiSource::None)
}

#[tauri::command]
fn set_active_cloud_model(
    state: tauri::State<'_, AppState>,
    provider_kind: cloud_provider_smoke::CloudProviderKind,
    model_id: String,
) -> Result<ActiveAiSource, String> {
    select_cloud_model(&state, provider_kind, &model_id)
}

fn select_cloud_model(
    state: &AppState,
    provider_kind: cloud_provider_smoke::CloudProviderKind,
    model_id: &str,
) -> Result<ActiveAiSource, String> {
    ensure_ai_source_unlocked(state)?;
    let model = cloud_provider_smoke::find_curated_cloud_model(provider_kind, model_id)
        .ok_or_else(|| {
            "Selected cloud model is not in the curated K3 cloud catalog.".to_string()
        })?;
    if credential_store::get_api_key(provider_kind.credential_key())?.is_none() {
        return Err("Save a valid API key before selecting this cloud model.".to_string());
    }
    shutdown_owned_local_runtime(state)?;
    set_active_ai_source(
        state,
        ActiveAiSource::Cloud {
            provider_kind,
            provider_label: provider_kind.display_label().to_string(),
            model_id: model.model_id,
            display_name: model.display_name,
        },
    )
}

/// Tests `api_key`, and ONLY persists it to Windows Credential Manager if the test
/// passes (K3_Part_3.md §13.2). Never writes an unvalidated key.
#[tauri::command]
async fn save_cloud_provider_api_key(
    provider_kind: cloud_provider_smoke::CloudProviderKind,
    api_key: String,
) -> Result<
    cloud_provider_smoke::CloudProviderKeyTestResult,
    cloud_provider_smoke::CloudProviderKeyTestError,
> {
    let mut result = cloud_provider_smoke::test_cloud_provider_key(provider_kind, &api_key).await?;
    if result.auth_status == cloud_provider_smoke::CloudProviderAuthStatus::Passed {
        credential_store::store_api_key(provider_kind.credential_key(), &api_key).map_err(
            |error| cloud_provider_smoke::CloudProviderKeyTestError {
                code: "credential_store_write_failed".to_string(),
                message: error,
                provider_kind: Some(provider_kind),
                key_fingerprint: Some(result.key_fingerprint.clone()),
            },
        )?;
        cloud_provider_smoke::apply_curated_available_models(&mut result);
    }
    Ok(result)
}

/// Deletes a provider's saved key from Windows Credential Manager (K3_Part_3.md §13.2).
#[tauri::command]
fn remove_cloud_provider_api_key(
    state: tauri::State<'_, AppState>,
    provider_kind: cloud_provider_smoke::CloudProviderKind,
) -> Result<(), String> {
    credential_store::remove_api_key(provider_kind.credential_key())?;
    let active_provider_matches = {
        let guard = state
            .active_ai_source
            .lock()
            .map_err(|_| "Active AI source state is unavailable.".to_string())?;
        matches!(
            &*guard,
            ActiveAiSource::Cloud {
                provider_kind: active_provider_kind,
                ..
            } if *active_provider_kind == provider_kind
        )
    };
    if active_provider_matches {
        let _ = set_active_ai_source(&state, ActiveAiSource::None)?;
    }
    Ok(())
}

/// Reports {configured, masked fingerprint} for every known cloud provider with NO
/// network call and NO plaintext key exposure — safe to call on every Model & Runtime
/// page load (K3_Part_3.md §13.2 step 7).
#[tauri::command]
fn list_configured_cloud_providers() -> Result<Vec<ConfiguredCloudProviderStatus>, String> {
    let mut statuses = Vec::with_capacity(cloud_provider_smoke::CloudProviderKind::ALL.len());
    for provider_kind in cloud_provider_smoke::CloudProviderKind::ALL {
        let stored_key = credential_store::get_api_key(provider_kind.credential_key())?;
        let (configured, key_fingerprint) = match stored_key {
            Some(key) => (true, Some(cloud_provider_smoke::key_fingerprint(&key))),
            None => (false, None),
        };
        statuses.push(ConfiguredCloudProviderStatus {
            provider_kind,
            configured,
            key_fingerprint,
        });
    }
    Ok(statuses)
}

/// Revalidates a saved provider key and refreshes Kotone's curated K3 model list
/// without sending plaintext secrets back to the frontend. This closes the
/// restart/reinstall gap where Credential Manager still has a key but the
/// in-memory frontend model cache is empty.
#[tauri::command]
async fn refresh_saved_cloud_provider_models(
    provider_kind: cloud_provider_smoke::CloudProviderKind,
) -> Result<
    cloud_provider_smoke::CloudProviderKeyTestResult,
    cloud_provider_smoke::CloudProviderKeyTestError,
> {
    let api_key = credential_store::get_api_key(provider_kind.credential_key())
        .map_err(|error| cloud_provider_smoke::CloudProviderKeyTestError {
            code: "credential_store_read_failed".to_string(),
            message: error,
            provider_kind: Some(provider_kind),
            key_fingerprint: None,
        })?
        .ok_or_else(|| cloud_provider_smoke::CloudProviderKeyTestError {
            code: "no_saved_api_key".to_string(),
            message: "No saved API key for this provider. Save a key first.".to_string(),
            provider_kind: Some(provider_kind),
            key_fingerprint: None,
        })?;

    let mut result = cloud_provider_smoke::test_cloud_provider_key(provider_kind, &api_key).await?;
    cloud_provider_smoke::apply_curated_available_models(&mut result);
    Ok(result)
}

/// Sends one real, user-initiated chat-test message to a configured cloud provider,
/// reading the saved key server-side only (K3_Part_3.md §14.2). Test-only surface —
/// does not touch the translation cache or the real translation pipeline (§14.3).
/// Streams the reply token-by-token via the `cloud-chat-test-token` event as the
/// provider actually generates it, in addition to returning the full text on completion.
#[tauri::command]
async fn send_cloud_chat_test_message(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    provider_kind: cloud_provider_smoke::CloudProviderKind,
    model_id: String,
    message: String,
    request_id: String,
) -> Result<cloud_provider_smoke::CloudChatTestResult, cloud_provider_smoke::CloudChatTestError> {
    let api_key = credential_store::get_api_key(provider_kind.credential_key())
        .map_err(|error| cloud_provider_smoke::CloudChatTestError {
            code: "credential_store_read_failed".to_string(),
            message: error,
        })?
        .ok_or_else(|| cloud_provider_smoke::CloudChatTestError {
            code: "no_saved_api_key".to_string(),
            message: "No saved API key for this provider. Save a key first.".to_string(),
        })?;

    let cancel_token = register_chat_test_request(&state, &request_id).map_err(|error| {
        cloud_provider_smoke::CloudChatTestError {
            code: "chat_test_request_state_failed".to_string(),
            message: error,
        }
    })?;

    let result = cloud_provider_smoke::send_cloud_chat_test_message(
        provider_kind,
        &api_key,
        &model_id,
        &message,
        Some(&cancel_token),
        |delta| {
            let _ = app.emit("cloud-chat-test-token", delta);
        },
    )
    .await;
    finish_chat_test_request(&state, &request_id);
    result
}

/// Sends one raw chat message to the currently running local runtime for the Chat Test
/// page (K3_Part_3.md §14.1). Reuses the same `TranslationClient` instance backing real
/// translation — no separate server, no separate config. Streams the reply token-by-
/// token via the `chat-test-token` event as the model actually generates it, in
/// addition to returning the full text on completion.
#[tauri::command]
async fn send_local_chat_test_message(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    message: String,
    request_id: String,
) -> Result<String, String> {
    let client = {
        let guard = state
            .client
            .lock()
            .map_err(|_| "Failed to lock translation client".to_string())?;
        guard.clone()
    };
    let client = client.ok_or_else(|| {
        "Local runtime is not running. Start the runtime before testing chat.".to_string()
    })?;
    let cancel_token = register_chat_test_request(&state, &request_id)?;
    let result = client
        .send_chat_test_message(&message, Some(&cancel_token), |delta| {
            let _ = app.emit("chat-test-token", delta);
        })
        .await;
    finish_chat_test_request(&state, &request_id);
    result
}

#[tauri::command]
fn cancel_chat_test_request(
    state: tauri::State<'_, AppState>,
    request_id: String,
) -> Result<bool, String> {
    let normalized_id = normalize_chat_test_request_id(&request_id)?;
    let token = {
        let guard = state
            .chat_test_requests
            .lock()
            .map_err(|_| "Chat test cancellation state is unavailable.".to_string())?;
        guard.get(&normalized_id).cloned()
    };
    if let Some(token) = token {
        token.cancel();
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
async fn start_runtime_setup(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    model_id: Option<String>,
) -> Result<(), String> {
    ensure_ai_source_unlocked(&state)?;
    if RUNTIME_SETUP_ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Runtime setup is already running.".to_string());
    }

    translator::runtime::DOWNLOAD_PAUSED.store(false, Ordering::SeqCst);
    let _running = RuntimeSetupRunning::start(&state);

    let result = async {
        let setup_context = runtime_setup_model_context(&app, &state, model_id.as_deref())
            .map_err(|error| error.message)?;
        set_runtime_setup_model_id(&state, &setup_context.selected_model.model_id)
            .map_err(|error| error.message)?;
        start_runtime_setup_inner(app.clone(), &setup_context.selected_model).await
    }
    .await;
    RUNTIME_SETUP_ACTIVE.store(false, Ordering::SeqCst);
    result
}

/// A Local AI setup from its start to its end: closing the window does not stop it, and the
/// computer does not go to sleep in the middle of a download of several GB.
struct RuntimeSetupRunning<'a> {
    state: &'a AppState,
    keeps_awake: bool,
}

impl<'a> RuntimeSetupRunning<'a> {
    fn start(state: &'a AppState) -> Self {
        let keeps_awake = current_app_settings(state).keep_awake_during_translation;
        if keeps_awake {
            state
                .keep_awake
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .acquire();
        }
        state.runtime_setup_running.store(true, Ordering::SeqCst);
        Self { state, keeps_awake }
    }
}

impl Drop for RuntimeSetupRunning<'_> {
    fn drop(&mut self) {
        self.state
            .runtime_setup_running
            .store(false, Ordering::SeqCst);
        if self.keeps_awake {
            self.state
                .keep_awake
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .release();
        }
    }
}

#[tauri::command]
fn pause_runtime_setup() {
    translator::runtime::DOWNLOAD_PAUSED.store(true, Ordering::SeqCst);
}

#[tauri::command]
async fn start_installed_runtime(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    ensure_ai_source_unlocked(&state)?;
    let spec = selected_local_model_spec(&app, &state)?;
    start_installed_local_runtime(&app, &spec).await?;
    state.keep_local_ai.store(true, Ordering::SeqCst);
    Ok(())
}

/// Starts the installed runtime for `spec`. Shared by Start Runtime and the K4
/// auto-start; refuses while runtime setup, start or restart is in progress.
async fn start_installed_local_runtime(
    app: &tauri::AppHandle,
    spec: &translator::runtime::RuntimeModelInstallSpec,
) -> Result<(), String> {
    if RUNTIME_SETUP_ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Runtime setup or start is already running.".to_string());
    }

    let result = async {
        let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
        if !translator::runtime::check_runtime_status_for_model(&local_data_dir, &spec.model_id)? {
            return Err(
                "Runtime files are missing. Open Setup to install Local AI. [SETUP_REQUIRED]"
                    .to_string(),
            );
        }

        start_owned_runtime_for_model(app.clone(), &local_data_dir, spec).await
    }
    .await;

    RUNTIME_SETUP_ACTIVE.store(false, Ordering::SeqCst);
    result
}

/// The install spec of the active local model. The K4 auto-start uses it rather than the
/// Setup window's target, which may be another model the user only looked at.
fn active_local_model_spec(
    local_data_dir: &Path,
    state: &AppState,
) -> Result<translator::runtime::RuntimeModelInstallSpec, String> {
    let catalog = translator::model_catalog::list_model_catalog(local_data_dir);
    let active_model = {
        let cache = state
            .cache
            .lock()
            .map_err(|_| "Saved model selection is unavailable.".to_string())?;
        translator::model_catalog::get_active_model_selection(&cache, &catalog)
            .map_err(|error| error.message)?
    };
    let model = translator::model_catalog::find_setup_model(&catalog, None, &active_model.model_id)
        .map_err(|error| error.message)?;
    translator::model_catalog::runtime_install_spec_for_model(model).map_err(|error| error.message)
}

/// A setup that finished downloading while a translation started must not replace the
/// runtime that translation uses.
fn ensure_setup_may_start_runtime(state: &AppState) -> Result<(), String> {
    ensure_ai_source_unlocked(state)
        .map_err(|_| RUNTIME_SETUP_INSTALLED_DURING_TRANSLATION.to_string())
}

fn selected_local_model_spec(
    app: &tauri::AppHandle,
    state: &AppState,
) -> Result<translator::runtime::RuntimeModelInstallSpec, String> {
    let setup_context =
        runtime_setup_model_context(app, state, None).map_err(|error| error.message)?;
    translator::model_catalog::runtime_install_spec_for_model(&setup_context.selected_model)
        .map_err(|error| error.message)
}

async fn start_runtime_setup_inner(
    app: tauri::AppHandle,
    setup_model: &translator::model_catalog::ModelDescriptor,
) -> Result<(), String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let spec = translator::model_catalog::runtime_install_spec_for_model(setup_model)
        .map_err(|error| error.message)?;

    // Setup always hashes the model once: a new download is hashed before it is
    // recorded as verified, and an installed model loses its record here.
    translator::runtime::forget_verified_model_record(
        &translator::runtime::get_installed_model_path_for_id(&local_data_dir, &spec.model_id)?,
    )?;
    // Download AI runtime files (llama-server zip + model gguf)
    translator::runtime::download_ai_runtime_for_model(&local_data_dir, app.clone(), &spec).await?;
    verify_installed_model_file(&local_data_dir, &spec)?;
    let organized_model_path =
        translator::runtime::get_model_path_for_id(&local_data_dir, &spec.model_id)?;
    std::fs::metadata(&organized_model_path).map_err(|error| {
        format!(
            "Selected model did not materialize at the required organized path after setup: {} ({}) [MODEL_ORGANIZED_PATH_REQUIRED]",
            organized_model_path.display(),
            error
        )
    })?;
    ensure_setup_may_start_runtime(&app.state::<AppState>())?;

    let _ = app.emit(
        "runtime-setup-progress",
        translator::runtime::SetupProgress {
            status: "starting_server".to_string(),
            progress: 99.95,
            message: format!("กำลังเริ่ม local AI server สำหรับ {}...", spec.display_name),
            downloaded_bytes: None,
            total_bytes: None,
            speed_bps: None,
            eta_seconds: None,
        },
    );

    start_owned_runtime_for_model(app.clone(), &local_data_dir, &spec).await?;

    let _ = app.emit(
        "runtime-setup-progress",
        translator::runtime::SetupProgress {
            status: "completed".to_string(),
            progress: 100.0,
            message: format!("Local AI server is ready for {}.", spec.display_name),
            downloaded_bytes: None,
            total_bytes: None,
            speed_bps: None,
            eta_seconds: None,
        },
    );

    Ok(())
}

fn verify_installed_model_file(
    local_data_dir: &Path,
    spec: &translator::runtime::RuntimeModelInstallSpec,
) -> Result<PathBuf, String> {
    let model_path =
        translator::runtime::get_installed_model_path_for_id(local_data_dir, &spec.model_id)?;
    translator::runtime::ensure_readable_regular_file(&model_path, "installed GGUF model")
        .map_err(|error| format!("{error} [MODEL_FILE_POSTCONDITION_FAILED]"))?;
    translator::runtime::verify_model_file_sha256(&model_path, &spec.sha256)?;
    Ok(model_path)
}

async fn start_owned_runtime_for_model(
    app: tauri::AppHandle,
    local_data_dir: &Path,
    spec: &translator::runtime::RuntimeModelInstallSpec,
) -> Result<(), String> {
    verify_installed_model_file(local_data_dir, spec)?;
    let state = app.state::<AppState>();
    // The previous server must release GPU memory before the new one loads.
    {
        let mut session_guard = state
            .local_runtime_session
            .lock()
            .map_err(|_| "Runtime session state is unavailable.".to_string())?;
        *session_guard = None;
    }
    stop_owned_local_runtime_process(&state)?;

    let server_path = translator::runtime::get_server_path(local_data_dir);
    let detected_device = tokio::task::spawn_blocking(move || {
        translator::compute_backend::detect_compute_device(&server_path)
    })
    .await
    .map_err(|error| format!("GPU detection task failed: {}", error))?;
    let (device, gpu_detection_failure) = match detected_device {
        Ok(device) => (device, None),
        Err(reason) => (
            translator::compute_backend::ComputeDevice::Cpu,
            Some(reason),
        ),
    };
    let launch = translator::runtime::LlamaServerLaunch {
        model_id: spec.model_id.clone(),
        context_tokens: spec.context_tokens,
        device,
    };
    let (server, session) = translator::runtime::start_healthy_llama_server_with_cpu_fallback(
        local_data_dir,
        launch,
        gpu_detection_failure,
    )
    .await?;
    publish_owned_local_runtime(&state, server, session, false)?;
    let _ = set_active_ai_source(
        &state,
        ActiveAiSource::Local {
            model_id: spec.model_id.clone(),
            display_name: spec.display_name.clone(),
        },
    )?;

    Ok(())
}

/// Registers a healthy server, its identity, its client and its session together.
/// For a crash restart (`restart`), registers only while `session` is still the
/// recorded session: when the AI source was cleared or switched during the restart,
/// the new server is shut down and an error tagged `[K4_RUNTIME_STOPPED]` is returned.
fn publish_owned_local_runtime(
    state: &AppState,
    server: translator::runtime::OwnedLlamaServer,
    session: translator::runtime::LocalRuntimeSession,
    restart: bool,
) -> Result<(), String> {
    let client = TranslationClient::new(
        format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            server.identity.port
        ),
        session.launch.model_id.clone(),
        server.identity.session_token.clone(),
    )
    .with_compute_backend(session.compute_backend.kind);
    let mut process_guard = state
        .server_process
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut identity_guard = state
        .server_identity
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut client_guard = state.client.lock().unwrap_or_else(PoisonError::into_inner);
    let mut session_guard = state
        .local_runtime_session
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if restart && session_guard.as_ref() != Some(&session) {
        drop((process_guard, identity_guard, client_guard, session_guard));
        let translator::runtime::OwnedLlamaServer { mut child, job, .. } = server;
        translator::runtime::shutdown_llama_server(&mut child, job);
        return Err(
            "Local AI runtime was turned off while it was restarting [K4_RUNTIME_STOPPED]"
                .to_string(),
        );
    }
    if let Some((mut old_child, old_job)) = process_guard.take() {
        translator::runtime::shutdown_llama_server(&mut old_child, old_job);
    }
    *process_guard = Some((server.child, server.job));
    *identity_guard = Some(server.identity);
    *client_guard = Some(client);
    *session_guard = Some(session);
    Ok(())
}

/// Restarts the owned local runtime with the launch it was started with, after its
/// process died or stopped answering. Refuses while runtime setup, start or another
/// restart is in progress. Returns an error tagged `[K4_RUNTIME_STOPPED]` when no
/// runtime was started, every bounded attempt failed, or the AI source was cleared or
/// switched while the runtime was restarting.
pub async fn restart_local_runtime_after_failure(
    state: &AppState,
    local_data_dir: &Path,
) -> Result<(), String> {
    if RUNTIME_SETUP_ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err(
            "Local AI runtime setup, start or restart is already in progress [RUNTIME_RESTART_IN_PROGRESS]"
                .to_string(),
        );
    }
    let result = relaunch_local_runtime_session(state, |launch| async move {
        translator::runtime::start_healthy_llama_server(local_data_dir, &launch).await
    })
    .await;
    RUNTIME_SETUP_ACTIVE.store(false, Ordering::SeqCst);
    result
}

async fn relaunch_local_runtime_session<StartFuture>(
    state: &AppState,
    start_server: impl Fn(translator::runtime::LlamaServerLaunch) -> StartFuture,
) -> Result<(), String>
where
    StartFuture:
        std::future::Future<Output = Result<translator::runtime::OwnedLlamaServer, String>>,
{
    let session = state
        .local_runtime_session
        .lock()
        .map_err(|_| "Runtime session state is unavailable [K4_RUNTIME_STOPPED]".to_string())?
        .clone()
        .ok_or_else(|| {
            "Local AI runtime stopped and no runtime launch is recorded to restart [K4_RUNTIME_STOPPED]"
                .to_string()
        })?;
    stop_owned_local_runtime_process(state)?;

    let mut last_error = String::new();
    for delay_ms in LOCAL_RUNTIME_RESTART_DELAYS_MS {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        match start_server(session.launch.clone()).await {
            Ok(server) => return publish_owned_local_runtime(state, server, session, true),
            Err(error) => last_error = error,
        }
    }
    Err(format!(
        "Local AI runtime stopped and could not be restarted after {} attempts: {} [K4_RUNTIME_STOPPED]",
        LOCAL_RUNTIME_RESTART_DELAYS_MS.len(),
        last_error
    ))
}

#[cfg(test)]
mod local_runtime_supervision_tests {
    use super::*;
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use std::os::windows::process::CommandExt;
    use translator::compute_backend::{ComputeBackendStatus, ComputeDevice};
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;

    pub(super) fn test_app_state() -> AppState {
        AppState {
            cache: Mutex::new(TranslationCache::new_in_memory().expect("cache")),
            client: Mutex::new(None),
            server_process: Mutex::new(None),
            server_identity: Mutex::new(None),
            local_runtime_session: Mutex::new(None),
            setup_model_id: Mutex::new(None),
            active_ai_source: Mutex::new(ActiveAiSource::default()),
            chat_test_requests: Mutex::new(HashMap::new()),
            k4_generation_requests: Mutex::new(HashMap::new()),
            profile_operations: Arc::new(Mutex::new(HashSet::new())),
            game_analysis: Mutex::new(game_analysis::GameAnalysisState::default()),
            app_settings: Mutex::new(translator::cache::AppSettings::default()),
            keep_awake: Mutex::new(keep_awake::KeepAwake::default()),
            covers: game_covers::CoverStore::new(
                std::env::temp_dir().join("kotone-test-app-state-covers"),
            ),
            translation_installs: translation_install::InstallRegistry::default(),
            keep_local_ai: AtomicBool::new(false),
            runtime_setup_running: AtomicBool::new(false),
            colab_results_read: Mutex::new(HashMap::new()),
        }
    }

    fn stand_in_process() -> std::process::Child {
        std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(translator::runtime::CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn stand-in server process")
    }

    fn process_handle(child: &std::process::Child) -> std::os::windows::io::OwnedHandle {
        child
            .as_handle()
            .try_clone_to_owned()
            .expect("duplicate process handle")
    }

    fn process_exited(process: &std::os::windows::io::OwnedHandle) -> bool {
        // SAFETY: `process` is an open process handle owned by the caller.
        unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle() as _), 0) == WAIT_OBJECT_0 }
    }

    fn stand_in_server(port: u16, session_token: &str) -> translator::runtime::OwnedLlamaServer {
        let child = stand_in_process();
        let pid = child.id();
        translator::runtime::OwnedLlamaServer {
            child,
            job: SendHandle(HANDLE::default()),
            identity: translator::runtime::ServerIdentity {
                port,
                pid,
                session_token: session_token.to_string(),
                model_path: PathBuf::new(),
                server_path: PathBuf::new(),
            },
            log_path: PathBuf::new(),
        }
    }

    fn cpu_fallback_session() -> translator::runtime::LocalRuntimeSession {
        translator::runtime::LocalRuntimeSession {
            launch: translator::runtime::LlamaServerLaunch {
                model_id: translator::runtime::DEFAULT_MODEL_ID.to_string(),
                context_tokens: translator::runtime::VN_TRANSLATION_CONTEXT_TOKENS,
                device: ComputeDevice::Cpu,
            },
            compute_backend: ComputeBackendStatus::cpu_fallback(
                "GPU start failed: out of memory".to_string(),
            ),
        }
    }

    fn stop_registered_process(state: &AppState) {
        if let Some((mut child, _)) = state.server_process.lock().expect("process").take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    #[tokio::test]
    async fn crash_restart_publishes_the_same_session_with_a_client_for_the_new_server() {
        let state = test_app_state();
        let mut new_server = mockito::Server::new_async().await;
        let reply = new_server
            .mock("POST", "/v1/chat/completions")
            .match_header("authorization", "Bearer new-token")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                serde_json::json!({ "choices": [{ "message": {
                    "content": serde_json::json!({ "translation": "สวัสดี" }).to_string()
                } }] })
                .to_string(),
            )
            .expect(1)
            .create_async()
            .await;
        let new_port = new_server.socket_address().port();
        let old_child = stand_in_process();
        let old_process = process_handle(&old_child);
        *state.server_process.lock().expect("process") =
            Some((old_child, SendHandle(HANDLE::default())));
        *state.local_runtime_session.lock().expect("session") = Some(cpu_fallback_session());
        let launches = std::cell::RefCell::new(Vec::new());

        let result = relaunch_local_runtime_session(&state, |launch| {
            launches.borrow_mut().push(launch);
            let server = stand_in_server(new_port, "new-token");
            async move { Ok(server) }
        })
        .await;
        let client = state.client.lock().expect("client").clone();
        let translated = match &client {
            Some(client) => Some(client.translate_text("こんにちは", None).await),
            None => None,
        };
        let identity = state.server_identity.lock().expect("identity").clone();
        let session = state.local_runtime_session.lock().expect("session").clone();
        let new_server_alive = owned_local_runtime_alive(&state).expect("liveness");
        stop_registered_process(&state);

        assert_eq!(result, Ok(()));
        assert_eq!(launches.into_inner(), [cpu_fallback_session().launch]);
        assert_eq!(session, Some(cpu_fallback_session()));
        assert!(process_exited(&old_process));
        assert!(new_server_alive);
        let identity = identity.expect("new identity");
        assert_eq!(
            (identity.port, identity.session_token.as_str()),
            (new_port, "new-token")
        );
        assert_eq!(translated, Some(Ok("สวัสดี".to_string())));
        reply.assert_async().await;
    }

    #[tokio::test]
    async fn crash_restart_does_not_bring_back_a_runtime_turned_off_during_the_restart() {
        let state = test_app_state();
        *state.local_runtime_session.lock().expect("session") = Some(cpu_fallback_session());
        let new_process = std::cell::RefCell::new(None);

        let result = relaunch_local_runtime_session(&state, |_launch| {
            // The user clears the AI source while the new server is loading.
            shutdown_owned_local_runtime(&state).expect("clear AI source");
            let server = stand_in_server(11435, "new-token");
            *new_process.borrow_mut() = Some(process_handle(&server.child));
            async move { Ok(server) }
        })
        .await;
        let registered = owned_local_runtime_alive(&state).expect("liveness");
        stop_registered_process(&state);

        let error = result.expect_err("a turned-off runtime stays off");
        assert!(error.contains("turned off"), "{error}");
        assert!(error.ends_with("[K4_RUNTIME_STOPPED]"), "{error}");
        assert!(process_exited(
            new_process.borrow().as_ref().expect("new server started")
        ));
        assert!(!registered);
        assert!(state.server_identity.lock().expect("identity").is_none());
        assert!(state.client.lock().expect("client").is_none());
        assert!(state
            .local_runtime_session
            .lock()
            .expect("session")
            .is_none());
    }

    #[tokio::test]
    async fn crash_restart_stops_the_dead_runtime_and_reports_runtime_stopped() {
        let state = test_app_state();
        let data_dir =
            std::env::temp_dir().join(format!("kotone_runtime_restart_{}", std::process::id()));
        let _ = fs::remove_dir_all(&data_dir);

        let without_session = restart_local_runtime_after_failure(&state, &data_dir).await;

        RUNTIME_SETUP_ACTIVE.store(true, Ordering::SeqCst);
        let while_busy = restart_local_runtime_after_failure(&state, &data_dir).await;
        RUNTIME_SETUP_ACTIVE.store(false, Ordering::SeqCst);

        let child = stand_in_process();
        let process = process_handle(&child);
        let launch = translator::runtime::LlamaServerLaunch {
            model_id: translator::runtime::DEFAULT_MODEL_ID.to_string(),
            context_tokens: translator::runtime::VN_TRANSLATION_CONTEXT_TOKENS,
            device: ComputeDevice::Cpu,
        };
        *state.server_identity.lock().expect("identity") =
            Some(translator::runtime::ServerIdentity {
                port: 11435,
                pid: child.id(),
                session_token: "token".to_string(),
                model_path: PathBuf::new(),
                server_path: PathBuf::new(),
            });
        *state.server_process.lock().expect("process") =
            Some((child, SendHandle(HANDLE::default())));
        *state.client.lock().expect("client") = Some(TranslationClient::new(
            "http://127.0.0.1:11435/v1/chat/completions".to_string(),
            launch.model_id.clone(),
            "token".to_string(),
        ));
        *state.local_runtime_session.lock().expect("session") =
            Some(translator::runtime::LocalRuntimeSession {
                launch,
                compute_backend: ComputeBackendStatus::for_device(&ComputeDevice::Cpu),
            });
        let alive_before = owned_local_runtime_alive(&state).expect("liveness");

        let gave_up = restart_local_runtime_after_failure(&state, &data_dir).await;
        let old_process_exited = process_exited(&process);

        assert!(without_session
            .expect_err("no recorded launch")
            .contains("[K4_RUNTIME_STOPPED]"));
        assert!(while_busy
            .expect_err("single-flight refusal")
            .contains("[RUNTIME_RESTART_IN_PROGRESS]"));
        assert!(alive_before);
        let gave_up = gave_up.expect_err("missing runtime files cannot restart");
        assert!(gave_up.contains("after 2 attempts"), "{gave_up}");
        assert!(gave_up.contains("[K4_RUNTIME_STOPPED]"), "{gave_up}");
        assert!(old_process_exited);
        assert!(!owned_local_runtime_alive(&state).expect("liveness"));
        assert!(state.server_identity.lock().expect("identity").is_none());
        assert!(state.client.lock().expect("client").is_none());
        assert!(state
            .local_runtime_session
            .lock()
            .expect("session")
            .is_some());
        assert!(!RUNTIME_SETUP_ACTIVE.load(Ordering::SeqCst));
    }
}

fn app_resource_candidates(
    app: &tauri::AppHandle,
    relative_path: &str,
) -> Result<Vec<PathBuf>, String> {
    let resource_dir = app.path().resource_dir().map_err(|e| e.to_string())?;
    let current_dir = std::env::current_dir().ok();
    Ok(bundled_resource_candidates(
        &resource_dir,
        current_dir.as_deref(),
        relative_path,
    ))
}

/// Bundled `../` resources sit under `_up_` in an installed app's resource directory;
/// during development they are found beside an ancestor of the resource or working
/// directory.
fn bundled_resource_candidates(
    resource_dir: &Path,
    current_dir: Option<&Path>,
    relative_path: &str,
) -> Vec<PathBuf> {
    resource_dir
        .ancestors()
        .chain(current_dir.into_iter().flat_map(Path::ancestors))
        .flat_map(|base| {
            [
                base.join("_up_").join(relative_path),
                base.join(relative_path),
            ]
        })
        .collect()
}

#[tauri::command]
fn get_third_party_notices(app: tauri::AppHandle) -> Result<String, String> {
    read_third_party_notices(&app_resource_candidates(&app, THIRD_PARTY_NOTICES_PATH)?)
}

fn read_third_party_notices(candidates: &[PathBuf]) -> Result<String, String> {
    let path = candidates
        .iter()
        .find(|path| path.is_file())
        .ok_or_else(|| THIRD_PARTY_NOTICES_MISSING.to_string())?;
    fs::read_to_string(path)
        .map_err(|error| format!("The third-party license notices could not be read: {error}"))
}

#[tauri::command]
async fn select_game_executable(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(native_text(&app, NativeText::PickGameExecutableTitle))
        .add_filter(
            native_text(&app, NativeText::PickGameExecutableFilter),
            &["exe"],
        )
        .pick_file(move |file_path| {
            let _ = sender.send(file_path);
        });

    let selected = receiver
        .await
        .map_err(|_| "Game executable picker closed unexpectedly [DIALOG_FAILED]".to_string())?;
    selected.map(dialog_path_to_string).transpose()
}

#[tauri::command]
async fn select_game_directory(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(native_text(&app, NativeText::PickGameFolderTitle))
        .pick_folder(move |folder_path| {
            let _ = sender.send(folder_path);
        });

    let selected = receiver
        .await
        .map_err(|_| "Game folder picker closed unexpectedly [DIALOG_FAILED]".to_string())?;
    selected.map(dialog_path_to_string).transpose()
}

/// Runs a cover operation on a blocking thread: it reads image files and scans game folders.
async fn run_cover_task<T, F>(app: tauri::AppHandle, task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> Result<T, game_covers::CoverError> + Send + 'static,
{
    tokio::task::spawn_blocking(move || task(&app.state::<AppState>()))
        .await
        .map_err(|_| "Cover worker failed [COVER_WORKER_FAILED]".to_string())?
        .map_err(|error| {
            eprintln!("[Kotone][Covers] {error:?}");
            error.to_client_message()
        })
}

#[tauri::command]
async fn list_game_covers(app: tauri::AppHandle) -> Result<Vec<game_covers::GameCover>, String> {
    run_cover_task(app, |state| state.covers.list(&state.cache)).await
}

#[tauri::command]
async fn ensure_game_cover(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<game_covers::GameCover, String> {
    run_cover_task(app, move |state| {
        state.covers.ensure(&state.cache, &profile_id)
    })
    .await
}

#[tauri::command]
async fn choose_game_cover_file(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<Option<game_covers::GameCover>, String> {
    game_covers::validate_profile_id(&profile_id).map_err(|error| error.to_client_message())?;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(native_text(&app, NativeText::PickCoverImageTitle))
        .add_filter(
            native_text(&app, NativeText::PickCoverImageFilter),
            &game_covers::COVER_IMAGE_EXTENSIONS,
        )
        .pick_file(move |file_path| {
            let _ = sender.send(file_path);
        });
    let selected = receiver
        .await
        .map_err(|_| "Cover image picker closed unexpectedly [DIALOG_FAILED]".to_string())?;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let image_path = PathBuf::from(dialog_path_to_string(selected)?);
    run_cover_task(app, move |state| {
        state
            .covers
            .set_user_cover(&state.cache, &profile_id, &image_path)
    })
    .await
    .map(Some)
}

#[tauri::command]
async fn reset_game_cover(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<game_covers::GameCover, String> {
    run_cover_task(app, move |state| {
        state.covers.reset(&state.cache, &profile_id)
    })
    .await
}

fn dialog_path_to_string(file_path: tauri_plugin_dialog::FilePath) -> Result<String, String> {
    let path = file_path
        .into_path()
        .map_err(|_| "Selected path is not a local filesystem path [PATH_NOT_LOCAL]".to_string())?;
    path.into_os_string()
        .into_string()
        .map_err(|_| "Selected path is not valid Unicode [PATH_NON_UNICODE]".to_string())
}

fn rejected_game_analysis_message(
    run: &game_analysis::AnalysisRun,
    error_code: Option<&str>,
) -> String {
    match run.cancel_reason() {
        Some(game_analysis::AnalysisCancelReason::Superseded) => {
            eprintln!(
                "[Kotone][GameAnalysis] stale rejected analysis_id={} reason={}",
                run.analysis_id,
                game_analysis::AnalysisCancelReason::Superseded.as_log_value()
            );
            "Game analysis was canceled or superseded [ANALYSIS_STALE]".to_string()
        }
        Some(reason) => {
            eprintln!(
                "[Kotone][GameAnalysis] canceled analysis_id={} reason={} code={}",
                run.analysis_id,
                reason.as_log_value(),
                error_code.unwrap_or("ANALYSIS_CANCELED")
            );
            "Game analysis was canceled [ANALYSIS_CANCELED]".to_string()
        }
        None => {
            eprintln!(
                "[Kotone][GameAnalysis] stale rejected analysis_id={} reason=not_current",
                run.analysis_id
            );
            "Game analysis was canceled or superseded [ANALYSIS_STALE]".to_string()
        }
    }
}

fn cancel_active_game_analysis_for_cleanup(state: &AppState) {
    let canceled_id = state
        .game_analysis
        .lock()
        .ok()
        .and_then(|mut control| control.cancel_active_for_cleanup());
    if let Some(analysis_id) = canceled_id {
        eprintln!(
            "[Kotone][GameAnalysis] close/unload cleanup analysis_id={}",
            analysis_id
        );
    }
}

#[tauri::command]
async fn analyze_game_path(
    state: tauri::State<'_, AppState>,
    analysis_id: String,
    path: String,
) -> Result<game_analysis::GameAnalysisReport, String> {
    if analysis_id.trim().is_empty() {
        return Err("Analysis ID is required [ANALYSIS_ID_EMPTY]".to_string());
    }
    if path.trim().is_empty() {
        return Err("Path is required [PATH_EMPTY]".to_string());
    }

    let run = {
        let mut control = state
            .game_analysis
            .lock()
            .map_err(|_| "Game analysis state is unavailable [ANALYSIS_STATE_LOCK]".to_string())?;
        control.start(analysis_id.trim().to_string())
    };

    eprintln!(
        "[Kotone][GameAnalysis] analysis start analysis_id={}",
        run.analysis_id
    );

    let input_path = PathBuf::from(path);
    let task_run = run.clone();
    let task_cancel = run.cancel_flag.clone();
    let task = tokio::task::spawn_blocking(move || {
        game_analysis::analyze_game_path(&input_path, &task_run.analysis_id, task_cancel.as_ref())
    });

    let joined = match tokio::time::timeout(
        Duration::from_secs(game_analysis::ANALYSIS_TIMEOUT_SECS),
        task,
    )
    .await
    {
        Ok(joined) => joined,
        Err(_) => {
            run.cancel_with_reason(game_analysis::AnalysisCancelReason::Timeout);
            if let Ok(mut control) = state.game_analysis.lock() {
                control.finish(&run);
            }
            eprintln!(
                "[Kotone][GameAnalysis] timeout analysis_id={}",
                run.analysis_id
            );
            return Err("Game analysis timed out [ANALYSIS_TIMEOUT]".to_string());
        }
    };

    let is_current = {
        let mut control = state
            .game_analysis
            .lock()
            .map_err(|_| "Game analysis state is unavailable [ANALYSIS_STATE_LOCK]".to_string())?;
        let is_current = control.is_current(&run);
        if is_current {
            control.finish(&run);
        }
        is_current
    };

    match joined {
        Ok(Ok(report)) => {
            if is_current {
                eprintln!(
                    "[Kotone][GameAnalysis] analysis complete analysis_id={} duration_ms={}",
                    report.analysis_id, report.duration_ms
                );
                Ok(report)
            } else {
                Err(rejected_game_analysis_message(&run, None))
            }
        }
        Ok(Err(err)) => {
            if !is_current {
                return Err(rejected_game_analysis_message(&run, Some(err.code)));
            }
            if err.code == "ANALYSIS_CANCELED" {
                eprintln!(
                    "[Kotone][GameAnalysis] canceled analysis_id={} reason=flagged code={}",
                    run.analysis_id, err.code
                );
                return Err(err.to_client_message());
            }
            eprintln!(
                "[Kotone][GameAnalysis] error analysis_id={} code={}",
                run.analysis_id, err.code
            );
            Err(err.to_client_message())
        }
        Err(_) => {
            eprintln!(
                "[Kotone][GameAnalysis] worker_failed analysis_id={}",
                run.analysis_id
            );
            Err("Game analysis worker failed [ANALYSIS_WORKER_FAILED]".to_string())
        }
    }
}

#[tauri::command]
fn cancel_game_analysis(
    state: tauri::State<'_, AppState>,
    analysis_id: String,
) -> Result<bool, String> {
    let trimmed_id = analysis_id.trim().to_string();
    eprintln!(
        "[Kotone][GameAnalysis] cancel requested analysis_id={}",
        trimmed_id
    );
    let canceled = {
        let mut control = state
            .game_analysis
            .lock()
            .map_err(|_| "Game analysis state is unavailable [ANALYSIS_STATE_LOCK]".to_string())?;
        control.cancel(&trimmed_id)
    };

    Ok(canceled)
}
fn profile_error(err: profiles::ProfileError) -> String {
    err.to_client_message()
}

fn translation_job_error(err: translation_job::TranslationJobError) -> String {
    err.to_client_message()
}

struct ProfileOperationGuard {
    locks: Arc<Mutex<HashSet<String>>>,
    profile_id: String,
}

impl ProfileOperationGuard {
    fn acquire(locks: Arc<Mutex<HashSet<String>>>, profile_id: &str) -> Result<Self, String> {
        let trimmed = profile_id.trim();
        if trimmed.is_empty() {
            return Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string());
        }
        {
            let mut active = locks
                .lock()
                .map_err(|_| "Profile operation guard is unavailable [PROFILE_LOCK]".to_string())?;
            if !active.insert(trimmed.to_string()) {
                return Err(
                    "A profile operation is already running for this profile [PROFILE_BUSY]"
                        .to_string(),
                );
            }
        }
        Ok(Self {
            locks,
            profile_id: trimmed.to_string(),
        })
    }
}

impl Drop for ProfileOperationGuard {
    fn drop(&mut self) {
        if let Ok(mut active) = self.locks.lock() {
            active.remove(&self.profile_id);
        }
    }
}

fn profile_operation_id(command_name: &str) -> String {
    format!(
        "profile-op-{}-{}",
        command_name.replace('_', "-"),
        next_generation_id()
    )
}

fn result_status<T>(result: &Result<T, String>) -> &'static str {
    if result.is_ok() {
        "ok"
    } else {
        "error"
    }
}

fn result_has_error<T>(result: &Result<T, String>, needle: &str) -> bool {
    matches!(result, Err(error) if error.contains(needle))
}

struct ProfileOperationLog<'a> {
    operation_id: &'a str,
    command_name: &'a str,
    status: &'a str,
    profile_id: Option<&'a str>,
    analysis_id: Option<&'a str>,
    revision: Option<u64>,
    started_at: Instant,
    stale: bool,
    cancelled: bool,
}

fn log_profile_operation(log: ProfileOperationLog<'_>) {
    eprintln!(
        "[Kotone][GameProfile] operation_id={} command={} status={} profile_id={} analysis_id={} revision={} duration_ms={} stale={} cancelled={}",
        log.operation_id,
        log.command_name,
        log.status,
        log.profile_id.unwrap_or("none"),
        log.analysis_id.unwrap_or("none"),
        log.revision
            .map(|value| value.to_string())
            .unwrap_or_else(|| "none".to_string()),
        log.started_at.elapsed().as_millis(),
        log.stale,
        log.cancelled
    );
}

/// List all known game profiles from the existing SQLite database.
#[tauri::command]
fn list_game_profiles(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<profiles::GameProfile>, String> {
    let operation_id = profile_operation_id("list_game_profiles");
    let started_at = Instant::now();
    let result = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache.list_game_profiles().map_err(profile_error)
    };
    log_profile_operation(ProfileOperationLog {
        operation_id: &operation_id,
        command_name: "list_game_profiles",
        status: result_status(&result),
        profile_id: None,
        analysis_id: None,
        revision: None,
        started_at,
        stale: result_has_error(&result, "[PROFILE_STALE]"),
        cancelled: result_has_error(&result, "CANCELED"),
    });
    result
}

#[derive(Debug, Clone, serde::Serialize)]
struct GameProfilePatchMarkerStatus {
    profile_id: String,
    marker_path: PathBuf,
    state: String,
    blockers: Vec<translation_job::TranslationJobBlocker>,
    marker: Option<translation_job::TranslationJobStaticPatchGameMarker>,
}

/// What the game folder itself says about the patch its marker records. The saved profile does
/// not matter: the game may have been moved, renamed or added again since.
fn patch_marker_state(
    game_root: &Path,
    marker: &translation_job::TranslationJobStaticPatchGameMarker,
) -> Result<
    (&'static str, Vec<translation_job::TranslationJobBlocker>),
    translation_job::TranslationJobError,
> {
    use translation_job::{
        static_patch_blocker, TranslationJobStaticPatchOperationStatus as Status,
    };

    if marker.operation_status == Status::Removed {
        return Ok(("removed", Vec::new()));
    }
    if !translation_job::static_patch_marker_files_remain(game_root, marker)? {
        return Ok((
            "removed",
            vec![static_patch_blocker(
                "patched_files_replaced",
                "No translated file is in the game folder any more; the game was updated or reinstalled.",
            )],
        ));
    }
    match marker.operation_status {
        Status::Applied | Status::Verified => {
            let blockers =
                translation_job::static_patch_game_marker_file_blockers(game_root, marker)?;
            let state = if blockers.is_empty() {
                "current"
            } else {
                "stale"
            };
            Ok((state, blockers))
        }
        Status::Blocked => Ok((
            "stale",
            vec![static_patch_blocker(
                "marker_last_verify_blocked",
                "The last verify of the game-folder Kotone patch was blocked.",
            )],
        )),
        Status::Ready | Status::Removed => Ok((
            "stale",
            vec![static_patch_blocker(
                "marker_status_unexpected",
                "The game-folder Kotone marker records an unexpected operation status.",
            )],
        )),
    }
}

fn patch_marker_status_for_game_root(
    profile_id: String,
    game_root: &Path,
) -> Result<GameProfilePatchMarkerStatus, String> {
    let marker_path = translation_job::static_patch_game_marker_path(game_root);
    let (state, blockers, marker) = match translation_job::read_static_patch_game_marker(game_root)
    {
        Ok(None) => ("missing", Vec::new(), None),
        Ok(Some(marker)) => {
            let (state, blockers) =
                patch_marker_state(game_root, &marker).map_err(translation_job_error)?;
            (state, blockers, Some(marker))
        }
        Err(translation_job::TranslationJobError::InvalidInput) => (
            "invalid",
            vec![translation_job::static_patch_blocker(
                "game_marker_ownership_invalid",
                "The game-folder marker has a foreign owner or an unsupported version.",
            )],
            None,
        ),
        Err(translation_job::TranslationJobError::Serialization(message)) => (
            "invalid",
            vec![translation_job::static_patch_blocker(
                "game_marker_corrupt",
                &format!("The game-folder Kotone marker could not be parsed: {message}"),
            )],
            None,
        ),
        Err(err) => return Err(translation_job_error(err)),
    };
    Ok(GameProfilePatchMarkerStatus {
        profile_id,
        marker_path,
        state: state.to_string(),
        blockers,
        marker,
    })
}

#[tauri::command]
async fn get_game_profile_patch_marker_status(
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Result<GameProfilePatchMarkerStatus, String> {
    let trimmed_profile_id = profile_id.trim().to_string();
    if trimmed_profile_id.is_empty() {
        return Err("Profile id is required [PROFILE_ID_REQUIRED]".to_string());
    }
    let profile = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache
            .get_game_profile(&trimmed_profile_id)
            .map_err(profile_error)?
            .ok_or_else(|| "Saved game profile was not found [PROFILE_NOT_FOUND]".to_string())?
    };
    tokio::task::spawn_blocking(move || {
        patch_marker_status_for_game_root(
            trimmed_profile_id,
            Path::new(&profile.canonical_installation_path),
        )
    })
    .await
    .map_err(|_| "Patch marker status worker failed [PATCH_MARKER_STATUS_WORKER]".to_string())?
}

#[cfg(test)]
mod patch_marker_status_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};

    static MARKER_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    const PATCHED_RELATIVE_PATH: &str = "game/tl/th/kotone_static_patch_test.rpy";
    const PATCHED_CONTENT: &str = "translate th strings:\n";

    fn temp_root(name: &str) -> PathBuf {
        let id = MARKER_TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "kotone_patch_marker_status_{}_{}_{}",
            std::process::id(),
            id,
            name
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    fn write_file(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().expect("file parent")).expect("create parent");
        fs::write(path, content).expect("write fixture file");
    }

    fn marker_fixture(
        game_root: &Path,
        operation_status: translation_job::TranslationJobStaticPatchOperationStatus,
    ) -> translation_job::TranslationJobStaticPatchGameMarker {
        let mut hasher = Sha256::new();
        hasher.update(PATCHED_CONTENT.as_bytes());
        translation_job::TranslationJobStaticPatchGameMarker {
            ownership_marker: "kotone_static_patch_game_marker".to_string(),
            ownership_version: "k4-static-patch-marker-v1".to_string(),
            kotone_version: "test".to_string(),
            profile_id: "saved-profile".to_string(),
            job_id: "job-test".to_string(),
            target_language: "th".to_string(),
            operation_status,
            artifact_id: "artifact-test".to_string(),
            readiness_report_fingerprint: "report-test".to_string(),
            source_fingerprints: Vec::new(),
            game_root: game_root.to_path_buf(),
            executable_path: Some(game_root.join("Game.exe")),
            executable_sha256: Some("profile-sha256".to_string()),
            manifest_sha256: "manifest-sha256".to_string(),
            generated_file_count: 1,
            generated_files: vec![translation_job::TranslationJobGeneratedArtifactFile {
                relative_path: PATCHED_RELATIVE_PATH.to_string(),
                sha256: format!("{:x}", hasher.finalize()),
                byte_len: PATCHED_CONTENT.len() as u64,
                kotone_owned: true,
            }],
            backup_paths: Vec::new(),
            updated_at_unix_secs: 0,
        }
    }

    fn write_marker(
        game_root: &Path,
        marker: &translation_job::TranslationJobStaticPatchGameMarker,
    ) {
        write_file(
            &translation_job::static_patch_game_marker_path(game_root),
            &format!(
                "{}\n",
                serde_json::to_string_pretty(marker).expect("serialize marker")
            ),
        );
    }

    fn marker_status(game_root: &Path) -> GameProfilePatchMarkerStatus {
        patch_marker_status_for_game_root("saved-profile".to_string(), game_root)
            .expect("read patch marker status")
    }

    fn has_blocker(status: &GameProfilePatchMarkerStatus, code: &str) -> bool {
        status.blockers.iter().any(|blocker| blocker.code == code)
    }

    #[test]
    fn a_moved_or_updated_game_whose_patched_files_match_still_holds_its_translation() {
        let root = temp_root("moved_game");
        write_file(&root.join(PATCHED_RELATIVE_PATH), PATCHED_CONTENT);
        let mut marker = marker_fixture(
            &root,
            translation_job::TranslationJobStaticPatchOperationStatus::Verified,
        );
        marker.profile_id = "profile-of-the-old-folder".to_string();
        marker.game_root = PathBuf::from(r"C:\Games\OldFolder");
        marker.executable_path = Some(PathBuf::from(r"C:\Games\OldFolder\Game.exe"));
        marker.executable_sha256 = Some("before-the-update".to_string());
        write_marker(&root, &marker);

        let status = marker_status(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(status.state, "current", "{status:#?}");
        assert!(status.blockers.is_empty(), "{status:#?}");
    }

    #[test]
    fn a_game_whose_patched_files_were_all_replaced_holds_no_translation() {
        let root = temp_root("reinstalled_game");
        let original = "{\"events\":[\"original\"]}";
        let mut hasher = Sha256::new();
        hasher.update(original.as_bytes());
        let mut marker = marker_fixture(
            &root,
            translation_job::TranslationJobStaticPatchOperationStatus::Verified,
        );
        marker.generated_files[0].relative_path = "www/data/Map001.json".to_string();
        marker.source_fingerprints = vec![translation_job::TranslationJobSourceFingerprint {
            relative_path: "www/data/Map001.json".to_string(),
            sha256: format!("{:x}", hasher.finalize()),
            byte_len: original.len() as u64,
        }];
        write_marker(&root, &marker);

        let mut states = Vec::new();
        for content in [original, "{\"events\":[\"a newer version\"]}"] {
            write_file(&root.join("www/data/Map001.json"), content);
            let status = marker_status(&root);
            states.push((
                status.state.clone(),
                has_blocker(&status, "patched_files_replaced"),
                ensure_no_applied_k4_patch(&root).is_ok(),
            ));
        }
        write_file(&root.join("www/data/Map001.json"), PATCHED_CONTENT);
        let patched = (
            marker_status(&root).state,
            ensure_no_applied_k4_patch(&root).is_ok(),
        );
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            states,
            [
                ("removed".to_string(), true, true),
                ("removed".to_string(), true, true)
            ],
            "a reinstalled or updated game can be translated again"
        );
        assert_eq!(patched, ("current".to_string(), false));
    }

    #[test]
    fn patch_marker_status_is_current_when_patched_files_match() {
        let root = temp_root("current");
        write_file(&root.join(PATCHED_RELATIVE_PATH), PATCHED_CONTENT);
        write_marker(
            &root,
            &marker_fixture(
                &root,
                translation_job::TranslationJobStaticPatchOperationStatus::Verified,
            ),
        );

        let status = marker_status(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(status.state, "current", "{status:#?}");
        assert!(status.blockers.is_empty(), "{status:#?}");
        assert!(status.marker.is_some());
    }

    #[test]
    fn patch_marker_status_is_stale_when_a_patched_file_changed() {
        let root = temp_root("changed_file");
        write_file(
            &root.join(PATCHED_RELATIVE_PATH),
            "altered patched content\n",
        );
        write_marker(
            &root,
            &marker_fixture(
                &root,
                translation_job::TranslationJobStaticPatchOperationStatus::Applied,
            ),
        );

        let status = marker_status(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(status.state, "stale", "{status:#?}");
        assert!(has_blocker(&status, "patched_file_changed"), "{status:#?}");
    }

    #[test]
    fn patch_marker_status_is_stale_after_a_blocked_verify() {
        let root = temp_root("blocked");
        write_file(&root.join(PATCHED_RELATIVE_PATH), PATCHED_CONTENT);
        write_marker(
            &root,
            &marker_fixture(
                &root,
                translation_job::TranslationJobStaticPatchOperationStatus::Blocked,
            ),
        );

        let status = marker_status(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(status.state, "stale", "{status:#?}");
        assert!(
            has_blocker(&status, "marker_last_verify_blocked"),
            "{status:#?}"
        );
    }

    #[test]
    fn patch_marker_status_is_invalid_for_a_foreign_marker() {
        let root = temp_root("foreign");
        let mut marker = marker_fixture(
            &root,
            translation_job::TranslationJobStaticPatchOperationStatus::Verified,
        );
        marker.ownership_marker = "foreign_marker".to_string();
        write_marker(&root, &marker);

        let status = marker_status(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(status.state, "invalid", "{status:#?}");
        assert!(status.marker.is_none());
        assert!(
            has_blocker(&status, "game_marker_ownership_invalid"),
            "{status:#?}"
        );
    }
}

fn launchable_game_executable(profile: &profiles::GameProfile) -> Result<PathBuf, String> {
    let executable = profile
        .canonical_executable_path
        .as_deref()
        .ok_or_else(|| {
            "Saved game profile has no executable path [GAME_EXECUTABLE_MISSING]".to_string()
        })?;
    let executable_path = Path::new(executable);
    if executable_path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| !value.eq_ignore_ascii_case("exe"))
        .unwrap_or(true)
    {
        return Err(
            "Saved game executable must be a Windows .exe [GAME_EXECUTABLE_UNSUPPORTED]"
                .to_string(),
        );
    }

    let installation_root = Path::new(&profile.canonical_installation_path)
        .canonicalize()
        .map_err(|error| {
            format!("Game installation path is unavailable: {error} [GAME_ROOT_UNAVAILABLE]")
        })?;
    let executable_path = executable_path.canonicalize().map_err(|error| {
        format!("Game executable is unavailable: {error} [GAME_EXECUTABLE_UNAVAILABLE]")
    })?;
    if !executable_path.starts_with(&installation_root) {
        return Err(
            "Saved game executable is outside the installation root [GAME_EXECUTABLE_OUTSIDE_ROOT]"
                .to_string(),
        );
    }
    let metadata = fs::metadata(&executable_path).map_err(|error| {
        format!("Game executable metadata is unavailable: {error} [GAME_EXECUTABLE_METADATA]")
    })?;
    if !metadata.is_file() {
        return Err("Saved game executable is not a file [GAME_EXECUTABLE_NOT_FILE]".to_string());
    }
    Ok(executable_path)
}

#[tauri::command]
async fn launch_game_profile(
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Result<(), String> {
    let trimmed_profile_id = profile_id.trim().to_string();
    if trimmed_profile_id.is_empty() {
        return Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string());
    }
    let profile = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache
            .get_game_profile(&trimmed_profile_id)
            .map_err(profile_error)?
            .ok_or_else(|| profile_error(profiles::ProfileError::NotFound))?
    };
    let executable_path = launchable_game_executable(&profile)?;
    // The game needs the graphics card more than an AI nobody is translating with.
    stop_unused_local_ai(&state);
    let mut command = std::process::Command::new(&executable_path);
    if let Some(parent) = executable_path.parent() {
        command.current_dir(parent);
    }
    command.spawn().map_err(|error| {
        format!("Failed to launch saved game executable: {error} [GAME_LAUNCH_FAILED]")
    })?;
    Ok(())
}

#[tauri::command]
fn list_character_metadata(
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Result<Vec<translator::cache::CharacterMetadata>, String> {
    let trimmed_profile_id = profile_id.trim().to_string();
    if trimmed_profile_id.is_empty() {
        return Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string());
    }
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    cache
        .list_character_metadata(&trimmed_profile_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn upsert_character_metadata(
    state: tauri::State<'_, AppState>,
    metadata: translator::cache::CharacterMetadataUpsert,
) -> Result<Vec<translator::cache::CharacterMetadata>, String> {
    let profile_id = metadata.profile_id.trim().to_string();
    let speaker_name = metadata.speaker_name.trim().to_string();
    if profile_id.is_empty() {
        return Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string());
    }
    if speaker_name.is_empty() {
        return Err("Speaker name is required [CHARACTER_SPEAKER_EMPTY]".to_string());
    }
    let metadata = translator::cache::CharacterMetadataUpsert {
        profile_id: profile_id.clone(),
        speaker_name,
        display_name_th: metadata.display_name_th,
        gender: metadata.gender,
        honorific_usage: metadata.honorific_usage,
        first_seen_source: metadata.first_seen_source,
        first_seen_line: metadata.first_seen_line,
        bio_th: metadata.bio_th,
        personality_th: metadata.personality_th,
        analysis_confidence: metadata.analysis_confidence,
        analysis_source: metadata.analysis_source,
        evidence_count: metadata.evidence_count,
        extract_source: metadata.extract_source,
        user_verified: metadata.user_verified,
    };
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    cache
        .upsert_character_metadata(metadata)
        .map_err(|e| e.to_string())?;
    cache
        .list_character_metadata(&profile_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn refresh_character_metadata_from_profile(
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Result<Vec<translator::cache::CharacterMetadata>, String> {
    refresh_character_metadata_for_state(&state, &profile_id).await
}

/// Proposes character metadata from the game's current files. Only a run that stored its
/// proposals records the analysis as finished; any failure records nothing.
async fn refresh_character_metadata_for_state(
    state: &AppState,
    profile_id: &str,
) -> Result<Vec<translator::cache::CharacterMetadata>, String> {
    let trimmed_profile_id = profile_id.trim().to_string();
    if trimmed_profile_id.is_empty() {
        return Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string());
    }

    let profile = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        let Some(profile) = cache
            .get_game_profile(&trimmed_profile_id)
            .map_err(profile_error)?
        else {
            return Err(profile_error(profiles::ProfileError::NotFound));
        };
        profile
    };
    let profile_id_for_cache = profile.profile_id.clone();
    // A translated game's files name its characters in Thai, which would be read as new ones.
    ensure_no_applied_k4_patch(Path::new(&profile.canonical_installation_path))?;

    let draft = tokio::task::spawn_blocking(move || {
        let report = source_capability::scan_source_capability(&profile)
            .map_err(|err| err.to_client_message())?;
        translation_project::draft_translation_project(&report)
            .map_err(|err| err.to_client_message())
    })
    .await
    .map_err(|_| "Character metadata scan worker failed [CHARACTER_SCAN_WORKER]".to_string())??;

    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    let rows = cache
        .propose_character_metadata_from_units(&profile_id_for_cache, &draft.units)
        .map_err(|e| e.to_string())?;
    cache
        .record_character_analysis(&profile_id_for_cache)
        .map_err(|error| {
            format!("The character analysis finished but could not be saved: {error} [CHARACTER_ANALYSIS_NOT_RECORDED]")
        })?;
    Ok(rows)
}

fn required_profile_id(profile_id: &str) -> Result<String, String> {
    let trimmed = profile_id.trim();
    if trimmed.is_empty() {
        Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

fn game_setup_facts_for_state(
    state: &AppState,
    profile_id: &str,
) -> Result<translator::cache::GameSetupFacts, String> {
    let profile_id = required_profile_id(profile_id)?;
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    cache
        .get_game_profile(&profile_id)
        .map_err(profile_error)?
        .ok_or_else(|| profile_error(profiles::ProfileError::NotFound))?;
    cache.get_game_setup_facts(&profile_id).map_err(|error| {
        format!("Game setup facts could not be read: {error} [GAME_SETUP_DB_ERROR]")
    })
}

/// The setup steps a game has finished: character analysis and character review.
#[tauri::command]
fn get_game_setup_facts(
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Result<translator::cache::GameSetupFacts, String> {
    game_setup_facts_for_state(&state, &profile_id)
}

fn finish_character_review_for_state(
    state: &AppState,
    profile_id: &str,
    review: &str,
) -> Result<translator::cache::GameSetupFacts, String> {
    let profile_id = required_profile_id(profile_id)?;
    let review = translator::cache::CharacterReview::parse(review.trim()).ok_or_else(|| {
        "Character review must be reviewed or skipped [CHARACTER_REVIEW_INVALID]".to_string()
    })?;
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    let stored = cache
        .finish_character_review(&profile_id, review)
        .map_err(|error| {
            format!("The character review could not be saved: {error} [GAME_SETUP_DB_ERROR]")
        })?;
    if !stored {
        return Err(profile_error(profiles::ProfileError::NotFound));
    }
    cache.get_game_setup_facts(&profile_id).map_err(|error| {
        format!("Game setup facts could not be read: {error} [GAME_SETUP_DB_ERROR]")
    })
}

/// Records that the user finished the character review, by reviewing or by skipping it.
#[tauri::command]
fn finish_character_review(
    state: tauri::State<'_, AppState>,
    profile_id: String,
    review: String,
) -> Result<translator::cache::GameSetupFacts, String> {
    finish_character_review_for_state(&state, &profile_id, &review)
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4StaticPipelineStatus {
    overall_status: &'static str,
    backend_status: &'static str,
    real_ai_model_runtime: &'static str,
    real_game_e2e: &'static str,
    real_game_write: &'static str,
    model_runtime_gate: K4ModelRuntimeGateStatus,
    stages: Vec<K4StaticPipelineStageStatus>,
    operations: Vec<K4StaticPatchOperationStatus>,
    blockers: Vec<K4StaticPipelineBlocker>,
    /// The AI chosen for whole games; None outside the running app.
    #[serde(skip_serializing_if = "Option::is_none")]
    translation_engine: Option<TranslationEngineStatus>,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4ModelRuntimeGateStatus {
    status: &'static str,
    target_language: String,
    active_model: translator::model_catalog::ActiveModelSelection,
    runtime_status: translator::model_catalog::ModelRuntimeStatus,
    generation_admission: translator::model_catalog::GenerationAdmissionStatus,
    supported_target_languages: Vec<String>,
    context_window_tokens: u32,
    min_recommended_context_for_vn: u32,
    limitations: Vec<translator::model_catalog::ModelLimitation>,
    reasons: Vec<K4ModelRuntimeGateReason>,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4ModelRuntimeGateReason {
    code: &'static str,
    severity: &'static str,
    message: String,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4StaticPipelineStageStatus {
    id: &'static str,
    label: &'static str,
    status: &'static str,
    evidence: &'static str,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4StaticPatchOperationStatus {
    operation: &'static str,
    label: &'static str,
    backend_status: &'static str,
    available_for_real_game: bool,
    ui_action: &'static str,
    blocker_code: &'static str,
    command_name: &'static str,
    command_available: bool,
    requires_confirmation: bool,
    disabled_reason: Option<&'static str>,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4StaticPatchGenerationResult {
    job: translation_job::TranslationJob,
    provider_identity: String,
    model_identity: String,
    requested_unit_count: usize,
    accepted_unit_count: usize,
    unit_results: Vec<translation_job::TranslationJobUnitTranslationResult>,
    build_result: translation_job::TranslationJobStaticArtifactBuildResult,
    model_runtime_gate: K4ModelRuntimeGateStatus,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4GenerationProgressEvent {
    /// The registered run that emitted the event; 0 before the run is registered.
    #[serde(skip)]
    run_id: u64,
    profile_id: String,
    job_id: String,
    target_language: String,
    provider_identity: String,
    model_identity: String,
    requested_unit_count: usize,
    completed_unit_count: usize,
    accepted_unit_count: usize,
    failed_unit_count: usize,
    review_unit_count: usize,
    current_unit_id: Option<String>,
    status: &'static str,
    checkpoint: &'static str,
    last_error: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
struct TranslationJobProgressSummary {
    job_id: String,
    total_unit_count: usize,
    /// Lines with any saved result. Once every line was tried, the patch can be installed even
    /// when some lines kept failing their check.
    attempted_unit_count: usize,
    completed_unit_count: usize,
    accepted_unit_count: usize,
    failed_unit_count: usize,
    review_unit_count: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4GenerationControlResult {
    job_id: String,
    action: String,
    was_active: bool,
    status: &'static str,
    message: String,
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4StaticPipelineBlocker {
    code: &'static str,
    message: &'static str,
}

#[cfg(test)]
fn k4_static_pipeline_status() -> K4StaticPipelineStatus {
    let catalog = translator::model_catalog::list_model_catalog(Path::new("missing"));
    let runtime_status = default_k4_model_runtime_status();
    let generation_admission =
        translator::model_catalog::generation_admission_status(&runtime_status);
    let gate = k4_model_runtime_gate_status(
        &catalog,
        &runtime_status,
        &generation_admission,
        K4_STATIC_TARGET_LANGUAGE,
    );

    k4_static_pipeline_status_from_gate(gate)
}

fn k4_static_pipeline_status_from_gate(
    model_runtime_gate: K4ModelRuntimeGateStatus,
) -> K4StaticPipelineStatus {
    let real_ai_model_runtime = match model_runtime_gate.status {
        "model_ready" => "model_ready",
        "model_ready_with_warnings" => "model_ready_with_warnings",
        _ => "not_proven",
    };
    let mut blockers = Vec::new();
    if model_runtime_gate.status == "blocked" {
        blockers.push(K4StaticPipelineBlocker {
            code: "real_model_runtime_not_proven",
            message: "No real AI/model runtime was used or proven for K4 translation.",
        });
    }
    blockers.push(K4StaticPipelineBlocker {
        code: "real_game_e2e_not_proven",
        message: "No real game end-to-end static patch workflow was run in this status snapshot.",
    });

    K4StaticPipelineStatus {
        overall_status: if model_runtime_gate.status == "blocked" {
            "blocked_model_runtime"
        } else {
            "ready_for_runtime_e2e"
        },
        backend_status: "backend_tested",
        real_ai_model_runtime,
        real_game_e2e: "not_run_in_status_snapshot",
        real_game_write: "guarded_operations_available",
        model_runtime_gate,
        stages: vec![
            K4StaticPipelineStageStatus {
                id: "source_readiness_gate",
                label: "Source and readiness gate",
                status: "backend_tested",
                evidence: "Blocks source/readiness drift and non-ReadyForTranslation jobs before provider, repair, artifact, or patch-operation work.",
            },
            K4StaticPipelineStageStatus {
                id: "translation_job_orchestration",
                label: "Translation job orchestration",
                status: "backend_tested",
                evidence: "Fake-provider backend tests cover accepted, rejected, stale, and provider-failed unit flows.",
            },
            K4StaticPipelineStageStatus {
                id: "token_validation",
                label: "Token validation",
                status: "backend_tested",
                evidence: "Accepted text must pass frozen-token validation before orchestration can mark it accepted.",
            },
            K4StaticPipelineStageStatus {
                id: "repair_loop",
                label: "Bounded repair loop",
                status: "backend_tested",
                evidence: "Repair runs only after validation rejection, is bounded to one attempt, and repaired text must validate before acceptance.",
            },
            K4StaticPipelineStageStatus {
                id: "static_artifact_builder",
                label: "Static artifact builder",
                status: "backend_tested",
                evidence: "Builder writes staging artifacts only from accepted token-valid unit results, including bounded accepted subsets, and rejects stale or invalid inputs.",
            },
            K4StaticPipelineStageStatus {
                id: "patch_operations",
                label: "Patch operation backend",
                status: "backend_tested_guarded",
                evidence: "Dry-run, apply, verify, and remove are exposed as guarded commands; real game status still requires an explicit E2E run.",
            },
        ],
        operations: vec![
            K4StaticPatchOperationStatus {
                operation: "build",
                label: "Build",
                backend_status: "backend_tested_guarded",
                available_for_real_game: true,
                ui_action: "guarded_command",
                blocker_code: "requires_active_profile_and_model_runtime",
                command_name: "generate_k4_static_patch_artifact",
                command_available: true,
                requires_confirmation: false,
                disabled_reason: None,
            },
            K4StaticPatchOperationStatus {
                operation: "dry_run",
                label: "Dry-run",
                backend_status: "backend_tested_guarded",
                available_for_real_game: true,
                ui_action: "guarded_command",
                blocker_code: "requires_staged_artifact",
                command_name: "run_static_patch_operation",
                command_available: true,
                requires_confirmation: false,
                disabled_reason: None,
            },
            K4StaticPatchOperationStatus {
                operation: "apply",
                label: "Apply",
                backend_status: "backend_tested_guarded",
                available_for_real_game: true,
                ui_action: "guarded_command",
                blocker_code: "requires_successful_dry_run",
                command_name: "run_static_patch_operation",
                command_available: true,
                requires_confirmation: true,
                disabled_reason: None,
            },
            K4StaticPatchOperationStatus {
                operation: "verify",
                label: "Verify",
                backend_status: "backend_tested_guarded",
                available_for_real_game: true,
                ui_action: "guarded_command",
                blocker_code: "requires_applied_patch",
                command_name: "run_static_patch_operation",
                command_available: true,
                requires_confirmation: false,
                disabled_reason: None,
            },
            K4StaticPatchOperationStatus {
                operation: "remove",
                label: "Remove",
                backend_status: "backend_tested_guarded",
                available_for_real_game: true,
                ui_action: "guarded_command",
                blocker_code: "requires_applied_or_verified_patch",
                command_name: "run_static_patch_operation",
                command_available: true,
                requires_confirmation: true,
                disabled_reason: None,
            },
        ],
        blockers,
        translation_engine: None,
    }
}

#[cfg(test)]
fn default_k4_model_runtime_status() -> translator::model_catalog::ModelRuntimeStatus {
    translator::model_catalog::ModelRuntimeStatus {
        active_model: translator::model_catalog::ActiveModelSelection {
            model_id: translator::runtime::DEFAULT_MODEL_ID.to_string(),
            display_name: translator::runtime::DEFAULT_MODEL_DISPLAY_NAME.to_string(),
            provider_id: "local-llama-cpp".to_string(),
            provider_kind: translator::model_catalog::ProviderKind::LocalLlamaCpp,
            source: translator::model_catalog::ActiveModelSelectionSource::Default,
            fallback_reason: None,
        },
        provider_id: "local-llama-cpp".to_string(),
        provider_kind: translator::model_catalog::ProviderKind::LocalLlamaCpp,
        installed_state: translator::model_catalog::ModelRuntimeInstalledState::NotInstalled,
        active_state: translator::model_catalog::ModelRuntimeActiveState::Active,
        loaded_state: translator::model_catalog::ModelRuntimeLoadedState::NotLoaded,
        running_state: translator::model_catalog::ModelRuntimeRunningState::NotRunning,
        health_state: translator::model_catalog::ModelRuntimeHealthState::Unknown,
        provider_state: translator::model_catalog::ModelRuntimeProviderState::ProviderNotReady,
        status_detail: "No local runtime snapshot was available for the static status fallback."
            .to_string(),
        diagnostics: translator::model_catalog::ModelRuntimeDiagnostics {
            installation_state: translator::model_catalog::ModelInstallationState::NotInstalled,
            active_model_verified_for_provider: true,
            owned_server_running: false,
            owned_server_identity_present: false,
            owned_server_model_matches_active: false,
            health_probe_attempted: false,
        },
        compute_backend: None,
    }
}

fn k4_model_runtime_gate_status(
    catalog: &[translator::model_catalog::ModelDescriptor],
    runtime_status: &translator::model_catalog::ModelRuntimeStatus,
    generation_admission: &translator::model_catalog::GenerationAdmissionStatus,
    target_language: &str,
) -> K4ModelRuntimeGateStatus {
    let descriptor = catalog
        .iter()
        .find(|model| model.model_id == runtime_status.active_model.model_id);
    let mut reasons = Vec::new();

    if descriptor.is_none() {
        reasons.push(K4ModelRuntimeGateReason {
            code: "active_model_descriptor_missing",
            severity: "blocking",
            message: format!(
                "Active model '{}' is not present in the K3 catalog.",
                runtime_status.active_model.model_id
            ),
        });
    }

    let supported_target_languages = descriptor
        .map(|model| model.supported_target_languages.clone())
        .unwrap_or_default();
    let context_window_tokens = descriptor
        .map(|model| model.context_window_tokens)
        .unwrap_or_default();
    let min_recommended_context_for_vn = descriptor
        .map(|model| model.min_recommended_context_for_vn)
        .unwrap_or(translator::runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN);
    let limitations = descriptor
        .map(|model| model.known_limitations.clone())
        .unwrap_or_default();

    if descriptor.is_some()
        && !supported_target_languages
            .iter()
            .any(|language| language == target_language)
    {
        reasons.push(K4ModelRuntimeGateReason {
            code: "target_language_not_supported",
            severity: "blocking",
            message: format!(
                "Active model '{}' does not list '{}' as a supported target language.",
                runtime_status.active_model.model_id, target_language
            ),
        });
    }

    if descriptor.is_some() && context_window_tokens < min_recommended_context_for_vn {
        reasons.push(K4ModelRuntimeGateReason {
            code: "context_window_below_vn_recommendation",
            severity: "warning",
            message: format!(
                "Active model context window is {} tokens; K3 recommends at least {} tokens for VN translation.",
                context_window_tokens, min_recommended_context_for_vn
            ),
        });
    }

    if !generation_admission.admitted {
        reasons.push(K4ModelRuntimeGateReason {
            code: "k3_generation_admission_denied",
            severity: "blocking",
            message: format!(
                "K3 generation admission denied model use for K4: {}",
                generation_admission.status_detail
            ),
        });
    }

    let status = if reasons.iter().any(|reason| reason.severity == "blocking") {
        "blocked"
    } else if reasons.is_empty() {
        "model_ready"
    } else {
        "model_ready_with_warnings"
    };

    K4ModelRuntimeGateStatus {
        status,
        target_language: target_language.to_string(),
        active_model: runtime_status.active_model.clone(),
        runtime_status: runtime_status.clone(),
        generation_admission: generation_admission.clone(),
        supported_target_languages,
        context_window_tokens,
        min_recommended_context_for_vn,
        limitations,
        reasons,
    }
}

async fn snapshot_k4_model_runtime_gate(
    app: &tauri::AppHandle,
    state: &AppState,
    target_language: &str,
) -> Result<K4ModelRuntimeGateStatus, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let catalog = translator::model_catalog::list_model_catalog(&local_data_dir);
    let runtime_status = snapshot_model_runtime_status(app, state)
        .await
        .map_err(|error| error.message)?;
    let generation_admission =
        translator::model_catalog::generation_admission_status(&runtime_status);

    Ok(k4_model_runtime_gate_status(
        &catalog,
        &runtime_status,
        &generation_admission,
        target_language,
    ))
}

#[tauri::command]
async fn get_k4_static_pipeline_status(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    target_language: Option<String>,
) -> Result<K4StaticPipelineStatus, String> {
    let target_language = normalize_k4_target_language(target_language)?;
    let gate = snapshot_k4_model_runtime_gate(&app, &*state, &target_language).await?;
    Ok(K4StaticPipelineStatus {
        translation_engine: Some(translation_engine_status(&state)),
        ..k4_static_pipeline_status_from_gate(gate)
    })
}

/// The AI chosen for whole games and what it still needs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct TranslationEngineStatus {
    engine: TranslationEngine,
    /// The saved Gemini key, masked; None when none is saved.
    gemini_key: Option<String>,
    /// Why the saved key could not be read; then it is unknown whether there is one.
    gemini_key_error: Option<String>,
    /// The Gemini model a run begins with.
    gemini_model: &'static str,
}

fn translation_engine_status(state: &AppState) -> TranslationEngineStatus {
    let key = credential_store::get_api_key(
        cloud_provider_smoke::CloudProviderKind::Gemini.credential_key(),
    );
    TranslationEngineStatus {
        engine: current_app_settings(state).translation_engine,
        gemini_key: key
            .as_ref()
            .ok()
            .and_then(Option::as_deref)
            .map(cloud_provider_smoke::key_fingerprint),
        gemini_key_error: key.err(),
        gemini_model: translator::gemini::GEMINI_MODELS[0].display_name,
    }
}

/// Saves the user's Gemini key once Google answers a request with it. Listing models is not
/// enough: that works even for a key whose project may not translate anything.
#[tauri::command]
async fn save_gemini_key(state: tauri::State<'_, AppState>, api_key: String) -> Result<(), String> {
    ensure_ai_source_unlocked(&state)?;
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("Enter the Gemini key [CLOUD_KEY_MISSING]".to_string());
    }
    translator::gemini::GeminiClient::new(&gemini_api_url(), api_key)?
        .check_key()
        .await
        .map_err(|stop| gemini_stop_error(&stop))?;
    credential_store::store_api_key(
        cloud_provider_smoke::CloudProviderKind::Gemini.credential_key(),
        api_key,
    )
}

/// What Gemini needs for the lines of the game that are still open. Shown before any text leaves
/// the computer, and changes nothing.
#[tauri::command]
async fn estimate_gemini_run(
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Result<translation_run::GeminiEstimate, String> {
    let game = saved_game_profile(&state, &profile_id)?;
    let translated = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        let mut translated = HashSet::new();
        for job in cache
            .list_translation_jobs(Some(&game.profile_id))
            .map_err(translation_job_error)?
        {
            let accepted = k4_accepted_unit_results(&cache, &job)?
                .into_iter()
                .map(|result| result.unit_id)
                .collect::<HashSet<_>>();
            translated.extend(
                job.frozen_units
                    .into_iter()
                    .filter(|unit| accepted.contains(&unit.unit_id))
                    .map(|unit| unit.original_text),
            );
        }
        translated
    };
    let draft = tokio::task::spawn_blocking(move || {
        let report = source_capability::scan_source_capability(&game)
            .map_err(|err| err.to_client_message())?;
        translation_project::draft_translation_project(&report)
            .map_err(|err| err.to_client_message())
    })
    .await
    .map_err(|_| "K4 generation worker failed [K4_GENERATION_WORKER]".to_string())??;
    let mut seen = HashSet::new();
    Ok(translation_run::gemini_estimate(
        draft
            .units
            .iter()
            .filter(|unit| {
                token_validation::needs_translation(&unit.original_text)
                    && !translated.contains(&unit.original_text)
                    && seen.insert((unit.original_text.as_str(), unit.speaker.as_deref()))
            })
            .map(|unit| unit.original_text.as_str()),
    ))
}

/// Opens the page where Google gives out Gemini keys.
#[tauri::command]
fn open_gemini_key_page(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(GEMINI_KEY_PAGE, None::<&str>)
        .map_err(|error| format!("The browser could not be opened: {error}"))
}

fn normalize_k4_static_patch_job_id(job_id: &str) -> Result<String, String> {
    let trimmed = job_id.trim();
    if trimmed.is_empty() {
        return Err("Translation job ID is required [TRANSLATION_JOB_ID_EMPTY]".to_string());
    }
    Ok(trimmed.to_string())
}

fn validate_k4_static_patch_artifact_dir_name(job_id: &str) -> Result<(), String> {
    if job_id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Ok(());
    }
    Err(
        "Translation job ID cannot be used as an artifact path [STATIC_PATCH_JOB_ID_PATH_UNSAFE]"
            .to_string(),
    )
}

fn k4_static_patch_artifact_root(local_data_dir: &Path, job_id: &str) -> Result<PathBuf, String> {
    validate_k4_static_patch_artifact_dir_name(job_id)?;
    Ok(local_data_dir
        .join("k4-static-patch-artifacts")
        .join(job_id))
}

fn parse_k4_static_patch_operation(
    operation: &str,
) -> Result<translation_job::TranslationJobStaticPatchOperation, String> {
    match operation.trim() {
        "dry_run" => Ok(translation_job::TranslationJobStaticPatchOperation::DryRun),
        "apply" => Ok(translation_job::TranslationJobStaticPatchOperation::Apply),
        "verify" => Ok(translation_job::TranslationJobStaticPatchOperation::Verify),
        "remove" => Ok(translation_job::TranslationJobStaticPatchOperation::Remove),
        _ => Err(
            "Static patch operation must be dry_run, apply, verify, or remove [STATIC_PATCH_OPERATION_UNSUPPORTED]"
                .to_string(),
        ),
    }
}

fn load_k4_static_patch_job_profile(
    cache: &TranslationCache,
    job_id: &str,
) -> Result<(translation_job::TranslationJob, profiles::GameProfile), String> {
    let job = cache
        .get_translation_job(job_id)
        .map_err(translation_job_error)?
        .ok_or_else(|| translation_job_error(translation_job::TranslationJobError::NotFound))?;
    let profile = cache
        .get_game_profile(&job.profile_id)
        .map_err(profile_error)?
        .ok_or_else(|| profile_error(profiles::ProfileError::NotFound))?;
    Ok((job, profile))
}

fn scan_k4_static_patch_report(
    profile: &profiles::GameProfile,
    target_language: &str,
) -> Result<source_capability::TranslationReadinessReport, String> {
    source_capability::scan_source_capability_for_target_language(profile, target_language)
        .map_err(|err| err.to_client_message())
}

/// The job's accepted results and its resume check, which a patch build reads from Kotone's
/// records; None when no line was accepted.
type K4PatchBuildInputs = Option<(
    Vec<translation_job::TranslationJobUnitTranslationResult>,
    translation_job::TranslationJobResumeCheck,
)>;

fn k4_patch_build_inputs(
    cache: &TranslationCache,
    job: &translation_job::TranslationJob,
    report: &source_capability::TranslationReadinessReport,
) -> Result<K4PatchBuildInputs, String> {
    let accepted_unit_results = k4_accepted_unit_results(cache, job)?;
    if accepted_unit_results.is_empty() {
        return Ok(None);
    }
    let resume = cache
        .check_translation_job_resume(&job.job_id, report)
        .map_err(translation_job_error)?;
    Ok(Some((accepted_unit_results, resume)))
}

/// Builds the patch from every accepted result persisted for the job. Lines without
/// an accepted result are left out, so the game keeps their source text. Kotone's records
/// are read under the database lock; reading the game and writing the patch run without
/// it, so the window's own requests are not held up meanwhile.
fn build_static_patch_artifact_for_report(
    cache: &Mutex<TranslationCache>,
    local_data_dir: &Path,
    job: &translation_job::TranslationJob,
    report: &source_capability::TranslationReadinessReport,
    target_language: &str,
) -> Result<translation_job::TranslationJobStaticArtifactBuildResult, String> {
    let inputs = {
        let cache = cache.lock().map_err(|e| e.to_string())?;
        k4_patch_build_inputs(&cache, job, report)?
    };
    build_static_patch_artifact_from_inputs(local_data_dir, job, report, inputs, target_language)
}

fn build_static_patch_artifact_from_inputs(
    local_data_dir: &Path,
    job: &translation_job::TranslationJob,
    report: &source_capability::TranslationReadinessReport,
    inputs: K4PatchBuildInputs,
    target_language: &str,
) -> Result<translation_job::TranslationJobStaticArtifactBuildResult, String> {
    let output_root = k4_static_patch_artifact_root(local_data_dir, &job.job_id)?;
    let options = translation_job::TranslationJobStaticArtifactBuildOptions {
        output_root,
        artifact_relative_path: None,
        target_language: target_language.to_string(),
    };
    let Some((accepted_unit_results, resume)) = inputs else {
        return Ok(translation_job::TranslationJobStaticArtifactBuildResult {
            job: job.clone(),
            can_build: false,
            blockers: vec![translation_job::TranslationJobBlocker {
                code: "accepted_translation_units_unavailable".to_string(),
                reason: "No line passed translation checks, so there is no translated text to build a patch from."
                    .to_string(),
            }],
            artifact: None,
        });
    };
    translation_job::build_static_patch_artifact_for_resume(
        resume,
        report,
        &accepted_unit_results,
        &options,
    )
    .map_err(translation_job_error)
}

/// The persisted results of the job that pass the shared checks: what a patch is built from.
fn k4_accepted_unit_results(
    cache: &TranslationCache,
    job: &translation_job::TranslationJob,
) -> Result<Vec<translation_job::TranslationJobUnitTranslationResult>, String> {
    let frozen_text_by_unit = k4_frozen_text_by_unit(job);
    Ok(cache
        .list_translation_job_unit_results(&job.job_id)
        .map_err(translation_job_error)?
        .into_iter()
        .filter(|result| k4_generation_result_is_accepted(&frozen_text_by_unit, result))
        .collect())
}

fn k4_frozen_text_by_unit(job: &translation_job::TranslationJob) -> HashMap<&str, &str> {
    job.frozen_units
        .iter()
        .map(|unit| (unit.unit_id.as_str(), unit.frozen_text.as_str()))
        .collect()
}

/// Unit result counts of a K4 run, updated as each result arrives so progress events
/// never recount the whole run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct K4UnitCounts {
    completed: usize,
    accepted: usize,
    failed: usize,
    review: usize,
}

impl K4UnitCounts {
    fn add(
        &mut self,
        frozen_text_by_unit: &HashMap<&str, &str>,
        result: &translation_job::TranslationJobUnitTranslationResult,
    ) {
        self.completed += 1;
        if k4_generation_result_is_accepted(frozen_text_by_unit, result) {
            self.accepted += 1;
        }
        match result.state {
            translation_job::TranslationUnitTranslationState::RepairFailed
            | translation_job::TranslationUnitTranslationState::ProviderFailed
            | translation_job::TranslationUnitTranslationState::FrozenSnapshotInvalid => {
                self.failed += 1
            }
            translation_job::TranslationUnitTranslationState::NeedsRepair => self.review += 1,
            _ => {}
        }
    }
}

fn k4_generation_unit_counts(
    frozen_text_by_unit: &HashMap<&str, &str>,
    unit_results: &[translation_job::TranslationJobUnitTranslationResult],
) -> (usize, usize, usize) {
    let mut counts = K4UnitCounts::default();
    for result in unit_results {
        counts.add(frozen_text_by_unit, result);
    }
    (counts.accepted, counts.failed, counts.review)
}

fn k4_error_excerpt(message: &str) -> String {
    const MAX_ERROR_CHARS: usize = 240;
    let trimmed = message.trim();
    let excerpt = trimmed.chars().take(MAX_ERROR_CHARS).collect::<String>();
    if trimmed.chars().count() > MAX_ERROR_CHARS {
        format!("{excerpt}...")
    } else {
        excerpt
    }
}

fn k4_generation_result_error(
    result: &translation_job::TranslationJobUnitTranslationResult,
) -> Option<String> {
    result
        .failure
        .as_ref()
        .map(|failure| k4_error_excerpt(&format!("{}: {}", failure.code, failure.message)))
}

/// A line that reads the same in every language, such as punctuation or a number, is copied
/// as-is.
fn k4_deterministic_translation(text: &str) -> Option<String> {
    (!text.trim().is_empty() && !token_validation::needs_translation(text))
        .then(|| text.to_string())
}

/// A name without the marks that make it a label, such as the colon of `Angel:`. The vowel and
/// tone marks of a Thai name belong to it, although they are not letters.
fn k4_speaker_name_in_label(text: &str) -> &str {
    text.trim_matches(|ch: char| !ch.is_alphanumeric() && !('\u{0e30}'..='\u{0e4e}').contains(&ch))
}

/// A line that only shows a speaker's name, such as `Angel:` or `【ミナ】`, gets the Thai name
/// saved for that speaker.
fn k4_character_metadata_translation(
    text: &str,
    display_name_by_speaker: &HashMap<String, String>,
) -> Option<String> {
    let plain_text = token_validation::text_without_kotone_tokens(text);
    let name = k4_speaker_name_in_label(&plain_text);
    let translated = display_name_by_speaker.get(&name.to_lowercase())?;
    let start = text.find(name)?;
    let end = start + name.len();
    Some(format!("{}{translated}{}", &text[..start], &text[end..]))
}

/// A speaker label whose stored Thai display name does not pass the output checks
/// (for example a name left in Latin script) goes to the model instead.
fn k4_deterministic_translation_with_character_metadata(
    text: &str,
    display_name_by_speaker: &HashMap<String, String>,
) -> Option<String> {
    k4_character_metadata_translation(text, display_name_by_speaker)
        .filter(|translated| {
            token_validation::validate_frozen_model_output(text, translated).is_ok()
        })
        .or_else(|| k4_deterministic_translation(text))
}

/// Emits K4 progress and mirrors it into the generation registry and the tray.
fn emit_k4_generation_progress(app: &tauri::AppHandle, event: K4GenerationProgressEvent) {
    if let Some(state) = app.try_state::<AppState>() {
        record_k4_generation_progress(&state, &event);
    }
    refresh_k4_background_status(app);
    if let Err(error) = app.emit(K4_GENERATION_PROGRESS_EVENT, event) {
        eprintln!("[Kotone][K4] progress emit failed: {error}");
    }
}

fn k4_generation_result_is_accepted(
    frozen_text_by_unit: &HashMap<&str, &str>,
    result: &translation_job::TranslationJobUnitTranslationResult,
) -> bool {
    matches!(
        result.state,
        translation_job::TranslationUnitTranslationState::Accepted
            | translation_job::TranslationUnitTranslationState::RepairedAccepted
    ) && result.accepted_text.is_some()
        && frozen_text_by_unit
            .get(result.unit_id.as_str())
            .zip(result.validation.as_ref())
            .is_some_and(|(frozen_text, validation)| {
                token_validation::validate_frozen_model_output(
                    frozen_text,
                    &validation.translated_output,
                )
                .is_ok()
            })
}

/// Why one unit got no accepted translation.
#[derive(Debug, PartialEq, Eq)]
enum K4UnitFailure {
    /// Output rejected or request failed; recorded as the unit's failure.
    Failed(&'static str, String),
    /// The runtime refused or dropped the connection; the unit stays untranslated.
    RuntimeLost(String),
}

/// The accepted text with the version of the prompt that produced it, or the failure.
type K4UnitOutcome = Result<(String, u32), (&'static str, String)>;

/// The model part of one chunk: its lines, their read-only context and the context
/// size the runtime was launched with.
struct K4ChunkRequest {
    items: Vec<BatchTranslationInput>,
    context: BatchTranslationContext,
    context_tokens: u32,
}

/// Validates the batch output for one unit. A missing output or failed batch gets one
/// single-unit request. A rejected output gets exactly one repair request that carries
/// the rejected text, the rejection message and the chunk's context. The failure code
/// is the last output rejection code whenever a model output was rejected. The accepted
/// text comes with the version of the prompt that produced it.
async fn k4_translate_with_unit_fallback(
    client: &TranslationClient,
    request: &K4ChunkRequest,
    item: &BatchTranslationInput,
    batch_output: Result<String, String>,
    cancel_token: &CancellationToken,
) -> Result<(String, u32), K4UnitFailure> {
    let (output, output_prompt_version, batch_problem) = match batch_output {
        Ok(text) => (text, K4_PROMPT_VERSION, None),
        Err(batch_error) => match client.translate_text(&item.text, Some(cancel_token)).await {
            Ok(text) => (
                text,
                K4_UNIT_FALLBACK_PROMPT_VERSION,
                Some(format!("Batch failed: {batch_error}")),
            ),
            Err(TranslationRequestError::Transport(error)) => {
                return Err(K4UnitFailure::RuntimeLost(error))
            }
            Err(TranslationRequestError::Failed(unit_error)) => {
                return Err(K4UnitFailure::Failed(
                    "local_model_unit_fallback_failed",
                    format!("Batch failed: {batch_error}; unit fallback failed: {unit_error}"),
                ))
            }
        },
    };
    let output = token_validation::without_added_markup(&item.text, &output);
    let rejection = match token_validation::validate_frozen_model_output(&item.text, &output) {
        Ok(()) => return Ok((output, output_prompt_version)),
        Err(rejection) => rejection,
    };
    let problem = match batch_problem {
        Some(batch_problem) => format!(
            "{batch_problem}; unit fallback output rejected [{}]: {}",
            rejection.code(),
            rejection.message()
        ),
        None => format!(
            "Batch output rejected [{}]: {}",
            rejection.code(),
            rejection.message()
        ),
    };
    let repair_item = BatchTranslationInput {
        rejected: Some(RejectedTranslation {
            translation: output,
            problem: rejection.message().to_string(),
        }),
        ..item.clone()
    };
    let repaired = match client
        .translate_batch_texts(
            std::slice::from_ref(&repair_item),
            &request.context,
            request.context_tokens,
            Some(cancel_token),
        )
        .await
    {
        Ok(mut translations) => translations
            .remove(&item.id)
            .map(|text| token_validation::without_added_markup(&item.text, &text))
            .ok_or_else(|| {
                "Repair response did not include this unit [K4_BATCH_UNIT_MISSING]".to_string()
            }),
        Err(TranslationRequestError::Transport(error)) => {
            return Err(K4UnitFailure::RuntimeLost(error))
        }
        Err(TranslationRequestError::Failed(error)) => Err(error),
    };
    match repaired {
        Ok(text) => token_validation::validate_frozen_model_output(&item.text, &text)
            .map(|()| (text, K4_PROMPT_VERSION))
            .map_err(|repair_rejection| {
                K4UnitFailure::Failed(
                    repair_rejection.code(),
                    format!(
                        "{problem}; repair output rejected: {}",
                        repair_rejection.message()
                    ),
                )
            }),
        Err(repair_error) => Err(K4UnitFailure::Failed(
            rejection.code(),
            format!("{problem}; repair failed: {repair_error}"),
        )),
    }
}

/// Sends the chunk's batch and settles every item. `Err` means the runtime refused or
/// dropped a connection; the item outcomes of that attempt are discarded.
async fn k4_translate_model_items(
    client: &TranslationClient,
    request: &K4ChunkRequest,
    cancel_token: &CancellationToken,
) -> Result<Vec<K4UnitOutcome>, String> {
    let batch = match client
        .translate_batch_texts(
            &request.items,
            &request.context,
            request.context_tokens,
            Some(cancel_token),
        )
        .await
    {
        Ok(translations) => Ok(translations),
        Err(TranslationRequestError::Transport(error)) => return Err(error),
        Err(TranslationRequestError::Failed(error)) => Err(error),
    };
    let mut outcomes = Vec::with_capacity(request.items.len());
    for item in &request.items {
        let batch_output = match &batch {
            Ok(translations) => translations.get(&item.id).cloned().ok_or_else(|| {
                "Batch translation response did not include this unit [K4_BATCH_UNIT_MISSING]"
                    .to_string()
            }),
            Err(batch_error) => Err(batch_error.clone()),
        };
        match k4_translate_with_unit_fallback(client, request, item, batch_output, cancel_token)
            .await
        {
            Ok(accepted) => outcomes.push(Ok(accepted)),
            Err(K4UnitFailure::Failed(code, message)) => outcomes.push(Err((code, message))),
            Err(K4UnitFailure::RuntimeLost(error)) => return Err(error),
        }
    }
    Ok(outcomes)
}

/// A translation that stopped on an error, not on a pause (a pause reports
/// `[K4_GENERATION_STOPPED]`). The cause keeps its own text and code, such as
/// `[K4_RUNTIME_STOPPED]`, before this one.
fn k4_generation_interrupted_error(completed: usize, requested: usize, cause: &str) -> String {
    format!(
        "K4 generation stopped after {completed}/{requested} units; translated lines are saved for resume: {cause} [K4_GENERATION_INTERRUPTED]"
    )
}

fn k4_runtime_stopped_error(runtime_failure: &str, detail: &str) -> String {
    let detail = detail.trim_end_matches("[K4_RUNTIME_STOPPED]").trim_end();
    format!("The local AI runtime stopped ({runtime_failure}); {detail} [K4_RUNTIME_STOPPED]")
}

/// Translates the model items of one chunk. When the local runtime stops answering (a
/// refused or dropped connection, or a failure while its process has exited), it is
/// restarted with `restart_runtime` at most once per chunk and within `restarts_left`,
/// and the whole chunk is retried with the new client. Returns an error tagged
/// `[K4_RUNTIME_STOPPED]` when no restart is left or the restart fails. `on_restart`
/// receives a progress checkpoint and message.
async fn k4_translate_chunk_with_runtime_recovery<RestartFuture>(
    state: &AppState,
    client: &mut TranslationClient,
    request: &K4ChunkRequest,
    cancel_token: &CancellationToken,
    restarts_left: &mut usize,
    restart_runtime: impl Fn() -> RestartFuture,
    on_restart: impl Fn(&'static str, &str),
) -> Result<Vec<K4UnitOutcome>, String>
where
    RestartFuture: std::future::Future<Output = Result<(), String>>,
{
    let mut chunk_restarts = 0;
    loop {
        let runtime_failure = match k4_translate_model_items(client, request, cancel_token).await {
            Ok(outcomes)
                if outcomes.iter().all(Result::is_ok)
                    || owned_local_runtime_alive(state).unwrap_or(false) =>
            {
                return Ok(outcomes)
            }
            // The caller stops the run without using the outcomes.
            _ if cancel_token.is_cancelled() => return Ok(Vec::new()),
            Ok(_) => "its process exited".to_string(),
            Err(transport_error) => transport_error,
        };
        if chunk_restarts == K4_RUNTIME_RESTARTS_PER_CHUNK || *restarts_left == 0 {
            return Err(k4_runtime_stopped_error(
                &runtime_failure,
                "the automatic restart limit was reached",
            ));
        }
        on_restart(
            "runtime_restarting",
            "The local AI runtime stopped; restarting it and retrying the current lines.",
        );
        *restarts_left -= 1;
        chunk_restarts += 1;
        restart_runtime().await.map_err(|error| {
            k4_runtime_stopped_error(
                &runtime_failure,
                &format!("automatic restart failed: {error}"),
            )
        })?;
        *client = k4_translation_client(state)
            .map_err(|error| k4_runtime_stopped_error(&runtime_failure, &error))?;
        on_restart(
            "runtime_restarted",
            "The local AI runtime was restarted; translation continues.",
        );
    }
}

fn k4_translation_client(state: &AppState) -> Result<TranslationClient, String> {
    let guard = state
        .client
        .lock()
        .map_err(|_| "Failed to lock translation client [K4_CLIENT_LOCK]".to_string())?;
    guard.clone().ok_or_else(|| {
        "Translation client is not initialized; start the local AI runtime first [K4_CLIENT_NOT_READY]"
            .to_string()
    })
}

fn k4_launched_context_tokens(state: &AppState) -> Result<u32, String> {
    state
        .local_runtime_session
        .lock()
        .map_err(|_| "Runtime session state is unavailable [K4_CLIENT_LOCK]".to_string())?
        .as_ref()
        .map(|session| session.launch.context_tokens)
        .ok_or_else(|| {
            "The local AI runtime launch is not recorded; start the local AI runtime first [K4_CLIENT_NOT_READY]"
                .to_string()
        })
}

/// Job units in source order with their speakers and character data, used to plan
/// chunks and to give each batch its speaker, scene and glossary context.
struct K4JobContext<'a> {
    ordered_units: Vec<&'a translation_job::TranslationJobFrozenUnit>,
    order_index_by_unit: HashMap<&'a str, usize>,
    speaker_by_unit: HashMap<&'a str, &'a str>,
    character_by_speaker: HashMap<String, &'a translator::cache::CharacterMetadata>,
    /// Lines that only show a speaker's name, by that name in lower case.
    name_units_by_speaker: HashMap<String, Vec<&'a str>>,
}

impl<'a> K4JobContext<'a> {
    fn new(
        frozen_units: &'a [translation_job::TranslationJobFrozenUnit],
        draft_units: &'a [translation_project::TranslationUnitDraft],
        characters: &'a [translator::cache::CharacterMetadata],
    ) -> Self {
        let ordered_units = k4_units_in_source_order(frozen_units);
        let order_index_by_unit = ordered_units
            .iter()
            .enumerate()
            .map(|(index, unit)| (unit.unit_id.as_str(), index))
            .collect();
        let speaker_by_unit = draft_units
            .iter()
            .filter_map(|unit| {
                let speaker = unit.speaker.as_deref()?.trim();
                (!speaker.is_empty()).then_some((unit.unit_id.as_str(), speaker))
            })
            .collect();
        let character_by_speaker = characters
            .iter()
            .map(|row| (row.speaker_name.trim().to_ascii_lowercase(), row))
            .collect();
        let mut name_units_by_speaker = characters
            .iter()
            .map(|row| k4_speaker_name_in_label(&row.speaker_name).to_lowercase())
            .filter(|name| !name.is_empty())
            .map(|name| (name, Vec::new()))
            .collect::<HashMap<_, _>>();
        for unit in &ordered_units {
            let text = token_validation::text_without_kotone_tokens(&unit.frozen_text);
            if let Some(units) =
                name_units_by_speaker.get_mut(&k4_speaker_name_in_label(&text).to_lowercase())
            {
                units.push(unit.unit_id.as_str());
            }
        }
        Self {
            ordered_units,
            order_index_by_unit,
            speaker_by_unit,
            character_by_speaker,
            name_units_by_speaker,
        }
    }

    /// Position of `unit` in the story.
    fn order_index(&self, unit: &translation_job::TranslationJobFrozenUnit) -> usize {
        self.order_index_by_unit
            .get(unit.unit_id.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    }

    fn speaker(&self, unit: &translation_job::TranslationJobFrozenUnit) -> Option<&'a str> {
        self.speaker_by_unit.get(unit.unit_id.as_str()).copied()
    }

    /// Lines with the same frozen text and speaker share one translation.
    fn memory_key(
        &self,
        unit: &'a translation_job::TranslationJobFrozenUnit,
    ) -> (&'a str, Option<&'a str>) {
        (unit.frozen_text.as_str(), self.speaker(unit))
    }

    fn character(&self, speaker: &str) -> Option<&'a translator::cache::CharacterMetadata> {
        self.character_by_speaker
            .get(&speaker.to_ascii_lowercase())
            .copied()
    }

    /// The source speaker name, which is the glossary key that carries the Thai name and
    /// gender; a Thai display name here would not match any glossary entry.
    fn speaker_name(&self, unit: &translation_job::TranslationJobFrozenUnit) -> Option<String> {
        self.speaker(unit).map(str::to_string)
    }

    fn batch_input(
        &self,
        unit: &translation_job::TranslationJobFrozenUnit,
    ) -> BatchTranslationInput {
        BatchTranslationInput {
            id: unit.unit_id.clone(),
            speaker: self.speaker_name(unit),
            text: unit.frozen_text.clone(),
            rejected: None,
        }
    }

    /// Up to K4_CONTEXT_PREVIOUS_LINES lines before the first batch unit in its source
    /// file, oldest first, with their accepted translations (tokens stay frozen), and a
    /// glossary of the characters who speak in the batch or in those lines.
    fn batch_context(
        &self,
        batch_units: &[&'a translation_job::TranslationJobFrozenUnit],
        accepted_result_by_unit: &HashMap<
            String,
            translation_job::TranslationJobUnitTranslationResult,
        >,
    ) -> BatchTranslationContext {
        let previous_units = batch_units
            .first()
            .and_then(|first| self.order_index_by_unit.get(first.unit_id.as_str()))
            .map(|&index| {
                let source_file = &self.ordered_units[index].source_file;
                let start = (index.saturating_sub(K4_CONTEXT_PREVIOUS_LINES)..index)
                    .find(|&earlier| self.ordered_units[earlier].source_file == *source_file)
                    .unwrap_or(index);
                &self.ordered_units[start..index]
            })
            .unwrap_or_default();
        let previous_lines = previous_units
            .iter()
            .map(|unit| BatchContextLine {
                speaker: self.speaker_name(unit),
                text: unit.frozen_text.clone(),
                translation: accepted_result_by_unit
                    .get(&unit.unit_id)
                    .and_then(|result| result.validation.as_ref())
                    .map(|validation| validation.translated_output.clone()),
            })
            .collect();
        let mut glossary: Vec<BatchGlossaryEntry> = Vec::new();
        for speaker in previous_units
            .iter()
            .chain(batch_units)
            .filter_map(|unit| self.speaker(unit))
        {
            let Some(row) = self.character(speaker) else {
                continue;
            };
            if glossary.iter().any(|entry| entry.name == row.speaker_name) {
                continue;
            }
            glossary.push(self.glossary_entry(row, accepted_result_by_unit));
        }
        BatchTranslationContext {
            previous_lines,
            glossary,
        }
    }

    /// Every character who speaks in the job, in the order of their first line.
    fn glossary(
        &self,
        accepted_result_by_unit: &HashMap<
            String,
            translation_job::TranslationJobUnitTranslationResult,
        >,
    ) -> Vec<BatchGlossaryEntry> {
        let mut seen = HashSet::new();
        self.ordered_units
            .iter()
            .filter_map(|unit| self.character(self.speaker(unit)?))
            .filter(|row| seen.insert(row.speaker_name.as_str()))
            .map(|row| self.glossary_entry(row, accepted_result_by_unit))
            .collect()
    }

    /// Without a saved Thai name, a character gets the one a line that only shows the name was
    /// translated to, so every batch spells it the same way.
    fn glossary_entry(
        &self,
        row: &translator::cache::CharacterMetadata,
        accepted_result_by_unit: &HashMap<
            String,
            translation_job::TranslationJobUnitTranslationResult,
        >,
    ) -> BatchGlossaryEntry {
        let saved_name = row
            .display_name_th
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let name_in_lines = || {
            self.name_units_by_speaker
                .get(&k4_speaker_name_in_label(&row.speaker_name).to_lowercase())?
                .iter()
                .find_map(|unit_id| {
                    let output = &accepted_result_by_unit
                        .get(*unit_id)?
                        .validation
                        .as_ref()?
                        .translated_output;
                    let text = token_validation::text_without_kotone_tokens(output);
                    let name = k4_speaker_name_in_label(&text);
                    token_validation::is_mostly_thai_letters(name).then(|| name.to_string())
                })
        };
        BatchGlossaryEntry {
            name: row.speaker_name.clone(),
            thai_name: saved_name.or_else(name_in_lines),
            gender: row.gender.clone(),
            honorific_usage: row.honorific_usage.clone(),
        }
    }

    /// Plans the next chunk of `units` (in source order) from `start`. Units with the
    /// same frozen text and speaker share a group; the chunk ends before the unit that
    /// would open one more group needing the model than `max_model_groups`, and before
    /// the first unit of another source file, so a batch and its context lines always
    /// come from one file. Returns the groups in source order and the index after the
    /// chunk.
    fn next_chunk(
        &self,
        units: &[&'a translation_job::TranslationJobFrozenUnit],
        start: usize,
        max_model_groups: usize,
        needs_model: impl Fn(&'a translation_job::TranslationJobFrozenUnit) -> bool,
    ) -> (
        Vec<Vec<&'a translation_job::TranslationJobFrozenUnit>>,
        usize,
    ) {
        let mut groups: Vec<Vec<&translation_job::TranslationJobFrozenUnit>> = Vec::new();
        let mut group_index_by_text_and_speaker: HashMap<(&str, Option<&str>), usize> =
            HashMap::new();
        let mut model_groups = 0;
        let mut end = start;
        while let Some(&unit) = units.get(end) {
            if unit.source_file != units[start].source_file {
                break;
            }
            let key = self.memory_key(unit);
            if let Some(&index) = group_index_by_text_and_speaker.get(&key) {
                groups[index].push(unit);
            } else {
                if needs_model(unit) {
                    if model_groups == max_model_groups {
                        break;
                    }
                    model_groups += 1;
                }
                group_index_by_text_and_speaker.insert(key, groups.len());
                groups.push(vec![unit]);
            }
            end += 1;
        }
        (groups, end)
    }
}

/// Units this run covers, in source order: the first `max_units` units, or every
/// accepted unit plus the next `next_missing_units` units that still need a translation.
fn k4_requested_units<'a>(
    units: &[&'a translation_job::TranslationJobFrozenUnit],
    accepted_result_by_unit: &HashMap<String, translation_job::TranslationJobUnitTranslationResult>,
    max_units: Option<usize>,
    next_missing_units: Option<usize>,
) -> Vec<&'a translation_job::TranslationJobFrozenUnit> {
    if let Some(next_missing_units) = next_missing_units {
        let mut missing_units_left = next_missing_units.max(1);
        units
            .iter()
            .copied()
            .filter(|unit| {
                if accepted_result_by_unit.contains_key(&unit.unit_id) {
                    return true;
                }
                let selected = missing_units_left > 0;
                missing_units_left = missing_units_left.saturating_sub(1);
                selected
            })
            .collect()
    } else {
        let max_units = max_units.unwrap_or(units.len()).max(1);
        units.iter().copied().take(max_units).collect()
    }
}

fn k4_progress_event(
    base: &K4GenerationProgressEvent,
    counts: K4UnitCounts,
    status: &'static str,
    checkpoint: &'static str,
    last_error: Option<String>,
) -> K4GenerationProgressEvent {
    K4GenerationProgressEvent {
        completed_unit_count: counts.completed,
        accepted_unit_count: counts.accepted,
        failed_unit_count: counts.failed,
        review_unit_count: counts.review,
        status,
        checkpoint,
        last_error,
        ..base.clone()
    }
}

/// Resumes the job whose identity matches the current source, not the newest job of
/// the profile, which may belong to an older or newer version of the game files.
fn create_or_resume_k4_job(
    cache: &TranslationCache,
    report: &source_capability::TranslationReadinessReport,
    draft: &translation_project::TranslationProjectDraft,
) -> Result<translation_job::TranslationJob, String> {
    match cache.create_translation_job_from_project(report, draft) {
        Ok(job) => Ok(job),
        Err(translation_job::TranslationJobError::DuplicateJob) => {
            let job_id = translation_job::job_id_for_project(report, draft)
                .map_err(translation_job_error)?;
            // Checking it also makes a job usable again whose game went back to these files.
            cache
                .check_translation_job_resume(&job_id, report)
                .map(|resume| resume.job)
                .map_err(|err| {
                    format!(
                        "Translation job already exists but could not be loaded: {} [K4_JOB_DUPLICATE_LOAD_FAILED]",
                        translation_job_error(err)
                    )
                })
        }
        Err(err) => Err(translation_job_error(err)),
    }
}

/// The job for the game's current files and its saved results. A job without any result takes
/// over what the game's earlier jobs already translated, so an updated, moved or renamed game
/// only translates the lines that are really new.
fn prepare_k4_job(
    cache: &TranslationCache,
    report: &source_capability::TranslationReadinessReport,
    draft: &translation_project::TranslationProjectDraft,
    corrections: &HashMap<String, String>,
) -> Result<
    (
        translation_job::TranslationJob,
        Vec<translation_job::TranslationJobUnitTranslationResult>,
    ),
    String,
> {
    let job = create_or_resume_k4_job(cache, report, draft)?;
    let results = cache
        .list_translation_job_unit_results(&job.job_id)
        .map_err(translation_job_error)?;
    if !results.is_empty() {
        return Ok((job, results));
    }
    let mut earlier_jobs = Vec::new();
    for earlier in cache
        .list_translation_jobs(Some(&job.profile_id))
        .map_err(translation_job_error)?
    {
        if earlier.job_id != job.job_id {
            let results = cache
                .list_translation_job_unit_results(&earlier.job_id)
                .map_err(translation_job_error)?;
            earlier_jobs.push((earlier, results));
        }
    }
    let carried_over = k4_carried_over_results(&job.frozen_units, &earlier_jobs, corrections);
    if !carried_over.is_empty() {
        cache
            .upsert_translation_job_unit_results(&job.job_id, &carried_over)
            .map_err(translation_job_error)?;
    }
    Ok((job, carried_over))
}

/// Results for `units` from the translated lines of `earlier_jobs`, newest job first. A line is
/// found by its file and text, repeated lines in their order; a line now in another file is
/// taken only when the job translated that text one way. Every line still has to pass the
/// current checks. A line with a saved correction is left out, because the run applies the
/// correction instead.
fn k4_carried_over_results(
    units: &[translation_job::TranslationJobFrozenUnit],
    earlier_jobs: &[(
        translation_job::TranslationJob,
        Vec<translation_job::TranslationJobUnitTranslationResult>,
    )],
    corrections: &HashMap<String, String>,
) -> Vec<translation_job::TranslationJobUnitTranslationResult> {
    type Translated<'a> = &'a translation_job::TranslationJobUnitTranslationResult;
    let mut lines_by_place: HashMap<(&str, &str), VecDeque<Translated>> = HashMap::new();
    let mut line_by_text: HashMap<&str, Option<Translated>> = HashMap::new();
    for (job, results) in earlier_jobs {
        let translated_by_unit = results
            .iter()
            .filter(|result| result.accepted_text.is_some())
            .map(|result| (result.unit_id.as_str(), result))
            .collect::<HashMap<_, _>>();
        let mut job_lines_by_place: HashMap<(&str, &str), VecDeque<Translated>> = HashMap::new();
        let mut job_line_by_text: HashMap<&str, Option<Translated>> = HashMap::new();
        for unit in k4_units_in_source_order(&job.frozen_units) {
            let Some(&translated) = translated_by_unit.get(unit.unit_id.as_str()) else {
                continue;
            };
            let text = unit.original_text.as_str();
            job_lines_by_place
                .entry((unit.source_file.as_str(), text))
                .or_default()
                .push_back(translated);
            job_line_by_text
                .entry(text)
                .and_modify(|known| {
                    *known = known.filter(|known| known.accepted_text == translated.accepted_text);
                })
                .or_insert(Some(translated));
        }
        for (place, lines) in job_lines_by_place {
            lines_by_place.entry(place).or_insert(lines);
        }
        for (text, line) in job_line_by_text {
            line_by_text.entry(text).or_insert(line);
        }
    }

    k4_units_in_source_order(units)
        .into_iter()
        .filter(|unit| !corrections.contains_key(unit.original_text.trim()))
        .filter_map(|unit| {
            let text = unit.original_text.as_str();
            let translated = match lines_by_place.get_mut(&(unit.source_file.as_str(), text)) {
                Some(lines) if lines.len() > 1 => lines.pop_front(),
                Some(lines) => lines.front().copied(),
                None => line_by_text.get(text).copied().flatten(),
            }?;
            let mut result = k4_result_from_text(
                unit,
                translated.accepted_text.as_deref()?,
                format!("carried_over:{}", translated.unit_id),
            )
            .ok()?;
            result.model_id = translated.model_id.clone();
            result.prompt_version = translated.prompt_version;
            Some(result)
        })
        .collect()
}

fn k4_units_in_source_order(
    units: &[translation_job::TranslationJobFrozenUnit],
) -> Vec<&translation_job::TranslationJobFrozenUnit> {
    let mut ordered = units.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| {
        (left.source_file.as_str(), left.line_number)
            .cmp(&(right.source_file.as_str(), right.line_number))
    });
    ordered
}

/// Scanning a game folder that still holds an applied Kotone patch would treat the
/// patched text as the source, and rebuilding that job's artifact would break the
/// checks Remove needs, so the patch has to be removed first.
fn ensure_no_applied_k4_patch(game_root: &Path) -> Result<(), String> {
    let marker = translation_job::read_static_patch_game_marker(game_root).map_err(|err| {
        format!(
            "The Kotone marker in this game folder could not be read, so it is unknown whether a patch is applied: {} [K4_GAME_MARKER_UNREADABLE]",
            translation_job_error(err)
        )
    })?;
    let Some(marker) = marker.filter(translation_job::static_patch_marker_holds_applied_patch)
    else {
        return Ok(());
    };
    if translation_job::static_patch_marker_files_remain(game_root, &marker)
        .map_err(translation_job_error)?
    {
        Err(format!(
            "A Kotone translation patch (job {}) is still applied to this game. Remove it before translating again [K4_PATCH_STILL_APPLIED]",
            marker.job_id
        ))
    } else {
        // The game was updated or reinstalled over the translated files, so nothing of the
        // patch is left to remove.
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum K4RuntimePreparation {
    /// Setup, Start Runtime or a crash restart is running and will replace the runtime.
    RuntimeBusy,
    UseRunningRuntime,
    StartInstalledRuntime,
    ModelNotInstalled,
}

fn k4_runtime_preparation(
    runtime_setup_active: bool,
    runtime_running: bool,
    model_installed: bool,
) -> K4RuntimePreparation {
    match (runtime_setup_active, runtime_running, model_installed) {
        (true, _, _) => K4RuntimePreparation::RuntimeBusy,
        (false, true, _) => K4RuntimePreparation::UseRunningRuntime,
        (false, false, true) => K4RuntimePreparation::StartInstalledRuntime,
        (false, false, false) => K4RuntimePreparation::ModelNotInstalled,
    }
}

/// A plain cause followed by the one code the frontend maps; codes inside the cause
/// are removed so the user never sees them.
fn k4_runtime_not_ready_error(cause: &str) -> String {
    let mut plain = String::with_capacity(cause.len());
    let mut rest = cause;
    while let Some(start) = rest.find('[') {
        let code_end = rest[start + 1..].find(']').map(|end| start + 1 + end);
        match code_end {
            Some(end)
                if end > start + 1
                    && rest[start + 1..end]
                        .chars()
                        .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_') =>
            {
                plain.push_str(&rest[..start]);
                rest = &rest[end + 1..];
            }
            _ => {
                plain.push_str(&rest[..=start]);
                rest = &rest[start + 1..];
            }
        }
    }
    plain.push_str(rest);
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{plain} [K4_MODEL_RUNTIME_NOT_READY]")
}

/// Starts the installed runtime of the active local model for a K4 run when it is not
/// running, through the same path and single-flight guard as Start Runtime. Reports
/// `starting_event` before a start, which takes a while.
async fn prepare_k4_local_runtime(
    app: &tauri::AppHandle,
    state: &AppState,
    starting_event: K4GenerationProgressEvent,
) -> Result<(), String> {
    let runtime_setup_active = RUNTIME_SETUP_ACTIVE.load(Ordering::SeqCst);
    let runtime_running = owned_local_runtime_alive(state)?;
    let mut installed_spec = None;
    if !runtime_setup_active && !runtime_running {
        let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
        let spec = active_local_model_spec(&local_data_dir, state)
            .map_err(|error| k4_runtime_not_ready_error(&error))?;
        if translator::runtime::check_runtime_status_for_model(&local_data_dir, &spec.model_id)
            .map_err(|error| k4_runtime_not_ready_error(&error))?
        {
            installed_spec = Some(spec);
        }
    }
    let preparation = k4_runtime_preparation(
        runtime_setup_active,
        runtime_running,
        installed_spec.is_some(),
    );
    match (preparation, installed_spec) {
        (K4RuntimePreparation::RuntimeBusy, _) => {
            Err(k4_runtime_not_ready_error(K4_RUNTIME_BUSY_MESSAGE))
        }
        (K4RuntimePreparation::UseRunningRuntime, _) => Ok(()),
        (K4RuntimePreparation::StartInstalledRuntime, Some(spec)) => {
            emit_k4_generation_progress(app, starting_event);
            start_installed_local_runtime(app, &spec)
                .await
                .map_err(|error| k4_runtime_not_ready_error(&error))
        }
        (
            K4RuntimePreparation::StartInstalledRuntime | K4RuntimePreparation::ModelNotInstalled,
            _,
        ) => Err(k4_runtime_not_ready_error(K4_MODEL_NOT_INSTALLED_MESSAGE)),
    }
}

/// Starts the local AI for a run when it is not running yet. Returns what the run needs of it:
/// the model in use, the client and the context size it was launched with.
async fn start_local_ai_for_k4_run(
    app: &tauri::AppHandle,
    state: &AppState,
    starting_event: K4GenerationProgressEvent,
) -> Result<(K4ModelRuntimeGateStatus, TranslationClient, u32), String> {
    let target_language = starting_event.target_language.clone();
    prepare_k4_local_runtime(app, state, starting_event).await?;
    let gate = snapshot_k4_model_runtime_gate(app, state, &target_language).await?;
    if !gate.generation_admission.admitted {
        return Err(format!(
            "K4 generation requires a loaded healthy local model: {} [K4_MODEL_RUNTIME_NOT_READY]",
            gate.generation_admission.status_detail
        ));
    }
    Ok((
        gate,
        k4_translation_client(state)?,
        k4_launched_context_tokens(state)?,
    ))
}

/// Why the game cannot be translated, with the code the frontend explains to the user.
fn k4_project_not_ready_error(
    readiness: source_capability::TranslationReadinessState,
    blockers: &[translation_project::TranslationProjectBlocker],
) -> String {
    use source_capability::TranslationReadinessState as Readiness;
    let code = match readiness {
        Readiness::NeedsFontPlan => "K4_GAME_NEEDS_THAI_FONT",
        Readiness::OverlayFallbackRecommended | Readiness::BlockedProtectedArchive => {
            "K4_GAME_TEXT_NOT_READABLE"
        }
        Readiness::NeedsManualReview => "K4_GAME_HAS_OTHER_TRANSLATION",
        _ => "K4_PROJECT_NOT_READY",
    };
    format!(
        "K4 project is not ready for static patch generation: {} [{code}]",
        translation_project_blockers_message(blockers)
    )
}

fn ensure_k4_generation_not_stopped(token: &CancellationToken) -> Result<(), String> {
    if token.is_cancelled() {
        Err(K4_STOPPED_BEFORE_TRANSLATION_MESSAGE.to_string())
    } else {
        Ok(())
    }
}

/// Freezes a written translation with the unit's placeholder tokens and accepts it only
/// through the checks model output goes through. The error is the plain reason.
fn k4_result_from_text(
    unit: &translation_job::TranslationJobFrozenUnit,
    translated_text: &str,
    trace_id: String,
) -> Result<translation_job::TranslationJobUnitTranslationResult, String> {
    let frozen_output = translation_job::freeze_text_with_unit_tokens(unit, translated_text);
    token_validation::validate_frozen_model_output(&unit.frozen_text, &frozen_output)
        .map_err(|rejection| rejection.message().to_string())?;
    let result =
        translation_job::translation_result_from_model_output(unit, frozen_output, Some(trace_id));
    let frozen_text_by_unit = HashMap::from([(unit.unit_id.as_str(), unit.frozen_text.as_str())]);
    if !k4_generation_result_is_accepted(&frozen_text_by_unit, &result) {
        return Err(result
            .failure
            .map(|failure| failure.message)
            .unwrap_or_else(|| {
                "The translation does not keep this line's protected placeholders.".to_string()
            }));
    }
    Ok(result)
}

fn manual_correction_result(
    unit: &translation_job::TranslationJobFrozenUnit,
    corrected_text: &str,
) -> Result<translation_job::TranslationJobUnitTranslationResult, String> {
    let mut result = k4_result_from_text(
        unit,
        corrected_text,
        format!("{MANUAL_CORRECTION_MODEL_ID}:{}", unit.unit_id),
    )?;
    result.model_id = Some(MANUAL_CORRECTION_MODEL_ID.to_string());
    result.prompt_version = None;
    Ok(result)
}

/// Accepted results for the units without an accepted result whose source text has a
/// stored correction. A unit the correction does not pass for still goes to the model.
fn k4_manual_correction_results(
    units: &[&translation_job::TranslationJobFrozenUnit],
    accepted_result_by_unit: &HashMap<String, translation_job::TranslationJobUnitTranslationResult>,
    corrections: &HashMap<String, String>,
) -> Vec<translation_job::TranslationJobUnitTranslationResult> {
    units
        .iter()
        .filter(|unit| !accepted_result_by_unit.contains_key(&unit.unit_id))
        .filter_map(|unit| {
            let corrected_text = corrections.get(unit.original_text.trim())?;
            manual_correction_result(unit, corrected_text).ok()
        })
        .collect()
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManualCorrectionRequest {
    profile_id: String,
    source_text: String,
    corrected_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct ManualCorrectionRejection {
    unit_id: String,
    reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct ManualCorrectionResult {
    stored: bool,
    updated_units: usize,
    rejected: Vec<ManualCorrectionRejection>,
}

#[tauri::command]
fn save_manual_correction(
    state: tauri::State<'_, AppState>,
    request: ManualCorrectionRequest,
) -> Result<ManualCorrectionResult, String> {
    save_manual_correction_for_state(&state, &request)
}

/// The running check happens under the cache lock. A generation registers before it reads
/// the saved corrections and results under that lock, so it either sees this correction
/// or the correction is refused; model output never replaces it unnoticed.
fn save_manual_correction_for_state(
    state: &AppState,
    request: &ManualCorrectionRequest,
) -> Result<ManualCorrectionResult, String> {
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    let translating_this_game = state
        .k4_generation_requests
        .lock()
        .map_or(true, |runs| runs.contains_key(request.profile_id.trim()));
    if translating_this_game {
        return Err(
            "Pause or finish the translation of this game before saving a correction.".to_string(),
        );
    }
    save_manual_correction_in_cache(&cache, request)
}

/// Stores the correction for the game, then applies it to the game's latest K4 job:
/// every unit with the same trimmed source text gets it as its accepted result when it
/// passes the shared checks; the others are reported and left unchanged.
fn save_manual_correction_in_cache(
    cache: &TranslationCache,
    request: &ManualCorrectionRequest,
) -> Result<ManualCorrectionResult, String> {
    let profile_id = request.profile_id.trim();
    if profile_id.is_empty() {
        return Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string());
    }
    let source_text = request.source_text.trim();
    let corrected_text = request.corrected_text.trim();
    if source_text.is_empty() || corrected_text.is_empty() {
        return Err("Enter both the original line and its corrected translation.".to_string());
    }
    cache
        .get_game_profile(profile_id)
        .map_err(profile_error)?
        .ok_or_else(|| profile_error(profiles::ProfileError::NotFound))?;
    let latest_job = cache
        .list_translation_jobs(Some(profile_id))
        .map_err(translation_job_error)?
        .into_iter()
        .next();
    let corrected_units = latest_job
        .iter()
        .flat_map(|job| &job.frozen_units)
        .filter(|unit| unit.original_text.trim() == source_text)
        .collect::<Vec<_>>();
    // Nothing would ever use a correction of a line the game does not have.
    if latest_job.is_some() && corrected_units.is_empty() {
        return Err("This line is not in the game [CORRECTION_LINE_NOT_FOUND]".to_string());
    }
    cache
        .save_profile_manual_correction(profile_id, source_text, corrected_text)
        .map_err(|error| format!("The correction could not be saved: {error}"))?;

    let mut corrected_results = Vec::new();
    let mut rejected = Vec::new();
    for unit in corrected_units {
        match manual_correction_result(unit, corrected_text) {
            Ok(result) => corrected_results.push(result),
            Err(reason) => rejected.push(ManualCorrectionRejection {
                unit_id: unit.unit_id.clone(),
                reason,
            }),
        }
    }
    if let (Some(job), false) = (&latest_job, corrected_results.is_empty()) {
        cache
            .upsert_translation_job_unit_results(&job.job_id, &corrected_results)
            .map_err(|error| {
                format!(
                    "The correction was saved, but the current translation could not be updated: {}",
                    translation_job_error(error)
                )
            })?;
    }
    Ok(ManualCorrectionResult {
        stored: true,
        updated_units: corrected_results.len(),
        rejected,
    })
}

#[tauri::command]
async fn generate_k4_static_patch_artifact(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    profile_id: String,
    max_units: Option<usize>,
    next_missing_units: Option<usize>,
    target_language: Option<String>,
) -> Result<K4StaticPatchGenerationResult, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let target_language = normalize_k4_target_language(target_language)?;
    let trimmed_profile_id = profile_id.trim().to_string();
    if trimmed_profile_id.is_empty() {
        return Err("Profile ID is required [PROFILE_ID_EMPTY]".to_string());
    }
    if max_units.is_some() && next_missing_units.is_some() {
        return Err(
            "Use either maxUnits or nextMissingUnits for K4 generation, not both [K4_GENERATION_BOUND_CONFLICT]"
                .to_string(),
        );
    }
    let profile = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        let Some(profile) = cache
            .get_game_profile(&trimmed_profile_id)
            .map_err(profile_error)?
        else {
            return Err(profile_error(profiles::ProfileError::NotFound));
        };
        profile
    };
    ensure_no_applied_k4_patch(Path::new(&profile.canonical_installation_path))?;
    let engine = current_app_settings(&state).translation_engine;
    if engine == TranslationEngine::Colab {
        return Err(
            "Google Colab translates a notebook file, not a running game translation [COLAB_NEEDS_FILE]"
                .to_string(),
        );
    }

    // Registered before the AI starts, so the tray, Pause, Quit, the close button,
    // the AI source lock and keep-awake cover the whole run, and before saved corrections
    // and results are read, so a correction saved meanwhile is refused.
    let generation_token = CancellationToken::new();
    let run_id = next_generation_id();
    register_k4_generation(
        &state,
        K4GenerationRun {
            run_id,
            cancel_token: generation_token.clone(),
            profile_id: trimmed_profile_id.clone(),
            job_id: String::new(),
            game_name: k4_game_display_name(&profile),
            completed: 0,
            total: 0,
            status: "running",
            keeps_awake: current_app_settings(&state).keep_awake_during_translation,
        },
    )?;
    let _registration = K4GenerationRegistration { app: &app, run_id };
    refresh_k4_background_status(&app);

    // The game is read first: the AI is asked only once a line needs it.
    let inputs = read_k4_run_inputs(&state, &profile, &target_language, &generation_token).await?;
    let job = &inputs.job;
    let mut accepted_result_by_unit = inputs.accepted_results();
    let job_context = inputs.context();
    let requested_units = k4_requested_units(
        &job_context.ordered_units,
        &accepted_result_by_unit,
        max_units,
        next_missing_units,
    );
    if requested_units.is_empty() {
        return Err("K4 translation job has no frozen units [K4_JOB_UNITS_EMPTY]".to_string());
    }
    let requested_unit_count = requested_units.len();

    if !attach_k4_generation_job(&state, run_id, &job.job_id, requested_unit_count) {
        return Err(K4_STOPPED_BEFORE_TRANSLATION_MESSAGE.to_string());
    }
    refresh_k4_background_status(&app);

    // Saved user corrections are applied before any model request.
    inputs.apply_corrections(&state, &requested_units, &mut accepted_result_by_unit)?;

    let remaining_units = requested_units
        .iter()
        .copied()
        .filter(|unit| !accepted_result_by_unit.contains_key(&unit.unit_id))
        .collect::<Vec<_>>();
    let mut model_runtime_gate =
        snapshot_k4_model_runtime_gate(&app, &state, &target_language).await?;
    let mut ledger = RunLedger::new(
        job,
        job_context,
        inputs.display_name_by_speaker(),
        accepted_result_by_unit,
        &requested_units,
        match engine {
            TranslationEngine::Gemini => (
                GEMINI_PROVIDER_ID.to_string(),
                translator::gemini::GEMINI_MODELS[0].model_id.to_string(),
            ),
            _ => (
                model_runtime_gate.active_model.provider_id.clone(),
                model_runtime_gate.active_model.model_id.clone(),
            ),
        },
    );
    let mut progress = K4RunProgress {
        app: &app,
        base: K4GenerationProgressEvent {
            run_id,
            profile_id: trimmed_profile_id.clone(),
            job_id: job.job_id.clone(),
            target_language: target_language.clone(),
            provider_identity: String::new(),
            model_identity: String::new(),
            requested_unit_count,
            completed_unit_count: 0,
            accepted_unit_count: 0,
            failed_unit_count: 0,
            review_unit_count: 0,
            current_unit_id: None,
            status: "running",
            checkpoint: "translation_started",
            last_error: None,
        },
        last_at: Instant::now(),
    };
    progress.emit(
        &ledger,
        if remaining_units.is_empty() {
            "completed"
        } else {
            "running"
        },
        if ledger.results.is_empty() {
            "translation_started"
        } else {
            "resume_checkpoint_loaded"
        },
        None,
    );
    let finished = match engine {
        TranslationEngine::Gemini => {
            k4_translate_with_gemini(
                &state,
                &mut ledger,
                &remaining_units,
                &mut progress,
                &generation_token,
            )
            .await
        }
        _ => {
            k4_translate_with_local_ai(
                &state,
                &mut ledger,
                &remaining_units,
                &mut progress,
                &generation_token,
                &local_data_dir,
                &mut model_runtime_gate,
            )
            .await
        }
    }
    .inspect_err(|error| {
        progress.emit(
            &ledger,
            "stopped",
            "translation_checkpoint_saved",
            Some(error.clone()),
        )
    })?;

    if !finished || generation_token.is_cancelled() {
        progress.emit(
            &ledger,
            "paused",
            "translation_checkpoint_saved",
            Some("Generation stop requested; accepted checkpoint is saved for resume.".to_string()),
        );
        return Err(format!(
            "K4 generation stopped after {}/{} units; checkpoint saved for resume [K4_GENERATION_STOPPED]",
            ledger.results.len(),
            requested_unit_count
        ));
    }

    let build_result = build_static_patch_artifact_for_report(
        &state.cache,
        &local_data_dir,
        job,
        &inputs.report,
        &target_language,
    )?;

    Ok(K4StaticPatchGenerationResult {
        provider_identity: ledger.provider_id,
        model_identity: ledger.model_id,
        requested_unit_count,
        accepted_unit_count: ledger.counts.accepted,
        unit_results: ledger.results,
        job: job.clone(),
        build_result,
        model_runtime_gate,
    })
}

/// What a run knows about the game before any AI is asked.
struct K4RunInputs {
    report: source_capability::TranslationReadinessReport,
    draft: translation_project::TranslationProjectDraft,
    characters: Vec<translator::cache::CharacterMetadata>,
    corrections: HashMap<String, String>,
    job: translation_job::TranslationJob,
    saved_results: Vec<translation_job::TranslationJobUnitTranslationResult>,
}

/// Reads the game's files, its characters, the user's corrections and the saved lines of the job
/// for those files.
async fn read_k4_run_inputs(
    state: &AppState,
    profile: &profiles::GameProfile,
    target_language: &str,
    cancel_token: &CancellationToken,
) -> Result<K4RunInputs, String> {
    let profile_for_scan = profile.clone();
    let target_language_for_scan = target_language.to_string();
    let (report, draft) = tokio::task::spawn_blocking(move || {
        let report = source_capability::scan_source_capability_for_target_language(
            &profile_for_scan,
            &target_language_for_scan,
        )
        .map_err(|err| err.to_client_message())?;
        let draft = translation_project::draft_translation_project(&report)
            .map_err(|err| err.to_client_message())?;
        Ok::<_, String>((report, draft))
    })
    .await
    .map_err(|_| "K4 generation worker failed [K4_GENERATION_WORKER]".to_string())??;
    ensure_k4_generation_not_stopped(cancel_token)?;

    if !draft.project_creation_allowed {
        return Err(k4_project_not_ready_error(
            report.readiness_state,
            &draft.blockers,
        ));
    }
    if draft.units.is_empty() {
        return Err("K4 project has no translation units [K4_UNITS_EMPTY]".to_string());
    }

    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    let characters = cache
        .propose_character_metadata_from_units(&profile.profile_id, &draft.units)
        .map_err(|e| {
            format!("K4 character analysis preflight failed: {e} [K4_CHARACTER_PREFLIGHT]")
        })?;
    let corrections = cache
        .list_profile_manual_corrections(&profile.profile_id)
        .map_err(|e| format!("Saved corrections could not be read: {e}"))?;
    let (job, saved_results) = prepare_k4_job(&cache, &report, &draft, &corrections)?;
    Ok(K4RunInputs {
        report,
        draft,
        characters,
        corrections,
        job,
        saved_results,
    })
}

impl K4RunInputs {
    fn context(&self) -> K4JobContext<'_> {
        K4JobContext::new(&self.job.frozen_units, &self.draft.units, &self.characters)
    }

    fn accepted_results(
        &self,
    ) -> HashMap<String, translation_job::TranslationJobUnitTranslationResult> {
        let frozen_text_by_unit = k4_frozen_text_by_unit(&self.job);
        self.saved_results
            .iter()
            .filter(|result| k4_generation_result_is_accepted(&frozen_text_by_unit, result))
            .map(|result| (result.unit_id.clone(), result.clone()))
            .collect()
    }

    /// The saved Thai name of each character, by the name lines show in lower case.
    fn display_name_by_speaker(&self) -> HashMap<String, String> {
        self.characters
            .iter()
            .filter_map(|row| {
                let speaker = k4_speaker_name_in_label(&row.speaker_name);
                let display_name = row.display_name_th.as_deref()?.trim();
                if speaker.is_empty() || display_name.is_empty() {
                    return None;
                }
                Some((speaker.to_lowercase(), display_name.to_string()))
            })
            .collect()
    }

    /// Accepts the user's corrections for the lines of `units` that are still open.
    fn apply_corrections(
        &self,
        state: &AppState,
        units: &[&translation_job::TranslationJobFrozenUnit],
        accepted_result_by_unit: &mut HashMap<
            String,
            translation_job::TranslationJobUnitTranslationResult,
        >,
    ) -> Result<(), String> {
        let corrected =
            k4_manual_correction_results(units, accepted_result_by_unit, &self.corrections);
        if corrected.is_empty() {
            return Ok(());
        }
        state
            .cache
            .lock()
            .map_err(|error| error.to_string())?
            .upsert_translation_job_unit_results(&self.job.job_id, &corrected)
            .map_err(translation_job_error)?;
        for result in corrected {
            accepted_result_by_unit.insert(result.unit_id.clone(), result);
        }
        Ok(())
    }
}

/// The notebook Kotone wrote for a game.
#[derive(Debug, Clone, serde::Serialize)]
struct ColabNotebook {
    path: String,
    file_name: String,
    /// Lines the notebook translates; equal lines count once.
    open_lines: usize,
}

/// Writes the game's open lines into a Google Colab notebook in the user's Downloads folder.
#[tauri::command]
async fn export_colab_notebook(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Result<ColabNotebook, String> {
    let folder = app.path().download_dir().map_err(|e| e.to_string())?;
    let game = saved_game_profile(&state, &profile_id)?;
    ensure_no_applied_k4_patch(Path::new(&game.canonical_installation_path))?;
    let (_registration, token) = register_colab_work(&app, &state, &game)?;
    write_colab_notebook(&state, &game, &folder, &token).await
}

async fn write_colab_notebook(
    state: &AppState,
    game: &profiles::GameProfile,
    folder: &Path,
    cancel_token: &CancellationToken,
) -> Result<ColabNotebook, String> {
    let inputs = read_k4_run_inputs(state, game, K4_STATIC_TARGET_LANGUAGE, cancel_token).await?;
    let (mut ledger, open) = colab_ledger(state, &inputs)?;
    let known = open
        .iter()
        .filter_map(|&unit| Some((vec![unit], ledger.known(unit)?)))
        .collect();
    ledger.save(&state.cache, known)?;
    let open = open
        .into_iter()
        .filter(|unit| !ledger.accepted.contains_key(&unit.unit_id))
        .collect::<Vec<_>>();
    if open.is_empty() {
        return Err(
            "Every line of the game is translated already [COLAB_NOTHING_OPEN]".to_string(),
        );
    }
    let open_lines = open
        .iter()
        .map(|unit| ledger.context.memory_key(unit))
        .collect::<HashSet<_>>()
        .len();
    let name = k4_game_display_name(game);
    let notebook = colab::notebook(&ledger, &open, &inputs.job.job_id, &name)?;
    let file_name = colab::notebook_file_name(&name, &inputs.job.job_id);
    let path = folder.join(&file_name);
    fs::create_dir_all(folder)
        .and_then(|()| fs::write(&path, notebook))
        .map_err(|error| {
            format!(
                "The notebook could not be saved in {}: {error} [COLAB_SAVE_FAILED]",
                folder.display()
            )
        })?;
    Ok(ColabNotebook {
        path: path.display().to_string(),
        file_name,
        open_lines,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct ColabImport {
    /// Lines that got their translation from the file now.
    translated: usize,
    /// Lines of the file that did not pass the checks.
    rejected: usize,
}

/// Takes over the translations of a notebook's result file. Without `path` it looks for the newest
/// result of the game in the Downloads folder, and returns None when there is none or it holds
/// nothing new.
#[tauri::command]
async fn import_colab_result(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    profile_id: String,
    path: Option<String>,
) -> Result<Option<ColabImport>, String> {
    let game = saved_game_profile(&state, &profile_id)?;
    let original_files = ensure_no_applied_k4_patch(Path::new(&game.canonical_installation_path));
    let path = match path {
        Some(path) => PathBuf::from(path),
        // A game that is translated already waits for no result.
        None if original_files.is_err() => return Ok(None),
        None => {
            let job_id = {
                let cache = state.cache.lock().map_err(|e| e.to_string())?;
                cache
                    .list_translation_jobs(Some(&game.profile_id))
                    .map_err(translation_job_error)?
                    .into_iter()
                    .next()
                    .map(|job| job.job_id)
            };
            let folder = app.path().download_dir().map_err(|e| e.to_string())?;
            let newest =
                job_id.and_then(|job_id| colab::result_files(&folder, &job_id).into_iter().next());
            match newest.filter(|path| !colab_result_was_read(&state, path)) {
                Some(path) => path,
                None => return Ok(None),
            }
        }
    };
    original_files?;
    let (_registration, token) = register_colab_work(&app, &state, &game)?;
    let modified = file_modified_at(&path);
    let import = read_colab_result(&state, &game, &path, &token).await;
    if import.as_ref().map_or_else(colab_file_is_wrong, |_| true) {
        if let Some(modified) = modified {
            state
                .colab_results_read
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(path, modified);
        }
    }
    import.map(|import| (import.translated > 0).then_some(import))
}

async fn read_colab_result(
    state: &AppState,
    game: &profiles::GameProfile,
    path: &Path,
    cancel_token: &CancellationToken,
) -> Result<ColabImport, String> {
    let result = colab::read_result(path)?;
    let inputs = read_k4_run_inputs(state, game, K4_STATIC_TARGET_LANGUAGE, cancel_token).await?;
    let (mut ledger, open) = colab_ledger(state, &inputs)?;
    let outcomes = colab::outcomes(&ledger, &open, &result);
    if outcomes.is_empty() && result.job_id != inputs.job.job_id {
        return Err(
            "The result file belongs to another game or to another version of it [COLAB_RESULT_OTHER_GAME]"
                .to_string(),
        );
    }
    let translated = outcomes
        .iter()
        .filter(|(_, outcome)| outcome.text.is_ok())
        .count();
    let rejected = outcomes.len() - translated;
    // A file that brings nothing new was read before; saving its rejected lines again would only
    // change when they were tried.
    if translated > 0 {
        ledger.save(&state.cache, outcomes)?;
    }
    Ok(ColabImport {
        translated,
        rejected,
    })
}

/// The lines of the job that are still open, and the ledger that saves what they come to.
fn colab_ledger<'a>(
    state: &AppState,
    inputs: &'a K4RunInputs,
) -> Result<
    (
        RunLedger<'a>,
        Vec<&'a translation_job::TranslationJobFrozenUnit>,
    ),
    String,
> {
    let context = inputs.context();
    let mut accepted = inputs.accepted_results();
    let units = context.ordered_units.clone();
    inputs.apply_corrections(state, &units, &mut accepted)?;
    let open = units
        .iter()
        .copied()
        .filter(|unit| !accepted.contains_key(&unit.unit_id))
        .collect();
    let ledger = RunLedger::new(
        &inputs.job,
        context,
        inputs.display_name_by_speaker(),
        accepted,
        &units,
        (COLAB_PROVIDER_ID.to_string(), COLAB_PROVIDER_ID.to_string()),
    );
    Ok((ledger, open))
}

fn file_modified_at(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path).and_then(|file| file.modified()).ok()
}

/// Whether a result file was read since it last changed, so one that stays in the Downloads folder
/// is not read again and again.
fn colab_result_was_read(state: &AppState, path: &Path) -> bool {
    let read = state
        .colab_results_read
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    read.get(path)
        .is_some_and(|modified| Some(*modified) == file_modified_at(path))
}

/// An import that failed because of the file itself fails again; after any other error, such as a
/// translation that started meanwhile, the same file is read once more.
fn colab_file_is_wrong(error: &String) -> bool {
    error.contains("[COLAB_RESULT_INVALID]") || error.contains("[COLAB_RESULT_OTHER_GAME]")
}

/// Holds the game while its lines go out to or come back from a file, like a running translation
/// does, so no correction, install or translation changes them meanwhile.
fn register_colab_work<'a>(
    app: &'a tauri::AppHandle,
    state: &AppState,
    game: &profiles::GameProfile,
) -> Result<(K4GenerationRegistration<'a>, CancellationToken), String> {
    let token = CancellationToken::new();
    let run_id = next_generation_id();
    register_k4_generation(
        state,
        K4GenerationRun {
            run_id,
            cancel_token: token.clone(),
            profile_id: game.profile_id.clone(),
            job_id: String::new(),
            game_name: k4_game_display_name(game),
            completed: 0,
            total: 0,
            status: "running",
            keeps_awake: false,
        },
    )?;
    Ok((K4GenerationRegistration { app, run_id }, token))
}

fn saved_game_profile(state: &AppState, profile_id: &str) -> Result<profiles::GameProfile, String> {
    let profile_id = required_profile_id(profile_id)?;
    state
        .cache
        .lock()
        .map_err(|e| e.to_string())?
        .get_game_profile(&profile_id)
        .map_err(profile_error)?
        .ok_or_else(|| profile_error(profiles::ProfileError::NotFound))
}

/// Lets the user pick the notebook's result file, for a browser that saves elsewhere.
#[tauri::command]
async fn select_colab_result(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut dialog = app
        .dialog()
        .file()
        .set_title(native_text(&app, NativeText::PickColabResultTitle))
        .add_filter(
            native_text(&app, NativeText::PickColabResultFilter),
            &["json"],
        );
    if let Ok(folder) = app.path().download_dir() {
        dialog = dialog.set_directory(folder);
    }
    dialog.pick_file(move |file_path| {
        let _ = sender.send(file_path);
    });
    let selected = receiver
        .await
        .map_err(|_| "File picker closed unexpectedly [DIALOG_FAILED]".to_string())?;
    selected.map(dialog_path_to_string).transpose()
}

/// Opens Google Colab in the browser, with the notebook selected in its folder to drag over.
#[tauri::command]
fn open_colab(app: tauri::AppHandle, notebook_path: Option<String>) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if let Some(path) = notebook_path {
        // The folder is a help only; the file name is shown in the window.
        if let Err(error) = app.opener().reveal_item_in_dir(path) {
            eprintln!("[Kotone] The notebook's folder could not be opened: {error}");
        }
    }
    app.opener()
        .open_url(colab::COLAB_URL, None::<&str>)
        .map_err(|error| format!("The browser could not be opened: {error}"))
}

/// Reports a run to the window and the tray.
struct K4RunProgress<'a> {
    app: &'a tauri::AppHandle,
    base: K4GenerationProgressEvent,
    last_at: Instant,
}

impl K4RunProgress<'_> {
    fn event(
        &self,
        ledger: &RunLedger<'_>,
        status: &'static str,
        checkpoint: &'static str,
        last_error: Option<String>,
    ) -> K4GenerationProgressEvent {
        K4GenerationProgressEvent {
            provider_identity: ledger.provider_id.clone(),
            model_identity: ledger.model_id.clone(),
            ..k4_progress_event(&self.base, ledger.counts, status, checkpoint, last_error)
        }
    }

    fn emit(
        &self,
        ledger: &RunLedger<'_>,
        status: &'static str,
        checkpoint: &'static str,
        last_error: Option<String>,
    ) {
        emit_k4_generation_progress(self.app, self.event(ledger, status, checkpoint, last_error));
    }

    /// After saved lines: always at the end, and before that at most once per interval.
    fn emit_saved(&mut self, ledger: &RunLedger<'_>) {
        let finished = ledger.results.len() == self.base.requested_unit_count;
        if !finished && self.last_at.elapsed() < K4_GENERATION_PROGRESS_MIN_INTERVAL {
            return;
        }
        self.last_at = Instant::now();
        let last = ledger.results.last();
        let (status, checkpoint) = if finished {
            ("completed", "translation_completed")
        } else {
            ("running", "translation_in_progress")
        };
        emit_k4_generation_progress(
            self.app,
            K4GenerationProgressEvent {
                current_unit_id: last.map(|result| result.unit_id.clone()),
                last_error: last.and_then(k4_generation_result_error),
                ..self.event(ledger, status, checkpoint, None)
            },
        );
    }
}

/// Translates `remaining_units` with the local AI, which starts once a line needs it. Returns
/// false when the run was paused.
async fn k4_translate_with_local_ai<'a>(
    state: &AppState,
    ledger: &mut RunLedger<'a>,
    remaining_units: &[&'a translation_job::TranslationJobFrozenUnit],
    progress: &mut K4RunProgress<'_>,
    cancel_token: &CancellationToken,
    local_data_dir: &Path,
    model_runtime_gate: &mut K4ModelRuntimeGateStatus,
) -> Result<bool, String> {
    let mut local_ai: Option<(TranslationClient, u32)> = None;
    let mut runtime_restarts_left = K4_RUNTIME_RESTARTS_PER_RUN;
    let mut next_unit = 0;
    while next_unit < remaining_units.len() {
        if cancel_token.is_cancelled() {
            return Ok(false);
        }
        let (groups, chunk_end) = ledger.context.next_chunk(
            remaining_units,
            next_unit,
            K4_GENERATION_BATCH_UNITS,
            |unit| ledger.known(unit).is_none(),
        );
        next_unit = chunk_end;

        // Copied lines, speaker labels and translation memory need no model request.
        let known = groups
            .iter()
            .map(|group| ledger.known(group[0]))
            .collect::<Vec<_>>();
        let model_units = groups
            .iter()
            .zip(&known)
            .filter(|(_, known)| known.is_none())
            .map(|(group, _)| group[0])
            .collect::<Vec<_>>();
        if !model_units.is_empty() && local_ai.is_none() {
            let started = start_local_ai_for_k4_run(
                progress.app,
                state,
                progress.event(
                    ledger,
                    "running",
                    "runtime_starting",
                    Some(K4_RUNTIME_STARTING_MESSAGE.to_string()),
                ),
            )
            .await;
            if cancel_token.is_cancelled() {
                return Ok(false);
            }
            let (gate, client, context_tokens) = started?;
            ledger.provider_id = gate.active_model.provider_id.clone();
            ledger.model_id = gate.active_model.model_id.clone();
            *model_runtime_gate = gate;
            local_ai = Some((client, context_tokens));
            progress.emit(ledger, "running", "translation_in_progress", None);
        }
        let model_outcomes = match local_ai.as_mut().filter(|_| !model_units.is_empty()) {
            None => Vec::new(),
            Some((translation_client, context_tokens)) => {
                let request = K4ChunkRequest {
                    items: model_units
                        .iter()
                        .map(|unit| ledger.context.batch_input(unit))
                        .collect(),
                    context: ledger.context.batch_context(&model_units, &ledger.accepted),
                    context_tokens: *context_tokens,
                };
                k4_translate_chunk_with_runtime_recovery(
                    state,
                    translation_client,
                    &request,
                    cancel_token,
                    &mut runtime_restarts_left,
                    || restart_local_runtime_after_failure(state, local_data_dir),
                    |checkpoint, message| {
                        progress.emit(ledger, "running", checkpoint, Some(message.to_string()))
                    },
                )
                .await
                .map_err(|error| {
                    k4_generation_interrupted_error(
                        ledger.results.len(),
                        progress.base.requested_unit_count,
                        &error,
                    )
                })?
            }
        };
        if cancel_token.is_cancelled() {
            return Ok(false);
        }
        let model_id = Some(ledger.model_id.clone());
        let mut model_outcomes = model_outcomes.into_iter();
        let settled = groups
            .into_iter()
            .zip(known)
            .filter_map(|(group, known)| {
                let outcome = match known {
                    Some(known) => known,
                    None => {
                        let (text, prompt_version) = match model_outcomes.next()? {
                            Ok((text, prompt_version)) => (Ok(text), prompt_version),
                            Err(failure) => (Err(failure), K4_PROMPT_VERSION),
                        };
                        LineOutcome {
                            text,
                            model_id: model_id.clone(),
                            prompt_version: Some(prompt_version),
                        }
                    }
                };
                Some((group, outcome))
            })
            .collect();
        ledger.save(&state.cache, settled)?;
        progress.emit_saved(ledger);
    }
    Ok(true)
}

/// Translates `remaining_units` with Gemini and the saved key. Returns false when the run was
/// paused.
async fn k4_translate_with_gemini<'a>(
    state: &AppState,
    ledger: &mut RunLedger<'a>,
    remaining_units: &[&'a translation_job::TranslationJobFrozenUnit],
    progress: &mut K4RunProgress<'_>,
    cancel_token: &CancellationToken,
) -> Result<bool, String> {
    let mut translator = translator::gemini::GeminiTranslator::new(saved_gemini_client()?);
    let end = translation_run::translate_with_gemini(
        ledger,
        remaining_units,
        &mut translator,
        &state.cache,
        cancel_token,
        &mut |ledger, step| match step {
            GeminiRunStep::Saved => progress.emit_saved(ledger),
            GeminiRunStep::Notice(notice) => {
                let (checkpoint, message) = match notice {
                    GeminiNotice::Waiting { seconds } => ("cloud_waiting", seconds.to_string()),
                    GeminiNotice::Reconnecting { seconds } => {
                        ("cloud_reconnecting", seconds.to_string())
                    }
                    GeminiNotice::ModelChanged { model } => {
                        ("cloud_model_changed", model.display_name.to_string())
                    }
                };
                progress.emit(ledger, "running", checkpoint, Some(message));
            }
        },
    )
    .await?;
    match end {
        GeminiRunEnd::Finished => Ok(true),
        GeminiRunEnd::Paused => Ok(false),
        GeminiRunEnd::Stopped(stop) => Err(k4_generation_interrupted_error(
            ledger.results.len(),
            progress.base.requested_unit_count,
            &gemini_stop_error(&stop),
        )),
    }
}

/// Why Gemini stopped, with the code the frontend explains to the user.
fn gemini_stop_error(stop: &translator::gemini::GeminiStop) -> String {
    use translator::gemini::GeminiStop as Stop;
    let (reason, detail, code) = match stop {
        Stop::KeyRejected(detail) => (
            "Google refused the Gemini key",
            detail,
            "CLOUD_KEY_REJECTED",
        ),
        Stop::NoCredit(detail) => (
            "The Gemini key's project has no credit left",
            detail,
            "CLOUD_NO_CREDIT",
        ),
        Stop::DailyLimit(detail) => (
            "Today's Gemini requests are used up",
            detail,
            "CLOUD_DAILY_LIMIT",
        ),
        Stop::Busy(detail) => ("Gemini is overloaded", detail, "CLOUD_BUSY"),
        Stop::Offline(detail) => ("Gemini could not be reached", detail, "CLOUD_OFFLINE"),
        Stop::Cancelled => return K4_STOPPED_BEFORE_TRANSLATION_MESSAGE.to_string(),
    };
    format!("{reason}: {detail} [{code}]")
}

/// A connection to Gemini with the key the user saved.
fn saved_gemini_client() -> Result<translator::gemini::GeminiClient, String> {
    let key = credential_store::get_api_key(
        cloud_provider_smoke::CloudProviderKind::Gemini.credential_key(),
    )?
    .ok_or_else(|| "No Gemini key is saved [CLOUD_KEY_MISSING]".to_string())?;
    translator::gemini::GeminiClient::new(&gemini_api_url(), &key)
}

/// Debug builds can be pointed at a stand-in server, so the whole app can be checked without
/// Google.
fn gemini_api_url() -> String {
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("KOTONE_TEST_GEMINI_URL") {
        return url;
    }
    translator::gemini::GEMINI_API_URL.to_string()
}

#[tauri::command]
fn control_k4_static_generation(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    job_id: String,
    action: String,
) -> Result<K4GenerationControlResult, String> {
    let trimmed_job_id = normalize_k4_static_patch_job_id(&job_id)?;
    let action = action.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "pause" | "cancel") {
        return Err("Unsupported K4 generation control action [K4_CONTROL_ACTION_INVALID]".into());
    }

    let was_active = pause_k4_generation(&state, &trimmed_job_id);
    refresh_k4_background_status(&app);
    if !was_active {
        return Ok(K4GenerationControlResult {
            job_id: trimmed_job_id,
            action,
            was_active: false,
            status: "not_running",
            message:
                "No active K4 generation was found for this job; saved checkpoints remain available."
                    .to_string(),
        });
    }

    Ok(K4GenerationControlResult {
        job_id: trimmed_job_id,
        action,
        was_active: true,
        status: "stop_requested",
        message: "K4 generation stop requested; current checkpoint will be kept for resume."
            .to_string(),
    })
}

/// The running translation. By default only once its job is known, which is what the run
/// panel reattaches to; with `include_starting` also from the moment it was requested,
/// so other games' Start can be disabled while the local AI starts.
#[tauri::command]
fn get_active_k4_generation(
    state: tauri::State<'_, AppState>,
    include_starting: Option<bool>,
) -> Result<Option<ActiveK4Generation>, String> {
    if include_starting.unwrap_or(false) {
        active_k4_generation(&state)
    } else {
        reattachable_k4_generation(&state)
    }
}

/// Destroys the Control Center to free its memory; the app keeps running in the tray.
#[tauri::command]
fn enter_mini_mode(app: tauri::AppHandle) -> Result<(), String> {
    enter_background_mode(&app)
}

#[tauri::command]
fn get_app_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<translator::cache::AppSettings, String> {
    let language_before = current_app_settings(&state).ui_language;
    let settings = state
        .cache
        .lock()
        .map_err(|e| e.to_string())?
        .get_app_settings()
        .map_err(|error| format!("Settings could not be read: {error}"))?;
    *state
        .app_settings
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = settings;
    if settings.ui_language != language_before {
        follow_ui_language(&app);
    }
    Ok(settings)
}

#[tauri::command]
fn set_app_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    update: translator::cache::AppSettingsUpdate,
) -> Result<translator::cache::AppSettings, String> {
    if update.translation_engine.is_some() {
        ensure_ai_source_unlocked(&state)?;
    }
    let language_before = current_app_settings(&state).ui_language;
    let settings = save_app_settings(&state, update)?;
    if settings.ui_language != language_before {
        follow_ui_language(&app);
    }
    Ok(settings)
}

fn save_app_settings(
    state: &AppState,
    update: translator::cache::AppSettingsUpdate,
) -> Result<translator::cache::AppSettings, String> {
    let settings = state
        .cache
        .lock()
        .map_err(|e| e.to_string())?
        .set_app_settings(update)
        .map_err(|error| format!("Settings could not be saved: {error}"))?;
    *state
        .app_settings
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = settings;
    Ok(settings)
}

#[derive(Debug, Clone, serde::Serialize)]
struct ClearCacheResult {
    removed_rows: u64,
}

#[tauri::command]
fn clear_translation_cache(state: tauri::State<'_, AppState>) -> Result<ClearCacheResult, String> {
    state
        .cache
        .lock()
        .map_err(|e| e.to_string())?
        .clear_legacy_translation_cache()
        .map(|removed_rows| ClearCacheResult { removed_rows })
        .map_err(|error| format!("Cached text could not be removed: {error}"))
}

fn translation_project_blockers_message(
    blockers: &[translation_project::TranslationProjectBlocker],
) -> String {
    if blockers.is_empty() {
        return "no project blocker details returned".to_string();
    }
    blockers
        .iter()
        .map(|blocker| format!("{}: {}", blocker.code, blocker.reason))
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
fn build_static_patch_artifact_for_job_with_unit_results(
    cache: &TranslationCache,
    local_data_dir: &Path,
    job_id: &str,
    unit_results: &[translation_job::TranslationJobUnitTranslationResult],
) -> Result<translation_job::TranslationJobStaticArtifactBuildResult, String> {
    let trimmed_job_id = normalize_k4_static_patch_job_id(job_id)?;
    let (job, profile) = load_k4_static_patch_job_profile(cache, &trimmed_job_id)?;
    let report = scan_k4_static_patch_report(&profile, K4_STATIC_TARGET_LANGUAGE)?;
    cache
        .upsert_translation_job_unit_results(&job.job_id, unit_results)
        .map_err(translation_job_error)?;
    let inputs = k4_patch_build_inputs(cache, &job, &report)?;
    build_static_patch_artifact_from_inputs(
        local_data_dir,
        &job,
        &report,
        inputs,
        K4_STATIC_TARGET_LANGUAGE,
    )
}

#[cfg(test)]
fn build_static_patch_artifact_for_job(
    cache: &TranslationCache,
    local_data_dir: &Path,
    job_id: &str,
) -> Result<translation_job::TranslationJobStaticArtifactBuildResult, String> {
    build_static_patch_artifact_for_job_with_unit_results(cache, local_data_dir, job_id, &[])
}

/// The saved job a patch operation acts on, read from Kotone's records. An outdated patch
/// never goes into the game; Verify and Remove still act on the patch that is already
/// applied.
fn k4_patch_operation_job(
    cache: &TranslationCache,
    local_data_dir: &Path,
    job_id: &str,
    operation: translation_job::TranslationJobStaticPatchOperation,
) -> Result<translation_job::TranslationJob, String> {
    let job = cache
        .get_translation_job(job_id)
        .map_err(translation_job_error)?
        .ok_or_else(|| translation_job_error(translation_job::TranslationJobError::NotFound))?;
    if matches!(
        operation,
        translation_job::TranslationJobStaticPatchOperation::DryRun
            | translation_job::TranslationJobStaticPatchOperation::Apply
    ) {
        let artifact_root = k4_static_patch_artifact_root(local_data_dir, job_id)?;
        ensure_k4_artifact_current(cache, &artifact_root, &job)?;
    }
    Ok(job)
}

/// Reads the job under the database lock, then changes or checks the game folder without
/// it, so the window's own requests are not held up meanwhile.
fn run_static_patch_operation_for_report(
    cache: &Mutex<TranslationCache>,
    local_data_dir: &Path,
    profile: &profiles::GameProfile,
    job: &translation_job::TranslationJob,
    report: &source_capability::TranslationReadinessReport,
    operation: translation_job::TranslationJobStaticPatchOperation,
    target_language: &str,
) -> Result<translation_job::TranslationJobStaticPatchOperationResult, String> {
    let job = {
        let cache = cache.lock().map_err(|e| e.to_string())?;
        k4_patch_operation_job(&cache, local_data_dir, &job.job_id, operation)?
    };
    run_static_patch_operation_with_job(
        local_data_dir,
        profile,
        job,
        report,
        operation,
        target_language,
    )
}

fn run_static_patch_operation_with_job(
    local_data_dir: &Path,
    profile: &profiles::GameProfile,
    job: translation_job::TranslationJob,
    report: &source_capability::TranslationReadinessReport,
    operation: translation_job::TranslationJobStaticPatchOperation,
    target_language: &str,
) -> Result<translation_job::TranslationJobStaticPatchOperationResult, String> {
    let options = translation_job::TranslationJobStaticPatchOperationOptions {
        artifact_root: k4_static_patch_artifact_root(local_data_dir, &job.job_id)?,
        game_root: PathBuf::from(&profile.canonical_installation_path),
        game_executable_path: profile
            .canonical_executable_path
            .as_ref()
            .map(PathBuf::from),
        target_language: target_language.to_string(),
    };
    translation_job::run_static_patch_artifact_operation_for_job(job, report, operation, &options)
        .map_err(translation_job_error)
}

#[cfg(test)]
fn run_static_patch_operation_for_job(
    cache: &TranslationCache,
    local_data_dir: &Path,
    job_id: &str,
    operation: &str,
) -> Result<translation_job::TranslationJobStaticPatchOperationResult, String> {
    let trimmed_job_id = normalize_k4_static_patch_job_id(job_id)?;
    let parsed_operation = parse_k4_static_patch_operation(operation)?;
    let (job, profile) = load_k4_static_patch_job_profile(cache, &trimmed_job_id)?;
    let report = scan_k4_static_patch_report(&profile, K4_STATIC_TARGET_LANGUAGE)?;
    let job = k4_patch_operation_job(cache, local_data_dir, &job.job_id, parsed_operation)?;
    run_static_patch_operation_with_job(
        local_data_dir,
        &profile,
        job,
        &report,
        parsed_operation,
        K4_STATIC_TARGET_LANGUAGE,
    )
}

#[derive(Debug, Clone, serde::Serialize)]
struct K4StaticPatchArtifactStatus {
    job: translation_job::TranslationJob,
    artifact_ready: bool,
    artifact_root: PathBuf,
    manifest_path: PathBuf,
    manifest: Option<translation_job::TranslationJobStaticArtifactManifest>,
    blockers: Vec<translation_job::TranslationJobBlocker>,
}

fn k4_artifact_matches_results(
    manifest: &translation_job::TranslationJobStaticArtifactManifest,
    accepted_results_fingerprint: &str,
) -> bool {
    manifest.accepted_results_fingerprint.as_deref() == Some(accepted_results_fingerprint)
}

/// Refuses a staged artifact built from other accepted results. A missing or unreadable
/// manifest is left to the patch operation, which reports it.
fn ensure_k4_artifact_current(
    cache: &TranslationCache,
    artifact_root: &Path,
    job: &translation_job::TranslationJob,
) -> Result<(), String> {
    let manifest_path = translation_job::static_artifact_manifest_path(artifact_root);
    let Ok(manifest) = translation_job::read_static_artifact_manifest(&manifest_path) else {
        return Ok(());
    };
    let fingerprint =
        translation_job::accepted_results_fingerprint(&k4_accepted_unit_results(cache, job)?);
    if k4_artifact_matches_results(&manifest, &fingerprint) {
        Ok(())
    } else {
        Err(format!(
            "{K4_ARTIFACT_OUTDATED_REASON} [K4_ARTIFACT_OUTDATED]"
        ))
    }
}

/// The job and the fingerprint of its current accepted results, read under one cache lock.
fn k4_artifact_status_inputs(
    cache: &TranslationCache,
    job_id: &str,
) -> Result<(translation_job::TranslationJob, String), String> {
    let (job, _) = load_k4_static_patch_job_profile(cache, job_id)?;
    let fingerprint =
        translation_job::accepted_results_fingerprint(&k4_accepted_unit_results(cache, &job)?);
    Ok((job, fingerprint))
}

/// `accepted_results_fingerprint` describes the job's current accepted results. A staged
/// artifact built from other results, or by a version that did not record them, is
/// outdated: applying it would leave out later translations and saved corrections.
fn k4_static_patch_artifact_status_for_job(
    local_data_dir: &Path,
    job: translation_job::TranslationJob,
    target_language: &str,
    accepted_results_fingerprint: &str,
) -> Result<K4StaticPatchArtifactStatus, String> {
    let artifact_root = k4_static_patch_artifact_root(local_data_dir, &job.job_id)?;
    let manifest_path = translation_job::static_artifact_manifest_path(&artifact_root);
    let manifest_or_blocker = match fs::metadata(&manifest_path) {
        Ok(_) => match translation_job::read_static_artifact_manifest(&manifest_path) {
            Ok(manifest) => Ok(manifest),
            Err(translation_job::TranslationJobError::Serialization(message)) => {
                Err(translation_job::static_patch_blocker(
                    "artifact_manifest_invalid",
                    &format!("Static patch artifact manifest is invalid: {message}"),
                ))
            }
            Err(err) => Err(translation_job::static_patch_blocker(
                "artifact_manifest_unreadable",
                &format!(
                    "Static patch artifact manifest could not be read: {}",
                    err.to_client_message()
                ),
            )),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(translation_job::static_patch_blocker(
                "artifact_manifest_missing",
                "No static patch artifact manifest exists for this job.",
            ))
        }
        Err(err) => Err(translation_job::static_patch_blocker(
            "artifact_manifest_unreadable",
            &format!("Static patch artifact manifest could not be read: {err}"),
        )),
    };
    let manifest = match manifest_or_blocker {
        Ok(manifest) => manifest,
        Err(blocker) => {
            return Ok(K4StaticPatchArtifactStatus {
                job,
                artifact_ready: false,
                artifact_root,
                manifest_path,
                manifest: None,
                blockers: vec![blocker],
            });
        }
    };
    let mut blockers = translation_job::static_artifact_status_blockers(
        &artifact_root,
        &manifest,
        &job,
        target_language,
    )
    .map_err(translation_job_error)?;
    if !k4_artifact_matches_results(&manifest, accepted_results_fingerprint) {
        blockers.push(translation_job::static_patch_blocker(
            "artifact_outdated",
            K4_ARTIFACT_OUTDATED_REASON,
        ));
    }
    Ok(K4StaticPatchArtifactStatus {
        job,
        artifact_ready: blockers.is_empty(),
        artifact_root,
        manifest_path,
        manifest: Some(manifest),
        blockers,
    })
}

#[tauri::command]
async fn get_k4_static_patch_artifact_status(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    job_id: String,
    target_language: Option<String>,
) -> Result<K4StaticPatchArtifactStatus, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let target_language = normalize_k4_target_language(target_language)?;
    let trimmed_job_id = normalize_k4_static_patch_job_id(&job_id)?;
    let (job, accepted_results_fingerprint) = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        k4_artifact_status_inputs(&cache, &trimmed_job_id)?
    };
    tokio::task::spawn_blocking(move || {
        k4_static_patch_artifact_status_for_job(
            &local_data_dir,
            job,
            &target_language,
            &accepted_results_fingerprint,
        )
    })
    .await
    .map_err(|_| {
        "Artifact status worker failed [STATIC_PATCH_ARTIFACT_STATUS_WORKER]".to_string()
    })?
}

/// Holds the game for one developer patch step, so the one-press install cannot change the
/// same game's files meanwhile.
fn claim_developer_patch_step<'a>(
    state: &'a AppState,
    profile_id: &str,
) -> Result<translation_install::DeveloperStepClaim<'a>, String> {
    state
        .translation_installs
        .claim_developer_step(profile_id)
        .ok_or_else(|| K4_INSTALL_RUNNING_MESSAGE.to_string())
}

#[tauri::command]
async fn build_static_patch_artifact(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    job_id: String,
    target_language: Option<String>,
) -> Result<translation_job::TranslationJobStaticArtifactBuildResult, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let target_language = normalize_k4_target_language(target_language)?;
    let trimmed_job_id = normalize_k4_static_patch_job_id(&job_id)?;
    let (job, profile) = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        load_k4_static_patch_job_profile(&cache, &trimmed_job_id)?
    };
    let _claim = claim_developer_patch_step(&state, &profile.profile_id)?;
    let target_language_for_scan = target_language.clone();
    let report = tokio::task::spawn_blocking(move || {
        scan_k4_static_patch_report(&profile, &target_language_for_scan)
    })
    .await
    .map_err(|_| "Static patch build worker failed [STATIC_PATCH_BUILD_WORKER]".to_string())??;
    build_static_patch_artifact_for_report(
        &state.cache,
        &local_data_dir,
        &job,
        &report,
        &target_language,
    )
}

#[tauri::command]
async fn run_static_patch_operation(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    job_id: String,
    operation: String,
    target_language: Option<String>,
) -> Result<translation_job::TranslationJobStaticPatchOperationResult, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let target_language = normalize_k4_target_language(target_language)?;
    let trimmed_job_id = normalize_k4_static_patch_job_id(&job_id)?;
    let parsed_operation = parse_k4_static_patch_operation(&operation)?;
    let (job, profile) = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        load_k4_static_patch_job_profile(&cache, &trimmed_job_id)?
    };
    let _claim = claim_developer_patch_step(&state, &profile.profile_id)?;
    let profile_for_scan = profile.clone();
    let target_language_for_scan = target_language.clone();
    let report = tokio::task::spawn_blocking(move || {
        scan_k4_static_patch_report(&profile_for_scan, &target_language_for_scan)
    })
    .await
    .map_err(|_| {
        "Static patch operation worker failed [STATIC_PATCH_OPERATION_WORKER]".to_string()
    })??;
    run_static_patch_operation_for_report(
        &state.cache,
        &local_data_dir,
        &profile,
        &job,
        &report,
        parsed_operation,
        &target_language,
    )
}

#[cfg(test)]
mod k4_static_pipeline_status_tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static K4_COMMAND_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn test_active_model() -> translator::model_catalog::ActiveModelSelection {
        translator::model_catalog::ActiveModelSelection {
            model_id: translator::runtime::DEFAULT_MODEL_ID.to_string(),
            display_name: translator::runtime::DEFAULT_MODEL_DISPLAY_NAME.to_string(),
            provider_id: "local-llama-cpp".to_string(),
            provider_kind: translator::model_catalog::ProviderKind::LocalLlamaCpp,
            source: translator::model_catalog::ActiveModelSelectionSource::Default,
            fallback_reason: None,
        }
    }

    fn runtime_not_loaded_status() -> translator::model_catalog::ModelRuntimeStatus {
        translator::model_catalog::ModelRuntimeStatus {
            active_model: test_active_model(),
            provider_id: "local-llama-cpp".to_string(),
            provider_kind: translator::model_catalog::ProviderKind::LocalLlamaCpp,
            installed_state: translator::model_catalog::ModelRuntimeInstalledState::Installed,
            active_state: translator::model_catalog::ModelRuntimeActiveState::Active,
            loaded_state: translator::model_catalog::ModelRuntimeLoadedState::NotLoaded,
            running_state: translator::model_catalog::ModelRuntimeRunningState::NotRunning,
            health_state: translator::model_catalog::ModelRuntimeHealthState::Unknown,
            provider_state: translator::model_catalog::ModelRuntimeProviderState::ProviderNotReady,
            status_detail:
                "Runtime files are installed, but no owned runtime process is loaded or running."
                    .to_string(),
            diagnostics: translator::model_catalog::ModelRuntimeDiagnostics {
                installation_state: translator::model_catalog::ModelInstallationState::Installed,
                active_model_verified_for_provider: true,
                owned_server_running: false,
                owned_server_identity_present: false,
                owned_server_model_matches_active: false,
                health_probe_attempted: false,
            },
            compute_backend: None,
        }
    }

    pub(super) fn temp_root(name: &str) -> PathBuf {
        let id = K4_COMMAND_TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "kotone_k4_command_{}_{}_{}",
            std::process::id(),
            id,
            name
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    pub(super) fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, content).expect("write fixture file");
    }

    fn readiness_report_fingerprint_for_tests(
        report: &source_capability::TranslationReadinessReport,
    ) -> String {
        translation_job::stable_readiness_report_fingerprint(report).expect("readiness fingerprint")
    }

    fn readiness_state_label_for_tests(
        state: source_capability::TranslationReadinessState,
    ) -> String {
        serde_json::to_value(state)
            .expect("readiness state json")
            .as_str()
            .expect("readiness state string")
            .to_string()
    }

    pub(super) fn profile_request(root: &Path) -> profiles::CreateGameProfileRequest {
        profiles::CreateGameProfileRequest {
            analysis_id: format!("analysis-{}", root.file_name().unwrap().to_string_lossy()),
            display_name: "K4 Command Fixture".to_string(),
            canonical_installation_path: root.to_string_lossy().to_string(),
            canonical_executable_path: None,
            executable_filename: None,
            engine: "renpy".to_string(),
            engine_confidence: "high".to_string(),
            safety_classification: "safe_offline".to_string(),
            capability_static_patch: "candidate".to_string(),
            capability_game_bridge: "manual_review".to_string(),
            capability_overlay: "available".to_string(),
            executable_architecture: None,
            executable_file_size: None,
            executable_last_modified_unix_secs: None,
            executable_sha256: None,
            preferred_delivery_mode: profiles::PreferredDeliveryMode::Auto,
            source_language_override: None,
            user_notes: None,
        }
    }

    fn create_profile_job_for_root(
        root: &Path,
    ) -> (
        translator::cache::TranslationCache,
        translation_job::TranslationJob,
        source_capability::TranslationReadinessReport,
    ) {
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"Hello there.\"\n    e \"Speaker line.\"\n",
        );
        create_job_for_profile_request(profile_request(root))
    }

    fn create_rpg_maker_profile_job_for_root(
        root: &Path,
    ) -> (
        translator::cache::TranslationCache,
        translation_job::TranslationJob,
        source_capability::TranslationReadinessReport,
    ) {
        write_file(
            &root.join("www/data/Map001.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Hello there."]},{"code":401,"parameters":["Please talk to the angel on the left."]}]}]}]}"#,
        );
        create_job_for_profile_request(profiles::CreateGameProfileRequest {
            engine: "RPG Maker".to_string(),
            ..profile_request(root)
        })
    }

    fn create_job_for_profile_request(
        request: profiles::CreateGameProfileRequest,
    ) -> (
        translator::cache::TranslationCache,
        translation_job::TranslationJob,
        source_capability::TranslationReadinessReport,
    ) {
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let profile = cache
            .create_game_profile(request)
            .expect("create profile")
            .profile;
        let (job, report) = create_ready_job(&cache, &profile);
        (cache, job, report)
    }

    /// Creates a job for the profile's current files, promoted to ready for translation.
    pub(super) fn create_ready_job(
        cache: &translator::cache::TranslationCache,
        profile: &profiles::GameProfile,
    ) -> (
        translation_job::TranslationJob,
        source_capability::TranslationReadinessReport,
    ) {
        let report =
            source_capability::scan_source_capability(profile).expect("scan source capability");
        let mut draft_report = report.clone();
        draft_report.readiness_state =
            source_capability::TranslationReadinessState::ReadyForProject;
        let draft = translation_project::draft_translation_project(&draft_report)
            .expect("draft translation");
        let job = cache
            .create_translation_job_from_project(&draft_report, &draft)
            .expect("create translation job");
        cache
            .execute_profile_test_sql(&format!(
                "UPDATE translation_jobs
                 SET job_state = 'ready_for_translation',
                     readiness_state = '{}',
                     readiness_report_fingerprint = '{}',
                     blockers_json = '[]'
                 WHERE job_id = '{}'",
                readiness_state_label_for_tests(report.readiness_state).replace('\'', "''"),
                readiness_report_fingerprint_for_tests(&report).replace('\'', "''"),
                job.job_id.replace('\'', "''")
            ))
            .expect("promote command fixture job state");
        (job, report)
    }

    fn sync_job_readiness_snapshot_for_tests(
        cache: &translator::cache::TranslationCache,
        job: &translation_job::TranslationJob,
    ) {
        let profile = cache
            .get_game_profile(&job.profile_id)
            .expect("get profile")
            .expect("profile exists");
        let report =
            source_capability::scan_source_capability(&profile).expect("scan current report");
        cache
            .execute_profile_test_sql(&format!(
                "UPDATE translation_jobs
                 SET readiness_state = '{}',
                     readiness_report_fingerprint = '{}'
                 WHERE job_id = '{}'",
                readiness_state_label_for_tests(report.readiness_state).replace('\'', "''"),
                readiness_report_fingerprint_for_tests(&report).replace('\'', "''"),
                job.job_id.replace('\'', "''")
            ))
            .expect("sync command fixture readiness snapshot");
    }

    const THAI_TEST_TRANSLATION: &str = "ข้อความแปลภาษาไทย";

    pub(super) fn accepted_results_for_job(
        job: &translation_job::TranslationJob,
    ) -> Vec<translation_job::TranslationJobUnitTranslationResult> {
        job.frozen_units
            .iter()
            .map(|unit| model_result_for_unit(unit, THAI_TEST_TRANSLATION))
            .collect()
    }

    /// Model output made of the given text followed by the unit's placeholder tokens
    /// in their original order.
    fn model_result_for_unit(
        unit: &translation_job::TranslationJobFrozenUnit,
        text: &str,
    ) -> translation_job::TranslationJobUnitTranslationResult {
        let tokens =
            token_validation::freeze_translation_unit(&translation_project::TranslationUnitDraft {
                unit_id: unit.unit_id.clone(),
                kind: translation_project::TranslationUnitKind::Narration,
                source_file: unit.source_file.clone(),
                line_number: unit.line_number,
                original_text: unit.original_text.clone(),
                speaker: None,
                source_fingerprint_sha256: unit.source_fingerprint_sha256.clone(),
            })
            .token_map
            .into_iter()
            .map(|entry| entry.token);
        let translated_output = std::iter::once(text.to_string())
            .chain(tokens)
            .collect::<Vec<_>>()
            .join(" ");
        let result = translation_job::translation_result_from_model_output(
            unit,
            translated_output,
            Some("k4-command-test".to_string()),
        );
        assert_eq!(
            result.state,
            translation_job::TranslationUnitTranslationState::Accepted
        );
        result
    }

    fn has_blocker(blockers: &[translation_job::TranslationJobBlocker], code: &str) -> bool {
        blockers.iter().any(|blocker| blocker.code == code)
    }

    fn artifact_destination(
        game_root: &Path,
        artifact: &translation_job::TranslationJobStaticArtifact,
    ) -> PathBuf {
        game_root.join(Path::new(
            &artifact.manifest.generated_files[0].relative_path,
        ))
    }

    fn write_artifact_manifest(
        artifact: &translation_job::TranslationJobStaticArtifact,
        manifest: &translation_job::TranslationJobStaticArtifactManifest,
    ) {
        write_file(
            &artifact.manifest_path,
            &format!(
                "{}\n",
                serde_json::to_string_pretty(manifest).expect("manifest json")
            ),
        );
    }

    #[test]
    fn k4_static_pipeline_status_is_read_only_and_honest_about_unverified_runtime() {
        let status = k4_static_pipeline_status();

        assert_eq!(status.overall_status, "blocked_model_runtime");
        assert_eq!(status.backend_status, "backend_tested");
        assert_eq!(status.real_ai_model_runtime, "not_proven");
        assert_eq!(status.real_game_e2e, "not_run_in_status_snapshot");
        assert_eq!(status.real_game_write, "guarded_operations_available");
        assert!(status
            .operations
            .iter()
            .all(|operation| operation.available_for_real_game));
        assert!(status
            .operations
            .iter()
            .all(|operation| operation.ui_action == "guarded_command"));
        assert!(status
            .operations
            .iter()
            .all(|operation| operation.backend_status == "backend_tested_guarded"));
        assert!(status.operations.iter().any(|operation| {
            operation.operation == "build"
                && operation.command_available
                && operation.command_name == "generate_k4_static_patch_artifact"
        }));
        assert!(status.operations.iter().any(|operation| {
            operation.operation == "apply" && operation.requires_confirmation
        }));
        assert!(status.operations.iter().any(|operation| {
            operation.operation == "remove" && operation.requires_confirmation
        }));
        assert!(status
            .blockers
            .iter()
            .any(|blocker| blocker.code == "real_model_runtime_not_proven"));
        assert!(!status
            .blockers
            .iter()
            .any(|blocker| blocker.code == "real_game_write_disabled_slice_11"));
        assert_eq!(status.model_runtime_gate.status, "blocked");
        assert!(status
            .model_runtime_gate
            .reasons
            .iter()
            .any(|reason| reason.code == "k3_generation_admission_denied"));
    }

    #[test]
    fn k4_model_gate_reports_blocked_when_k3_admission_denies() {
        let catalog = translator::model_catalog::list_model_catalog(Path::new("missing"));
        let runtime_status = runtime_not_loaded_status();
        let generation_admission =
            translator::model_catalog::generation_admission_status(&runtime_status);

        let gate = k4_model_runtime_gate_status(
            &catalog,
            &runtime_status,
            &generation_admission,
            K4_STATIC_TARGET_LANGUAGE,
        );

        assert_eq!(gate.status, "blocked");
        assert!(gate
            .reasons
            .iter()
            .any(|reason| reason.code == "k3_generation_admission_denied"));
    }

    #[test]
    fn k4_model_gate_includes_active_runtime_admission_and_limitation_details() {
        let catalog = translator::model_catalog::list_model_catalog(Path::new("missing"));
        let runtime_status = runtime_not_loaded_status();
        let generation_admission =
            translator::model_catalog::generation_admission_status(&runtime_status);

        let gate = k4_model_runtime_gate_status(
            &catalog,
            &runtime_status,
            &generation_admission,
            K4_STATIC_TARGET_LANGUAGE,
        );

        assert_eq!(gate.target_language, "th");
        assert_eq!(
            gate.active_model.model_id,
            translator::runtime::DEFAULT_MODEL_ID
        );
        assert_eq!(
            gate.runtime_status.loaded_state,
            translator::model_catalog::ModelRuntimeLoadedState::NotLoaded
        );
        assert_eq!(
            gate.generation_admission.decision,
            translator::model_catalog::GenerationAdmissionDecision::DeniedRuntimeNotLoaded
        );
        assert_eq!(
            gate.context_window_tokens,
            translator::runtime::DEFAULT_MODEL_CONTEXT_TOKENS
        );
        let default_model = catalog
            .iter()
            .find(|model| model.model_id == translator::runtime::DEFAULT_MODEL_ID)
            .expect("default model descriptor");
        assert_eq!(gate.limitations, default_model.known_limitations);
    }

    #[test]
    fn k4_static_patch_command_rejects_empty_and_unknown_job_id() {
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let app_data_dir = temp_root("empty_unknown_app_data");

        let empty = build_static_patch_artifact_for_job(&cache, &app_data_dir, "   ")
            .expect_err("empty job id is rejected");
        assert!(empty.contains("TRANSLATION_JOB_ID_EMPTY"));

        let unknown =
            build_static_patch_artifact_for_job(&cache, &app_data_dir, "job_0123456789abcdef")
                .expect_err("unknown job id is rejected");
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(unknown.contains("TRANSLATION_JOB_NOT_FOUND"));
    }

    #[test]
    fn k4_static_patch_command_rejects_unsupported_operation() {
        let root = temp_root("unsupported_operation");
        let app_data_dir = temp_root("unsupported_operation_app_data");
        let (cache, job, _report) = create_profile_job_for_root(&root);

        let err =
            run_static_patch_operation_for_job(&cache, &app_data_dir, &job.job_id, "rollback")
                .expect_err("unsupported operation is rejected");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(err.contains("STATIC_PATCH_OPERATION_UNSUPPORTED"));
    }

    #[test]
    fn k4_static_patch_build_command_returns_structured_blocker_without_accepted_units() {
        let root = temp_root("build_missing_units");
        let app_data_dir = temp_root("build_missing_units_app_data");
        let (cache, job, _report) = create_profile_job_for_root(&root);

        let result = build_static_patch_artifact_for_job(&cache, &app_data_dir, &job.job_id)
            .expect("build command returns result");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(!result.can_build);
        assert!(has_blocker(
            &result.blockers,
            "accepted_translation_units_unavailable"
        ));
        assert!(result.artifact.is_none());
    }

    #[test]
    fn k4_static_patch_command_blocks_source_and_readiness_drift() {
        let source_root = temp_root("source_drift");
        let source_app_data_dir = temp_root("source_drift_app_data");
        let (source_cache, source_job, _source_report) = create_profile_job_for_root(&source_root);
        let source_units = accepted_results_for_job(&source_job);
        let source_build = build_static_patch_artifact_for_job_with_unit_results(
            &source_cache,
            &source_app_data_dir,
            &source_job.job_id,
            &source_units,
        )
        .expect("build source drift artifact");
        assert!(source_build.can_build, "{source_build:#?}");
        let source_artifact = source_build.artifact.expect("source drift artifact");
        write_file(
            &source_root.join("game/script.rpy"),
            "label start:\n    \"Changed source.\"\n",
        );

        let source_result = run_static_patch_operation_for_job(
            &source_cache,
            &source_app_data_dir,
            &source_job.job_id,
            "dry_run",
        )
        .expect("source drift result");
        let source_destination = artifact_destination(&source_root, &source_artifact);
        assert_eq!(
            source_result.status,
            translation_job::TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(
            &source_result.blockers,
            "source_fingerprint_changed"
        ));
        assert!(!source_destination.exists());

        let readiness_root = temp_root("readiness_drift");
        let readiness_app_data_dir = temp_root("readiness_drift_app_data");
        let (readiness_cache, readiness_job, _readiness_report) =
            create_profile_job_for_root(&readiness_root);
        let readiness_units = accepted_results_for_job(&readiness_job);
        build_static_patch_artifact_for_job_with_unit_results(
            &readiness_cache,
            &readiness_app_data_dir,
            &readiness_job.job_id,
            &readiness_units,
        )
        .expect("build readiness drift artifact");
        write_file(
            &readiness_root.join("game/tl/th/script.rpy"),
            "translate th strings:\n    old \"Hello there.\"\n    new \"Hello there.\"\n",
        );

        let readiness_result = run_static_patch_operation_for_job(
            &readiness_cache,
            &readiness_app_data_dir,
            &readiness_job.job_id,
            "dry_run",
        )
        .expect("readiness drift result");
        let _ = fs::remove_dir_all(&source_root);
        let _ = fs::remove_dir_all(&source_app_data_dir);
        let _ = fs::remove_dir_all(&readiness_root);
        let _ = fs::remove_dir_all(&readiness_app_data_dir);

        assert_eq!(
            readiness_result.status,
            translation_job::TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(
            &readiness_result.blockers,
            "readiness_report_changed"
        ));
    }

    #[test]
    fn k4_static_patch_command_lifecycle_rescans_renpy_game_without_drift() {
        let root = temp_root("rescan_lifecycle");
        let app_data_dir = temp_root("rescan_lifecycle_app_data");
        let (cache, job, _report) = create_profile_job_for_root(&root);
        let profile = cache
            .get_game_profile(&job.profile_id)
            .expect("get profile")
            .expect("profile exists");
        let units = accepted_results_for_job(&job);
        let build = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &units,
        )
        .expect("build lifecycle artifact");
        assert!(build.can_build, "{build:#?}");
        let pre_apply_report = serde_json::to_string(
            &scan_k4_static_patch_report(&profile, K4_STATIC_TARGET_LANGUAGE)
                .expect("scan before apply"),
        )
        .expect("serialize report before apply");

        let run = |operation: &str| {
            run_static_patch_operation_for_job(&cache, &app_data_dir, &job.job_id, operation)
                .expect("lifecycle operation")
        };
        let dry_run = run("dry_run");
        let apply = run("apply");
        let verify = run("verify");
        let marker_after_verify = patch_marker_status_for_game_root(job.profile_id.clone(), &root)
            .expect("marker status after verify");
        let remove = run("remove");
        let post_remove_report = serde_json::to_string(
            &scan_k4_static_patch_report(&profile, K4_STATIC_TARGET_LANGUAGE)
                .expect("scan after remove"),
        )
        .expect("serialize report after remove");
        let tl_tree_exists = root.join("game/tl").exists();
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        use translation_job::TranslationJobStaticPatchOperationStatus as Status;
        assert_eq!(dry_run.status, Status::Ready, "{dry_run:#?}");
        assert_eq!(apply.status, Status::Applied, "{apply:#?}");
        assert_eq!(verify.status, Status::Verified, "{verify:#?}");
        assert_eq!(
            marker_after_verify.state, "current",
            "{marker_after_verify:#?}"
        );
        assert_eq!(remove.status, Status::Removed, "{remove:#?}");
        assert!(!tl_tree_exists);
        assert_eq!(post_remove_report, pre_apply_report);
    }

    #[test]
    fn k4_job_resume_uses_the_job_matching_the_current_source() {
        let root = temp_root("resume_matching_job");
        let (cache, original_job, _report) = create_profile_job_for_root(&root);
        let profile = cache
            .get_game_profile(&original_job.profile_id)
            .expect("get profile")
            .expect("profile exists");
        let prepare = || {
            let mut report =
                source_capability::scan_source_capability(&profile).expect("scan source");
            report.readiness_state = source_capability::TranslationReadinessState::ReadyForProject;
            let draft = translation_project::draft_translation_project(&report).expect("draft");
            create_or_resume_k4_job(&cache, &report, &draft).expect("create or resume job")
        };
        let script = root.join("game/script.rpy");
        let original_source = fs::read_to_string(&script).expect("read source");

        let resumed_before_change = prepare();
        write_file(&script, "label start:\n    \"Hello again.\"\n");
        let changed_source_job = prepare();
        write_file(&script, &original_source);
        let resumed_after_restore = prepare();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(resumed_before_change.job_id, original_job.job_id);
        assert_ne!(changed_source_job.job_id, original_job.job_id);
        assert_eq!(resumed_after_restore.job_id, original_job.job_id);
    }

    fn rpg_maker_map(lines: &[&str]) -> String {
        let list = lines
            .iter()
            .flat_map(|line| {
                [
                    serde_json::json!({"code": 101, "parameters": ["", 0, 0, 2]}),
                    serde_json::json!({"code": 401, "parameters": [line]}),
                ]
            })
            .collect::<Vec<_>>();
        serde_json::json!({"events": [null, {"pages": [{"list": list}]}]}).to_string()
    }

    /// The job and the saved results Start translation begins with for the game's current files.
    fn prepare_job_of(
        cache: &translator::cache::TranslationCache,
        profile_id: &str,
        corrections: &HashMap<String, String>,
    ) -> (
        translation_job::TranslationJob,
        Vec<translation_job::TranslationJobUnitTranslationResult>,
    ) {
        let profile = cache
            .get_game_profile(profile_id)
            .expect("get profile")
            .expect("profile exists");
        let report = source_capability::scan_source_capability(&profile).expect("scan source");
        let draft = translation_project::draft_translation_project(&report).expect("draft");
        prepare_k4_job(cache, &report, &draft, corrections).expect("prepare job")
    }

    fn rpg_maker_game(
        root: &Path,
        lines: &[&str],
    ) -> (translator::cache::TranslationCache, String) {
        write_file(&root.join("www/data/Map001.json"), &rpg_maker_map(lines));
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let profile_id = cache
            .create_game_profile(profiles::CreateGameProfileRequest {
                engine: "rpg_maker".to_string(),
                ..profile_request(root)
            })
            .expect("create profile")
            .profile
            .profile_id;
        (cache, profile_id)
    }

    /// Each translated line of `results` in source order, as "source=translation".
    fn translated_lines(
        job: &translation_job::TranslationJob,
        results: &[translation_job::TranslationJobUnitTranslationResult],
    ) -> Vec<String> {
        k4_units_in_source_order(&job.frozen_units)
            .into_iter()
            .filter_map(|unit| {
                let result = results
                    .iter()
                    .find(|result| result.unit_id == unit.unit_id)?;
                Some(format!(
                    "{}={}",
                    unit.original_text,
                    result.accepted_text.as_deref()?
                ))
            })
            .collect()
    }

    #[test]
    fn a_renamed_checked_again_or_moved_game_keeps_its_translation() {
        let root = temp_root("keeps_translation");
        let (cache, profile_id) = rpg_maker_game(&root, &["Hello there.", "Good night."]);
        let no_corrections = HashMap::new();
        let (job, _) = prepare_job_of(&cache, &profile_id, &no_corrections);
        cache
            .upsert_translation_job_unit_results(&job.job_id, &accepted_results_for_job(&job))
            .expect("save translated lines");
        let expect_same_job = |step: &str| {
            let (same_job, results) = prepare_job_of(&cache, &profile_id, &no_corrections);
            assert_eq!(same_job.job_id, job.job_id, "{step}");
            assert_eq!(results.len(), 2, "{step}");
        };

        let renamed = cache
            .update_game_profile(profiles::UpdateGameProfileRequest {
                profile_id: profile_id.clone(),
                expected_revision: 1,
                display_name: Some("A Better Name".to_string()),
                preferred_delivery_mode: None,
                source_language_override: None,
                user_notes: None,
            })
            .expect("rename the game")
            .profile;
        expect_same_job("renamed");
        let relink = |revision: u64, folder: &Path, analysis: &str| {
            cache
                .relink_game_profile(profiles::RelinkGameProfileRequest {
                    profile_id: profile_id.clone(),
                    expected_revision: revision,
                    target: profiles::CreateGameProfileRequest {
                        engine: "rpg_maker".to_string(),
                        analysis_id: analysis.to_string(),
                        executable_sha256: Some(format!("program of {analysis}")),
                        ..profile_request(folder)
                    },
                })
                .expect("relink the game")
                .profile
                .revision
        };
        let revision = relink(renamed.revision, &root, "checked-again");
        expect_same_job("checked again");
        let moved = root.with_extension("moved");
        fs::rename(&root, &moved).expect("move the game");
        relink(revision, &moved, "moved");
        expect_same_job("moved");
        let _ = fs::remove_dir_all(&moved);
    }

    #[test]
    fn an_updated_game_translates_only_its_new_lines_and_going_back_restores_its_job() {
        let root = temp_root("updated_game");
        let old_lines = [
            "Hello there.",
            "Yes, of course.",
            "Yes, of course.",
            "Bye now.",
        ];
        let (cache, profile_id) = rpg_maker_game(&root, &old_lines);
        let no_corrections = HashMap::new();
        let (old_job, _) = prepare_job_of(&cache, &profile_id, &no_corrections);
        let old_results = k4_units_in_source_order(&old_job.frozen_units)
            .into_iter()
            .zip(["สวัสดี", "ได้สิ", "แน่นอน", "ลาก่อนนะ"])
            .map(|(unit, text)| model_result_for_unit(unit, text))
            .collect::<Vec<_>>();
        cache
            .upsert_translation_job_unit_results(&old_job.job_id, &old_results)
            .expect("save translated lines");

        write_file(
            &root.join("www/data/Map001.json"),
            &rpg_maker_map(&["A new line here.", "Yes, of course.", "Yes, of course."]),
        );
        write_file(
            &root.join("www/data/Map002.json"),
            &rpg_maker_map(&["Hello there."]),
        );
        let (new_job, carried) = prepare_job_of(&cache, &profile_id, &no_corrections);
        let corrected = HashMap::from([("Hello there.".to_string(), "หวัดดี".to_string())]);
        let latest = |cache: &translator::cache::TranslationCache| {
            let jobs = cache
                .list_translation_jobs(Some(&profile_id))
                .expect("list jobs");
            (jobs[0].job_id.clone(), jobs[1].job_state)
        };
        let after_update = latest(&cache);
        let units = k4_carried_over_results(
            &new_job.frozen_units,
            &[(old_job.clone(), old_results)],
            &corrected,
        );
        write_file(
            &root.join("www/data/Map001.json"),
            &rpg_maker_map(&old_lines),
        );
        fs::remove_file(root.join("www/data/Map002.json")).expect("undo the update");
        let (restored_job, restored) = prepare_job_of(&cache, &profile_id, &no_corrections);
        let after_restore = latest(&cache);
        let _ = fs::remove_dir_all(&root);

        assert_ne!(new_job.job_id, old_job.job_id);
        assert_eq!(
            translated_lines(&new_job, &carried),
            [
                "Yes, of course.=ได้สิ",
                "Yes, of course.=แน่นอน",
                "Hello there.=สวัสดี"
            ],
            "repeated lines keep their order, a moved line is found, the new line is left"
        );
        assert_eq!(
            translated_lines(&new_job, &units),
            ["Yes, of course.=ได้สิ", "Yes, of course.=แน่นอน"],
            "a line the user corrected is not taken from an earlier job"
        );
        assert_eq!(restored_job.job_id, old_job.job_id);
        assert_eq!(
            restored_job.job_state,
            translation_job::TranslationJobState::ReadyForTranslation
        );
        assert_eq!(restored.len(), 4);
        let stale = translation_job::TranslationJobState::StaleSourceChanged;
        assert_eq!(after_update, (new_job.job_id.clone(), stale));
        assert_eq!(after_restore, (old_job.job_id.clone(), stale));
    }

    #[test]
    fn k4_generation_is_refused_while_a_patch_is_applied() {
        let root = temp_root("generation_patch_applied");
        let app_data_dir = temp_root("generation_patch_applied_app_data");
        let (cache, job, _report) = create_profile_job_for_root(&root);
        let build = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &accepted_results_for_job(&job),
        )
        .expect("build artifact");
        assert!(build.can_build, "{build:#?}");
        let run = |operation: &str| {
            run_static_patch_operation_for_job(&cache, &app_data_dir, &job.job_id, operation)
                .expect("patch operation")
        };

        let before_apply = ensure_no_applied_k4_patch(&root);
        run("apply");
        let after_apply = ensure_no_applied_k4_patch(&root);
        run("verify");
        let after_verify = ensure_no_applied_k4_patch(&root);
        run("remove");
        let after_remove = ensure_no_applied_k4_patch(&root);
        write_file(
            &translation_job::static_patch_game_marker_path(&root),
            "not a marker",
        );
        let unreadable_marker = ensure_no_applied_k4_patch(&root);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert_eq!(before_apply, Ok(()));
        for blocked in [after_apply, after_verify] {
            let error = blocked.expect_err("generation must be refused");
            assert!(error.contains("[K4_PATCH_STILL_APPLIED]"), "{error}");
            assert!(error.contains(&job.job_id), "{error}");
        }
        assert_eq!(after_remove, Ok(()));
        assert!(unreadable_marker
            .expect_err("unreadable marker must refuse generation")
            .contains("[K4_GAME_MARKER_UNREADABLE]"));
    }

    #[test]
    fn k4_static_patch_command_preserves_path_ownership_and_hash_blockers() {
        let escape_root = temp_root("path_escape");
        let escape_app_data_dir = temp_root("path_escape_app_data");
        let (escape_cache, escape_job, _escape_report) = create_profile_job_for_root(&escape_root);
        let escape_units = accepted_results_for_job(&escape_job);
        let escape_build = build_static_patch_artifact_for_job_with_unit_results(
            &escape_cache,
            &escape_app_data_dir,
            &escape_job.job_id,
            &escape_units,
        )
        .expect("build path escape artifact");
        assert!(escape_build.can_build, "{escape_build:#?}");
        let escape_artifact = escape_build.artifact.expect("path escape artifact");
        let mut escape_manifest = escape_artifact.manifest.clone();
        escape_manifest.generated_files[0].relative_path = "../escape.rpy".to_string();
        write_artifact_manifest(&escape_artifact, &escape_manifest);

        let escape_result = run_static_patch_operation_for_job(
            &escape_cache,
            &escape_app_data_dir,
            &escape_job.job_id,
            "apply",
        )
        .expect("path escape operation");
        assert_eq!(
            escape_result.status,
            translation_job::TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(
            has_blocker(&escape_result.blockers, "manifest_generated_path_invalid"),
            "{escape_result:#?}"
        );
        assert!(!escape_root.join("escape.rpy").exists());

        let conflict_root = temp_root("non_owned_conflict");
        let conflict_app_data_dir = temp_root("non_owned_conflict_app_data");
        let (conflict_cache, conflict_job, _conflict_report) =
            create_profile_job_for_root(&conflict_root);
        let conflict_destination = conflict_root.join(format!(
            "game/tl/th/kotone_static_patch_{}.rpy",
            conflict_job.job_id
        ));
        write_file(&conflict_destination, "manual translation content");
        sync_job_readiness_snapshot_for_tests(&conflict_cache, &conflict_job);
        let conflict_units = accepted_results_for_job(&conflict_job);
        let conflict_artifact = build_static_patch_artifact_for_job_with_unit_results(
            &conflict_cache,
            &conflict_app_data_dir,
            &conflict_job.job_id,
            &conflict_units,
        )
        .expect("build conflict artifact")
        .artifact
        .expect("conflict artifact");
        assert_eq!(
            conflict_destination,
            artifact_destination(&conflict_root, &conflict_artifact)
        );
        let conflict_result = run_static_patch_operation_for_job(
            &conflict_cache,
            &conflict_app_data_dir,
            &conflict_job.job_id,
            "apply",
        )
        .expect("conflict operation");
        assert_eq!(
            conflict_result.status,
            translation_job::TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(
            has_blocker(&conflict_result.blockers, "destination_conflict_unowned"),
            "{conflict_result:#?}"
        );
        assert_eq!(
            fs::read_to_string(&conflict_destination).expect("read conflict destination"),
            "manual translation content"
        );

        let hash_root = temp_root("hash_mismatch");
        let hash_app_data_dir = temp_root("hash_mismatch_app_data");
        let (hash_cache, hash_job, _hash_report) = create_profile_job_for_root(&hash_root);
        let hash_units = accepted_results_for_job(&hash_job);
        let hash_artifact = build_static_patch_artifact_for_job_with_unit_results(
            &hash_cache,
            &hash_app_data_dir,
            &hash_job.job_id,
            &hash_units,
        )
        .expect("build hash artifact")
        .artifact
        .expect("hash artifact");
        write_file(&hash_artifact.artifact_path, "tampered staged artifact");
        let hash_result = run_static_patch_operation_for_job(
            &hash_cache,
            &hash_app_data_dir,
            &hash_job.job_id,
            "dry_run",
        )
        .expect("hash operation");
        let _ = fs::remove_dir_all(&escape_root);
        let _ = fs::remove_dir_all(&escape_app_data_dir);
        let _ = fs::remove_dir_all(&conflict_root);
        let _ = fs::remove_dir_all(&conflict_app_data_dir);
        let _ = fs::remove_dir_all(&hash_root);
        let _ = fs::remove_dir_all(&hash_app_data_dir);

        assert_eq!(
            hash_result.status,
            translation_job::TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&hash_result.blockers, "artifact_hash_mismatch"));
    }

    fn artifact_status(
        cache: &translator::cache::TranslationCache,
        app_data_dir: &Path,
        job_id: &str,
    ) -> K4StaticPatchArtifactStatus {
        let (job, accepted_results_fingerprint) =
            k4_artifact_status_inputs(cache, job_id).expect("artifact status inputs");
        k4_static_patch_artifact_status_for_job(
            app_data_dir,
            job,
            K4_STATIC_TARGET_LANGUAGE,
            &accepted_results_fingerprint,
        )
        .expect("artifact status")
    }

    #[test]
    fn k4_artifact_status_recovers_ready_artifact_from_temp_fixture() {
        let root = temp_root("artifact_status_ready");
        let app_data_dir = temp_root("artifact_status_ready_app_data");
        let (cache, job, _report) = create_profile_job_for_root(&root);
        let unit_results = accepted_results_for_job(&job);
        let artifact = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &unit_results,
        )
        .expect("build ready artifact fixture")
        .artifact
        .expect("ready artifact");
        let status = artifact_status(&cache, &app_data_dir, &job.job_id);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(status.artifact_ready, "{status:#?}");
        assert_eq!(status.artifact_root, artifact.output_root);
        assert_eq!(
            status
                .manifest
                .as_ref()
                .map(|manifest| &manifest.artifact_id),
            Some(&artifact.manifest.artifact_id)
        );
        assert!(status.blockers.is_empty(), "{status:#?}");
    }

    #[test]
    fn k4_artifact_status_rejects_manifest_with_foreign_ownership_marker() {
        let root = temp_root("artifact_status_foreign_ownership");
        let app_data_dir = temp_root("artifact_status_foreign_ownership_app_data");
        let (cache, job, _report) = create_profile_job_for_root(&root);
        let unit_results = accepted_results_for_job(&job);
        let artifact = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &unit_results,
        )
        .expect("build foreign ownership fixture")
        .artifact
        .expect("foreign ownership artifact");
        let mut manifest = artifact.manifest.clone();
        manifest.ownership_marker = "not_kotone".to_string();
        write_artifact_manifest(&artifact, &manifest);
        let status = artifact_status(&cache, &app_data_dir, &job.job_id);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(!status.artifact_ready, "{status:#?}");
        assert!(
            has_blocker(&status.blockers, "manifest_ownership_invalid"),
            "{status:#?}"
        );
    }

    #[test]
    fn k4_artifact_status_rejects_manifest_with_unsupported_ownership_version() {
        let root = temp_root("artifact_status_unsupported_ownership_version");
        let app_data_dir = temp_root("artifact_status_unsupported_ownership_version_app_data");
        let (cache, job, _report) = create_profile_job_for_root(&root);
        let unit_results = accepted_results_for_job(&job);
        let artifact = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &unit_results,
        )
        .expect("build unsupported ownership version fixture")
        .artifact
        .expect("unsupported ownership version artifact");
        let mut manifest = artifact.manifest.clone();
        manifest.ownership_version = "unrecognized-version".to_string();
        write_artifact_manifest(&artifact, &manifest);
        let status = artifact_status(&cache, &app_data_dir, &job.job_id);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(!status.artifact_ready, "{status:#?}");
        assert!(
            has_blocker(&status.blockers, "manifest_ownership_invalid"),
            "{status:#?}"
        );
    }

    fn rejected_result_for_unit(
        unit: &translation_job::TranslationJobFrozenUnit,
    ) -> translation_job::TranslationJobUnitTranslationResult {
        let rejection = token_validation::ModelOutputRejection::NotTargetScript;
        translation_job::translation_result_from_provider_failure(
            unit,
            rejection.code(),
            rejection.message(),
        )
    }

    #[test]
    fn k4_build_patches_accepted_lines_and_keeps_source_text_for_rejected_lines() {
        let root = temp_root("partial_build");
        let app_data_dir = temp_root("partial_build_app_data");
        let (cache, job, _report) = create_rpg_maker_profile_job_for_root(&root);
        assert_eq!(job.frozen_units.len(), 2);
        let unit_results = vec![
            model_result_for_unit(&job.frozen_units[0], "สวัสดีทุกคน"),
            rejected_result_for_unit(&job.frozen_units[1]),
        ];

        let build = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &unit_results,
        )
        .expect("partial build returns a result");
        let staged = build
            .artifact
            .as_ref()
            .map(|artifact| fs::read_to_string(&artifact.artifact_path).expect("read staged"));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(build.can_build, "{build:#?}");
        assert!(build.blockers.is_empty(), "{build:#?}");
        let staged = staged.expect("staged RPG Maker artifact");
        assert!(staged.contains("สวัสดีทุกคน"), "{staged}");
        assert!(!staged.contains("Hello there."), "{staged}");
        assert!(
            staged.contains("Please talk to the angel on the left."),
            "{staged}"
        );
        assert_eq!(
            k4_generation_unit_counts(&k4_frozen_text_by_unit(&job), &unit_results),
            (1, 1, 0)
        );
    }

    const CORRECTION_FIXTURE_MAP: &str = r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["\\C[2]Hello there.\\C[0]"]},{"code":401,"parameters":["Please talk to the angel on the left."]},{"code":401,"parameters":["\\C[2]Hello there.\\C[0]"]}]}]}]}"#;
    const CORRECTION_SOURCE: &str = "\\C[2]Hello there.\\C[0]";
    const CORRECTION_TEXT: &str = "\\C[2]สวัสดีครับ\\C[0]";

    fn create_correction_profile(
        cache: &translator::cache::TranslationCache,
        root: &Path,
    ) -> profiles::GameProfile {
        write_file(&root.join("www/data/Map001.json"), CORRECTION_FIXTURE_MAP);
        cache
            .create_game_profile(profiles::CreateGameProfileRequest {
                engine: "RPG Maker".to_string(),
                ..profile_request(root)
            })
            .expect("create profile")
            .profile
    }

    fn correction_request(
        profile_id: &str,
        source: &str,
        corrected: &str,
    ) -> ManualCorrectionRequest {
        ManualCorrectionRequest {
            profile_id: profile_id.to_string(),
            source_text: source.to_string(),
            corrected_text: corrected.to_string(),
        }
    }

    fn persisted_result(
        cache: &translator::cache::TranslationCache,
        job_id: &str,
        unit_id: &str,
    ) -> Option<translation_job::TranslationJobUnitTranslationResult> {
        cache
            .list_translation_job_unit_results(job_id)
            .expect("list results")
            .into_iter()
            .find(|result| result.unit_id == unit_id)
    }

    fn matching_unit_ids(job: &translation_job::TranslationJob) -> Vec<String> {
        job.frozen_units
            .iter()
            .filter(|unit| unit.original_text == CORRECTION_SOURCE)
            .map(|unit| unit.unit_id.clone())
            .collect()
    }

    #[test]
    fn manual_correction_updates_matching_lines_of_the_latest_job_of_that_game_only() {
        let root_a = temp_root("correction_game_a");
        let root_b = temp_root("correction_game_b");
        let app_data_dir = temp_root("correction_app_data");
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let profile_a = create_correction_profile(&cache, &root_a);
        let profile_b = create_correction_profile(&cache, &root_b);
        let (older_job_a, _) = create_ready_job(&cache, &profile_a);
        cache
            .execute_profile_test_sql(&format!(
                "UPDATE translation_jobs SET created_at = '2000-01-01 00:00:00' WHERE job_id = '{}'",
                older_job_a.job_id
            ))
            .expect("age the older job");
        write_file(
            &root_a.join("www/data/Map002.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["A new map line."]}]}]}]}"#,
        );
        let (latest_job_a, _) = create_ready_job(&cache, &profile_a);
        let (job_b, _) = create_ready_job(&cache, &profile_b);
        assert_ne!(older_job_a.job_id, latest_job_a.job_id);
        let model_results_b = job_b
            .frozen_units
            .iter()
            .map(|unit| model_result_for_unit(unit, "สวัสดีจากเกมอื่น"))
            .collect::<Vec<_>>();
        cache
            .upsert_translation_job_unit_results(&job_b.job_id, &model_results_b)
            .expect("translate game B");
        let corrected_unit_ids = matching_unit_ids(&latest_job_a);
        assert_eq!(corrected_unit_ids.len(), 2, "{latest_job_a:#?}");

        let result = save_manual_correction_in_cache(
            &cache,
            &correction_request(
                &profile_a.profile_id,
                &format!("  {CORRECTION_SOURCE} "),
                CORRECTION_TEXT,
            ),
        )
        .expect("save correction");

        assert_eq!(
            result,
            ManualCorrectionResult {
                stored: true,
                updated_units: 2,
                rejected: Vec::new(),
            }
        );
        let frozen_text_by_unit = k4_frozen_text_by_unit(&latest_job_a);
        for unit_id in &corrected_unit_ids {
            let corrected = persisted_result(&cache, &latest_job_a.job_id, unit_id)
                .expect("corrected result is persisted");
            assert!(k4_generation_result_is_accepted(
                &frozen_text_by_unit,
                &corrected
            ));
            assert_eq!(corrected.accepted_text.as_deref(), Some(CORRECTION_TEXT));
            assert_eq!(corrected.model_id.as_deref(), Some("user_correction"));
            assert_eq!(corrected.prompt_version, None);
        }
        assert!(
            cache
                .list_translation_job_unit_results(&older_job_a.job_id)
                .expect("older job results")
                .is_empty(),
            "an older job of the same game is not changed"
        );
        assert_eq!(
            cache
                .list_translation_job_unit_results(&job_b.job_id)
                .expect("game B results"),
            model_results_b,
            "another game with the same line is not changed"
        );
        assert_eq!(
            cache
                .list_profile_manual_corrections(&profile_a.profile_id)
                .expect("corrections"),
            HashMap::from([(CORRECTION_SOURCE.to_string(), CORRECTION_TEXT.to_string())])
        );
        assert!(cache
            .list_profile_manual_corrections(&profile_b.profile_id)
            .expect("corrections")
            .is_empty());

        assert_eq!(cache.clear_legacy_translation_cache().expect("clear"), 0);
        assert_eq!(
            cache
                .list_profile_manual_corrections(&profile_a.profile_id)
                .expect("corrections after clear")
                .len(),
            1,
            "clearing the cache keeps corrections"
        );
        let build =
            build_static_patch_artifact_for_job(&cache, &app_data_dir, &latest_job_a.job_id)
                .expect("build with corrections");
        let staged = build
            .artifact
            .as_ref()
            .map(|artifact| fs::read_to_string(&artifact.artifact_path).expect("read staged"));
        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
        let _ = fs::remove_dir_all(&app_data_dir);
        assert!(build.can_build, "{build:#?}");
        let staged = staged.expect("staged artifact");
        assert!(staged.contains("สวัสดีครับ"), "{staged}");
        assert!(!staged.contains("Hello there."), "{staged}");
    }

    #[test]
    fn manual_correction_failing_the_shared_checks_is_reported_and_changes_nothing() {
        let root = temp_root("correction_rejected");
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let profile = create_correction_profile(&cache, &root);
        let (job, _) = create_ready_job(&cache, &profile);
        let model_results = accepted_results_for_job(&job);
        cache
            .upsert_translation_job_unit_results(&job.job_id, &model_results)
            .expect("translate");

        let without_codes = save_manual_correction_in_cache(
            &cache,
            &correction_request(&profile.profile_id, CORRECTION_SOURCE, "สวัสดีครับ"),
        )
        .expect("a rejected correction is still saved");
        let latin = save_manual_correction_in_cache(
            &cache,
            &correction_request(
                &profile.profile_id,
                CORRECTION_SOURCE,
                "\\C[2]Hi there.\\C[0]",
            ),
        )
        .expect("a rejected correction is still saved");
        let empty = save_manual_correction_in_cache(
            &cache,
            &correction_request(&profile.profile_id, CORRECTION_SOURCE, "   "),
        );
        let unknown_game = save_manual_correction_in_cache(
            &cache,
            &correction_request("missing-profile", CORRECTION_SOURCE, CORRECTION_TEXT),
        );
        let persisted = cache
            .list_translation_job_unit_results(&job.job_id)
            .expect("results");
        let _ = fs::remove_dir_all(&root);

        let expected_ids = matching_unit_ids(&job);
        let tokens_message = token_validation::ModelOutputRejection::TokensMismatch.message();
        assert_eq!(without_codes.updated_units, 0);
        assert_eq!(
            without_codes.rejected,
            expected_ids
                .iter()
                .map(|unit_id| ManualCorrectionRejection {
                    unit_id: unit_id.clone(),
                    reason: tokens_message.to_string(),
                })
                .collect::<Vec<_>>()
        );
        assert_eq!(latin.updated_units, 0);
        assert!(latin.rejected.iter().all(|rejection| rejection.reason
            == token_validation::ModelOutputRejection::NotTargetScript.message()));
        assert_eq!(latin.rejected.len(), 2);
        assert!(empty.is_err());
        assert!(unknown_game.is_err());
        assert_eq!(
            persisted, model_results,
            "rejected corrections change no line"
        );
    }

    #[test]
    fn k4_artifact_is_outdated_after_a_correction_until_the_patch_is_rebuilt() {
        let root = temp_root("correction_outdated_artifact");
        let app_data_dir = temp_root("correction_outdated_artifact_app_data");
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let profile = create_correction_profile(&cache, &root);
        let (job, _) = create_ready_job(&cache, &profile);
        build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &accepted_results_for_job(&job),
        )
        .expect("build")
        .artifact
        .expect("artifact");
        let built = artifact_status(&cache, &app_data_dir, &job.job_id);

        let correction = save_manual_correction_in_cache(
            &cache,
            &correction_request(&profile.profile_id, CORRECTION_SOURCE, CORRECTION_TEXT),
        )
        .expect("save correction");
        let corrected = artifact_status(&cache, &app_data_dir, &job.job_id);
        let operation = |operation: &str| {
            run_static_patch_operation_for_job(&cache, &app_data_dir, &job.job_id, operation)
        };
        let outdated_dry_run = operation("dry_run");
        let outdated_apply = operation("apply");
        let still_unpatched = ensure_no_applied_k4_patch(&root);

        let rebuilt = build_static_patch_artifact_for_job(&cache, &app_data_dir, &job.job_id)
            .expect("rebuild")
            .artifact
            .expect("rebuilt artifact");
        let staged = fs::read_to_string(&rebuilt.artifact_path).expect("read staged");
        let after_rebuild = artifact_status(&cache, &app_data_dir, &job.job_id);
        let rebuilt_dry_run = operation("dry_run").expect("dry-run of the rebuilt patch");

        let mut earlier_version_manifest = rebuilt.manifest.clone();
        earlier_version_manifest.accepted_results_fingerprint = None;
        write_artifact_manifest(&rebuilt, &earlier_version_manifest);
        let earlier_version = artifact_status(&cache, &app_data_dir, &job.job_id);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(built.artifact_ready, "{built:#?}");
        assert_eq!(correction.updated_units, 2);
        assert!(!corrected.artifact_ready, "{corrected:#?}");
        assert_eq!(
            corrected
                .blockers
                .iter()
                .map(|blocker| blocker.code.as_str())
                .collect::<Vec<_>>(),
            vec!["artifact_outdated"]
        );
        for refused in [outdated_dry_run, outdated_apply] {
            assert_eq!(
                refused.expect_err("an outdated patch is not dry-run or applied"),
                format!("{K4_ARTIFACT_OUTDATED_REASON} [K4_ARTIFACT_OUTDATED]")
            );
        }
        assert_eq!(still_unpatched, Ok(()));
        assert!(after_rebuild.artifact_ready, "{after_rebuild:#?}");
        assert_eq!(
            rebuilt_dry_run.status,
            translation_job::TranslationJobStaticPatchOperationStatus::Ready,
            "{rebuilt_dry_run:#?}"
        );
        assert!(staged.contains("สวัสดีครับ"), "{staged}");
        assert!(
            !earlier_version.artifact_ready
                && has_blocker(&earlier_version.blockers, "artifact_outdated"),
            "a manifest that never recorded its results is not trusted: {earlier_version:#?}"
        );
    }

    #[test]
    fn k4_applied_patch_stays_removable_after_a_correction_outdates_its_artifact() {
        let root = temp_root("correction_applied_patch");
        let app_data_dir = temp_root("correction_applied_patch_app_data");
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let profile = create_correction_profile(&cache, &root);
        let (job, _) = create_ready_job(&cache, &profile);
        build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &accepted_results_for_job(&job),
        )
        .expect("build");
        let run = |operation: &str| {
            run_static_patch_operation_for_job(&cache, &app_data_dir, &job.job_id, operation)
                .expect("patch operation")
        };
        let dry_run = run("dry_run");
        let apply = run("apply");

        let correction = save_manual_correction_in_cache(
            &cache,
            &correction_request(&profile.profile_id, CORRECTION_SOURCE, CORRECTION_TEXT),
        )
        .expect("save correction");
        let outdated = artifact_status(&cache, &app_data_dir, &job.job_id);
        let verify = run("verify");
        let remove = run("remove");
        let still_applied = ensure_no_applied_k4_patch(&root);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        use translation_job::TranslationJobStaticPatchOperationStatus as Status;
        assert_eq!(dry_run.status, Status::Ready, "{dry_run:#?}");
        assert_eq!(apply.status, Status::Applied, "{apply:#?}");
        assert_eq!(correction.updated_units, 2);
        assert!(has_blocker(&outdated.blockers, "artifact_outdated"));
        assert_eq!(verify.status, Status::Verified, "{verify:#?}");
        assert_eq!(remove.status, Status::Removed, "{remove:#?}");
        assert_eq!(still_applied, Ok(()));
    }

    #[test]
    fn k4_generation_applies_saved_corrections_only_to_lines_without_a_result() {
        let root = temp_root("correction_generation");
        let cache = translator::cache::TranslationCache::new_in_memory().expect("cache");
        let profile = create_correction_profile(&cache, &root);
        let (job, _) = create_ready_job(&cache, &profile);
        let _ = fs::remove_dir_all(&root);
        let units = job.frozen_units.iter().collect::<Vec<_>>();
        let matching = matching_unit_ids(&job);
        let already_accepted = model_result_for_unit(
            units
                .iter()
                .find(|unit| unit.unit_id == matching[0])
                .expect("first matching unit"),
            "แปลไว้แล้ว",
        );
        let accepted_result_by_unit =
            HashMap::from([(already_accepted.unit_id.clone(), already_accepted)]);

        let applied = k4_manual_correction_results(
            &units,
            &accepted_result_by_unit,
            &HashMap::from([
                (CORRECTION_SOURCE.to_string(), CORRECTION_TEXT.to_string()),
                (
                    "Please talk to the angel on the left.".to_string(),
                    "Please talk to the angel.".to_string(),
                ),
            ]),
        );

        assert_eq!(applied.len(), 1, "{applied:#?}");
        assert_eq!(applied[0].unit_id, matching[1]);
        assert_eq!(applied[0].model_id.as_deref(), Some("user_correction"));
        assert_eq!(applied[0].prompt_version, None);
        assert_eq!(applied[0].accepted_text.as_deref(), Some(CORRECTION_TEXT));
    }

    #[test]
    fn k4_build_without_accepted_lines_returns_one_blocker_instead_of_an_error() {
        let root = temp_root("all_rejected_build");
        let app_data_dir = temp_root("all_rejected_build_app_data");
        let (cache, job, _report) = create_rpg_maker_profile_job_for_root(&root);
        let unit_results = job
            .frozen_units
            .iter()
            .map(rejected_result_for_unit)
            .collect::<Vec<_>>();

        let build = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &unit_results,
        )
        .expect("an all-rejected build returns a result, not an error");
        let persisted = cache
            .list_translation_job_unit_results(&job.job_id)
            .expect("list persisted results");
        let artifact_root_exists = app_data_dir.join("k4-static-patch-artifacts").exists();
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(!build.can_build);
        assert!(build.artifact.is_none());
        assert_eq!(build.blockers.len(), 1, "{build:#?}");
        assert_eq!(
            build.blockers[0].code,
            "accepted_translation_units_unavailable"
        );
        assert!(build.blockers[0]
            .reason
            .contains("No line passed translation checks"));
        assert!(!artifact_root_exists);
        assert_eq!(persisted.len(), unit_results.len());
        assert!(persisted.iter().all(|result| {
            result.failure.as_ref().map(|failure| failure.code.as_str())
                == Some("output_not_target_script")
        }));
    }

    #[test]
    fn k4_build_uses_earlier_accepted_lines_and_rechecks_results_with_shared_validator() {
        let root = temp_root("accepted_set_build");
        let app_data_dir = temp_root("accepted_set_build_app_data");
        let (cache, job, _report) = create_rpg_maker_profile_job_for_root(&root);
        cache
            .upsert_translation_job_unit_results(
                &job.job_id,
                &[model_result_for_unit(&job.frozen_units[0], "สวัสดีทุกคน")],
            )
            .expect("persist an earlier run");
        let english_output = model_result_for_unit(
            &job.frozen_units[1],
            "Talk to the angel on the left, please.",
        );
        assert!(!k4_generation_result_is_accepted(
            &k4_frozen_text_by_unit(&job),
            &english_output
        ));

        let build = build_static_patch_artifact_for_job_with_unit_results(
            &cache,
            &app_data_dir,
            &job.job_id,
            &[english_output],
        )
        .expect("build returns a result");
        let staged = build
            .artifact
            .as_ref()
            .map(|artifact| fs::read_to_string(&artifact.artifact_path).expect("read staged"));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&app_data_dir);

        assert!(build.can_build, "{build:#?}");
        let staged = staged.expect("staged RPG Maker artifact");
        assert!(staged.contains("สวัสดีทุกคน"), "{staged}");
        assert!(!staged.contains("Talk to the angel"), "{staged}");
        assert!(
            staged.contains("Please talk to the angel on the left."),
            "{staged}"
        );
    }

    #[test]
    fn k4_deterministic_translation_copies_only_lines_that_need_no_translation() {
        for line in [
            "（……）",
            "................. ♪♪",
            "■■■■■■■■.",
            "100",
            "https://example.com/help",
            "Z",
        ] {
            assert_eq!(
                k4_deterministic_translation(line),
                Some(line.to_string()),
                "{line}"
            );
        }
        assert_eq!(k4_deterministic_translation("   "), None);
        for line in [
            "Yes",
            "No",
            "Back",
            "Continue",
            "Ryou:",
            "Shimokitazawa.....?",
            "Woof!",
            "はい",
        ] {
            assert_eq!(k4_deterministic_translation(line), None, "{line}");
        }
    }

    #[test]
    fn k4_speaker_label_uses_thai_display_name_from_character_metadata() {
        let display_names = HashMap::from([
            ("alice".to_string(), "อลิซ".to_string()),
            ("bob".to_string(), "Bob".to_string()),
        ]);

        let alice = k4_deterministic_translation_with_character_metadata("Alice:", &display_names);

        assert_eq!(alice.as_deref(), Some("อลิซ:"));
        assert_eq!(
            token_validation::validate_frozen_model_output("Alice:", "อลิซ:"),
            Ok(())
        );
        assert_eq!(
            token_validation::validate_frozen_model_output(
                "Alice says it is fine.",
                "อลิซบอกว่าไม่เป็นไร"
            ),
            Ok(())
        );
        assert_eq!(
            k4_deterministic_translation_with_character_metadata("Bob:", &display_names),
            None
        );
        assert_eq!(
            k4_deterministic_translation_with_character_metadata("Carol:", &display_names),
            None
        );
    }

    #[test]
    fn k4_name_lines_use_the_saved_thai_name_in_every_shape_games_show_them() {
        let display_names = HashMap::from([
            ("alice".to_string(), "อลิซ".to_string()),
            ("ミナ".to_string(), "มินะ".to_string()),
        ]);
        for (line, expected) in [
            ("Alice", Some("อลิซ")),
            ("\"Alice\":", Some("\"อลิซ\":")),
            ("【ミナ】", Some("【มินะ】")),
            ("ミナ：", Some("มินะ：")),
            ("\\C[2]Alice\\C[0]:", Some("\\C[2]อลิซ\\C[0]:")),
            ("Alice is here.", None),
        ] {
            let (unit, _) = k4_test_unit("name", "www/data/Map001.json", 1, line, None);
            let translated = k4_deterministic_translation_with_character_metadata(
                &unit.frozen_text,
                &display_names,
            )
            .map(|output| {
                translation_job::translation_result_from_model_output(&unit, output, None)
                    .accepted_text
                    .expect("the name passes the checks")
            });
            assert_eq!(translated.as_deref(), expected, "{line}");
        }
    }

    #[test]
    fn k4_target_language_accepts_only_thai() {
        assert_eq!(normalize_k4_target_language(None), Ok("th".to_string()));
        assert_eq!(
            normalize_k4_target_language(Some(" TH ".to_string())),
            Ok("th".to_string())
        );
        assert_eq!(
            normalize_k4_target_language(Some(String::new())),
            Ok("th".to_string())
        );
        let error = normalize_k4_target_language(Some("en".to_string()))
            .expect_err("English output is not supported yet");
        assert!(
            error.contains("[K4_TARGET_LANGUAGE_UNSUPPORTED]"),
            "{error}"
        );
    }

    fn k4_test_unit(
        unit_id: &str,
        source_file: &str,
        line_number: usize,
        text: &str,
        speaker: Option<&str>,
    ) -> (
        translation_job::TranslationJobFrozenUnit,
        translation_project::TranslationUnitDraft,
    ) {
        let draft = translation_project::TranslationUnitDraft {
            unit_id: unit_id.to_string(),
            kind: translation_project::TranslationUnitKind::Narration,
            source_file: source_file.to_string(),
            line_number,
            original_text: text.to_string(),
            speaker: speaker.map(str::to_string),
            source_fingerprint_sha256: "source-fingerprint".to_string(),
        };
        let frozen = token_validation::freeze_translation_unit(&draft);
        let unit = translation_job::TranslationJobFrozenUnit {
            unit_id: draft.unit_id.clone(),
            source_file: draft.source_file.clone(),
            line_number,
            source_fingerprint_sha256: draft.source_fingerprint_sha256.clone(),
            original_text: draft.original_text.clone(),
            frozen_text: frozen.frozen_text,
            token_shape_hash: frozen.token_shape_hash,
        };
        (unit, draft)
    }

    type K4TestUnitSpec<'s> = (&'s str, &'s str, usize, &'s str, Option<&'s str>);

    fn k4_test_units(
        specs: &[K4TestUnitSpec<'_>],
    ) -> (
        Vec<translation_job::TranslationJobFrozenUnit>,
        Vec<translation_project::TranslationUnitDraft>,
    ) {
        specs
            .iter()
            .map(|&(unit_id, source_file, line_number, text, speaker)| {
                k4_test_unit(unit_id, source_file, line_number, text, speaker)
            })
            .unzip()
    }

    fn k4_test_character(
        speaker: &str,
        display_name_th: Option<&str>,
        gender: &str,
    ) -> translator::cache::CharacterMetadata {
        translator::cache::CharacterMetadata {
            profile_id: "profile".to_string(),
            speaker_name: speaker.to_string(),
            display_name_th: display_name_th.map(str::to_string),
            gender: gender.to_string(),
            honorific_usage: None,
            first_seen_source: None,
            first_seen_line: None,
            bio_th: None,
            personality_th: None,
            analysis_confidence: "unknown".to_string(),
            analysis_source: "parser_auto".to_string(),
            evidence_count: 1,
            extract_source: "parser_auto".to_string(),
            user_verified: false,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn group_ids<'u>(
        groups: &[Vec<&'u translation_job::TranslationJobFrozenUnit>],
    ) -> Vec<Vec<&'u str>> {
        groups
            .iter()
            .map(|group| group.iter().map(|unit| unit.unit_id.as_str()).collect())
            .collect()
    }

    #[test]
    fn k4_chunks_keep_source_order_stay_in_one_file_and_share_only_same_speaker_lines() {
        let (units, drafts) = k4_test_units(&[
            ("b1", "b.json", 1, "Later file.", None),
            ("a3", "a.json", 3, "Hello.", Some("Bob")),
            ("a1", "a.json", 1, "Hello.", Some("Alice")),
            ("a2", "a.json", 2, "……", None),
            ("a4", "a.json", 4, "Hello.", Some("Alice")),
            ("a5", "a.json", 5, "Goodbye.", Some("Alice")),
        ]);
        let context = K4JobContext::new(&units, &drafts, &[]);
        let needs_model = |unit: &translation_job::TranslationJobFrozenUnit| {
            k4_deterministic_translation(&unit.frozen_text).is_none()
        };

        let (first_groups, first_end) =
            context.next_chunk(&context.ordered_units, 0, 2, needs_model);
        let (second_groups, second_end) =
            context.next_chunk(&context.ordered_units, first_end, 2, needs_model);
        let (third_groups, third_end) =
            context.next_chunk(&context.ordered_units, second_end, 2, needs_model);

        assert_eq!(
            context
                .ordered_units
                .iter()
                .map(|unit| unit.unit_id.as_str())
                .collect::<Vec<_>>(),
            ["a1", "a2", "a3", "a4", "a5", "b1"]
        );
        assert_eq!(
            group_ids(&first_groups),
            vec![vec!["a1", "a4"], vec!["a2"], vec!["a3"]]
        );
        assert_eq!(first_end, 4);
        assert_eq!(group_ids(&second_groups), vec![vec!["a5"]]);
        assert_eq!(second_end, 5);
        assert_eq!(group_ids(&third_groups), vec![vec!["b1"]]);
        assert_eq!(third_end, 6);
    }

    #[test]
    fn k4_batch_context_sends_glossary_keyed_speaker_names_previous_lines_and_glossary() {
        let (units, drafts) = k4_test_units(&[
            ("a1", "a.json", 1, "Other file.", Some("Alice")),
            ("b1", "b.json", 1, "Line b1.", Some("Bob")),
            ("b2", "b.json", 2, "Line b2.", Some("Carol")),
            ("b3", "b.json", 3, "Line b3.", None),
            ("b4", "b.json", 4, "Line b4.", None),
            ("b5", "b.json", 5, "Line b5.", None),
            ("b6", "b.json", 6, "Line b6.", None),
            ("b7", "b.json", 7, "Line b7.", None),
            ("b8", "b.json", 8, "Line b8.", Some("Bob")),
            ("b9", "b.json", 9, "Line b9.", Some("Alice")),
        ]);
        let characters = [
            k4_test_character("Alice", Some("อลิซ"), "female"),
            k4_test_character("Bob", None, "male"),
        ];
        let context = K4JobContext::new(&units, &drafts, &characters);
        let unit = |unit_id: &str| {
            context
                .ordered_units
                .iter()
                .copied()
                .find(|unit| unit.unit_id == unit_id)
                .expect("test unit")
        };
        let accepted = translation_job::translation_result_from_model_output(
            unit("b8"),
            "บรรทัดของบ็อบ".to_string(),
            None,
        );
        assert_eq!(
            accepted.state,
            translation_job::TranslationUnitTranslationState::Accepted
        );
        let accepted_result_by_unit = HashMap::from([("b8".to_string(), accepted)]);

        let batch_context = context.batch_context(&[unit("b9")], &accepted_result_by_unit);
        let first_line_context = context.batch_context(&[unit("b1")], &accepted_result_by_unit);

        assert_eq!(
            context.batch_input(unit("b9")).speaker.as_deref(),
            Some("Alice")
        );
        assert!(batch_context
            .glossary
            .iter()
            .any(|entry| entry.name == "Alice" && entry.thai_name.as_deref() == Some("อลิซ")));
        assert_eq!(
            batch_context
                .previous_lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["Line b3.", "Line b4.", "Line b5.", "Line b6.", "Line b7.", "Line b8."]
        );
        let last_line = batch_context.previous_lines.last().expect("previous line");
        assert_eq!(last_line.speaker.as_deref(), Some("Bob"));
        assert_eq!(last_line.translation.as_deref(), Some("บรรทัดของบ็อบ"));
        assert_eq!(batch_context.previous_lines[4].translation, None);
        assert_eq!(
            batch_context.glossary,
            vec![
                BatchGlossaryEntry {
                    name: "Bob".to_string(),
                    thai_name: None,
                    gender: "male".to_string(),
                    honorific_usage: None,
                },
                BatchGlossaryEntry {
                    name: "Alice".to_string(),
                    thai_name: Some("อลิซ".to_string()),
                    gender: "female".to_string(),
                    honorific_usage: None,
                },
            ]
        );
        assert!(first_line_context.previous_lines.is_empty());
    }

    #[test]
    fn k4_runs_have_no_unit_cap_and_next_missing_counts_only_untranslated_units() {
        let units = (0..10_001)
            .map(|index| translation_job::TranslationJobFrozenUnit {
                unit_id: format!("u{index}"),
                source_file: "a.json".to_string(),
                line_number: index,
                source_fingerprint_sha256: "source-fingerprint".to_string(),
                original_text: "Line.".to_string(),
                frozen_text: "Line.".to_string(),
                token_shape_hash: "token-shape".to_string(),
            })
            .collect::<Vec<_>>();
        let unit_refs = units.iter().collect::<Vec<_>>();
        let accepted_result_by_unit = [&units[0], &units[2]]
            .into_iter()
            .map(|unit| {
                (
                    unit.unit_id.clone(),
                    translation_job::translation_result_from_provider_failure(unit, "test", "test"),
                )
            })
            .collect::<HashMap<_, _>>();
        let ids = |units: Vec<&translation_job::TranslationJobFrozenUnit>| {
            units
                .into_iter()
                .map(|unit| unit.unit_id.clone())
                .collect::<Vec<_>>()
        };

        let full_run = k4_requested_units(&unit_refs, &HashMap::new(), None, None);
        let bounded = k4_requested_units(&unit_refs, &HashMap::new(), Some(3), None);
        let next_missing =
            k4_requested_units(&unit_refs[..5], &accepted_result_by_unit, None, Some(2));

        assert_eq!(full_run.len(), 10_001);
        assert_eq!(ids(bounded), ["u0", "u1", "u2"]);
        assert_eq!(ids(next_missing), ["u0", "u1", "u2", "u3"]);
    }

    fn fallback_item(text: &str) -> BatchTranslationInput {
        BatchTranslationInput {
            id: "unit_fallback".to_string(),
            speaker: Some("Alice".to_string()),
            text: text.to_string(),
            rejected: None,
        }
    }

    fn fallback_request(text: &str) -> K4ChunkRequest {
        K4ChunkRequest {
            items: vec![fallback_item(text)],
            context: BatchTranslationContext {
                previous_lines: Vec::new(),
                glossary: vec![BatchGlossaryEntry {
                    name: "Alice".to_string(),
                    thai_name: Some("อลิซ".to_string()),
                    gender: "female".to_string(),
                    honorific_usage: None,
                }],
            },
            context_tokens: translator::runtime::VN_TRANSLATION_CONTEXT_TOKENS,
        }
    }

    fn batch_reply_body(translation: &str) -> String {
        let content = serde_json::json!({
            "translations": [{ "id": "u1", "translation": translation }]
        })
        .to_string();
        serde_json::json!({ "choices": [{ "message": { "content": content } }] }).to_string()
    }

    fn is_repair_request(request: &mockito::Request) -> bool {
        request
            .utf8_lossy_body()
            .is_ok_and(|body| body.contains("rejected_translation"))
    }

    async fn repair_server(
        status: usize,
        translation: &str,
        expected_calls: usize,
    ) -> (mockito::ServerGuard, mockito::Mock) {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/chat/completions")
            .match_request(is_repair_request)
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(batch_reply_body(translation))
            .expect(expected_calls)
            .create_async()
            .await;
        (server, mock)
    }

    async fn single_unit_server(
        status: usize,
        translation: &str,
        expected_calls: usize,
    ) -> (mockito::ServerGuard, mockito::Mock) {
        let mut server = mockito::Server::new_async().await;
        let content = serde_json::json!({ "translation": translation }).to_string();
        let mock = server
            .mock("POST", "/v1/chat/completions")
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(
                serde_json::json!({ "choices": [{ "message": { "content": content } }] })
                    .to_string(),
            )
            .expect(expected_calls)
            .create_async()
            .await;
        (server, mock)
    }

    fn single_unit_client(server: &mockito::ServerGuard) -> TranslationClient {
        TranslationClient::new(
            format!("{}/v1/chat/completions", server.url()),
            "test-model".to_string(),
            "test-token".to_string(),
        )
    }

    fn refused_connection_client() -> TranslationClient {
        let closed_port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("reserve a local port")
            .port();
        TranslationClient::new(
            format!("http://127.0.0.1:{closed_port}/v1/chat/completions"),
            "test-model".to_string(),
            "test-token".to_string(),
        )
    }

    async fn translate_fallback_unit(
        client: &TranslationClient,
        batch_output: Result<String, String>,
    ) -> Result<(String, u32), K4UnitFailure> {
        k4_translate_with_unit_fallback(
            client,
            &fallback_request("Hello there."),
            &fallback_item("Hello there."),
            batch_output,
            &CancellationToken::new(),
        )
        .await
    }

    #[tokio::test]
    async fn k4_valid_batch_output_is_used_without_a_retry() {
        let (server, mock) = single_unit_server(200, "ไม่ควรถูกเรียก", 0).await;

        let result =
            translate_fallback_unit(&single_unit_client(&server), Ok("สวัสดีจ้ะ".to_string())).await;

        assert_eq!(result, Ok(("สวัสดีจ้ะ".to_string(), K4_PROMPT_VERSION)));
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_rejected_batch_output_gets_one_repair_request_with_the_rejection_reason() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/chat/completions")
            .match_request(|request| {
                let body: serde_json::Value =
                    serde_json::from_slice(request.body().expect("body")).expect("JSON body");
                let user: serde_json::Value =
                    serde_json::from_str(body["messages"][1]["content"].as_str().expect("user"))
                        .expect("JSON user message");
                user["items"][0]["text"] == "Hello there."
                    && user["items"][0]["speaker"] == "Alice"
                    && user["items"][0]["rejected_translation"] == "Hello there."
                    && user["items"][0]["problem"]
                        == token_validation::ModelOutputRejection::IdenticalToSource.message()
                    && user["glossary"][0]["thai_name"] == "อลิซ"
            })
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(batch_reply_body("สวัสดีจ้ะ"))
            .expect(1)
            .create_async()
            .await;

        let result =
            translate_fallback_unit(&single_unit_client(&server), Ok("Hello there.".to_string()))
                .await;

        assert_eq!(result, Ok(("สวัสดีจ้ะ".to_string(), K4_PROMPT_VERSION)));
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_line_still_rejected_after_its_repair_carries_the_repair_rejection_code() {
        let (server, mock) = repair_server(200, "Hello again.", 1).await;

        let result =
            translate_fallback_unit(&single_unit_client(&server), Ok("Hello there.".to_string()))
                .await;

        let Err(K4UnitFailure::Failed(code, message)) = result else {
            panic!("expected a rejected repair, got {result:?}");
        };
        assert_eq!(code, "output_not_target_script");
        assert!(message.contains("output_identical_to_source"), "{message}");
        assert!(message.contains("repair output rejected"), "{message}");
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_failed_repair_keeps_the_batch_rejection_code() {
        let (server, mock) = repair_server(500, "", 1).await;

        let result =
            translate_fallback_unit(&single_unit_client(&server), Ok("Hello there.".to_string()))
                .await;

        let Err(K4UnitFailure::Failed(code, message)) = result else {
            panic!("expected a failed repair, got {result:?}");
        };
        assert_eq!(code, "output_identical_to_source");
        assert!(message.contains("repair failed"), "{message}");
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_failed_batch_gets_one_unit_request_whose_rejected_output_is_repaired_once() {
        let mut server = mockito::Server::new_async().await;
        let unit_mock = server
            .mock("POST", "/v1/chat/completions")
            .match_request(|request| !is_repair_request(request))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                serde_json::json!({ "choices": [{ "message": {
                    "content": serde_json::json!({ "translation": "Hello there." }).to_string()
                } }] })
                .to_string(),
            )
            .expect(1)
            .create_async()
            .await;
        let repair_mock = server
            .mock("POST", "/v1/chat/completions")
            .match_request(is_repair_request)
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(batch_reply_body("สวัสดีจ้ะ"))
            .expect(1)
            .create_async()
            .await;

        let result = translate_fallback_unit(
            &single_unit_client(&server),
            Err("batch request timed out".to_string()),
        )
        .await;

        assert_eq!(result, Ok(("สวัสดีจ้ะ".to_string(), K4_PROMPT_VERSION)));
        unit_mock.assert_async().await;
        repair_mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_failed_batch_line_accepted_from_the_unit_request_records_the_fallback_prompt() {
        let (server, mock) = single_unit_server(200, "สวัสดีจ้ะ", 1).await;

        let result = translate_fallback_unit(
            &single_unit_client(&server),
            Err("batch request timed out".to_string()),
        )
        .await;

        assert_eq!(
            result,
            Ok(("สวัสดีจ้ะ".to_string(), K4_UNIT_FALLBACK_PROMPT_VERSION))
        );
        assert_ne!(K4_UNIT_FALLBACK_PROMPT_VERSION, K4_PROMPT_VERSION);
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_failed_batch_and_failed_unit_request_report_a_provider_failure() {
        let (server, mock) = single_unit_server(500, "", 1).await;

        let result = translate_fallback_unit(
            &single_unit_client(&server),
            Err("batch request timed out".to_string()),
        )
        .await;

        let Err(K4UnitFailure::Failed(code, message)) = result else {
            panic!("expected a provider failure, got {result:?}");
        };
        assert_eq!(code, "local_model_unit_fallback_failed");
        assert!(
            message.starts_with("Batch failed: batch request timed out; unit fallback failed:"),
            "{message}"
        );
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_refused_connection_leaves_the_unit_untranslated_as_runtime_loss() {
        let result = translate_fallback_unit(
            &refused_connection_client(),
            Err("batch request failed".to_string()),
        )
        .await;

        assert!(
            matches!(result, Err(K4UnitFailure::RuntimeLost(_))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn k4_runtime_loss_restarts_once_and_retries_the_chunk_with_the_new_client() {
        let state = local_runtime_supervision_tests::test_app_state();
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/chat/completions")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(batch_reply_body("สวัสดีจ้ะ"))
            .expect(1)
            .create_async()
            .await;
        let restarted_client = single_unit_client(&server);
        let checkpoints = std::cell::RefCell::new(Vec::new());
        let mut client = refused_connection_client();
        let mut restarts_left = K4_RUNTIME_RESTARTS_PER_RUN;
        let (state_ref, restarted_client_ref) = (&state, &restarted_client);

        let result = k4_translate_chunk_with_runtime_recovery(
            &state,
            &mut client,
            &fallback_request("Hello there."),
            &CancellationToken::new(),
            &mut restarts_left,
            move || async move {
                *state_ref.client.lock().expect("client") = Some(restarted_client_ref.clone());
                Ok::<(), String>(())
            },
            |checkpoint, _| checkpoints.borrow_mut().push(checkpoint),
        )
        .await;

        assert_eq!(
            result,
            Ok(vec![Ok(("สวัสดีจ้ะ".to_string(), K4_PROMPT_VERSION))])
        );
        assert_eq!(
            checkpoints.into_inner(),
            ["runtime_restarting", "runtime_restarted"]
        );
        assert_eq!(restarts_left, K4_RUNTIME_RESTARTS_PER_RUN - 1);
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn k4_runtime_that_cannot_restart_stops_the_run_with_runtime_stopped() {
        let state = local_runtime_supervision_tests::test_app_state();
        let checkpoints = std::cell::RefCell::new(Vec::new());
        let mut restarts_left = K4_RUNTIME_RESTARTS_PER_RUN;

        let result = k4_translate_chunk_with_runtime_recovery(
            &state,
            &mut refused_connection_client(),
            &fallback_request("Hello there."),
            &CancellationToken::new(),
            &mut restarts_left,
            || async {
                Err::<(), String>(
                    "Local AI runtime stopped and could not be restarted after 2 attempts: engine missing [K4_RUNTIME_STOPPED]"
                        .to_string(),
                )
            },
            |checkpoint, _| checkpoints.borrow_mut().push(checkpoint),
        )
        .await;

        let error = result.expect_err("the runtime could not be restarted");
        assert!(error.contains("automatic restart failed"), "{error}");
        assert!(error.ends_with("[K4_RUNTIME_STOPPED]"), "{error}");
        assert_eq!(error.matches("[K4_RUNTIME_STOPPED]").count(), 1, "{error}");
        assert_eq!(checkpoints.into_inner(), ["runtime_restarting"]);
        assert_eq!(restarts_left, K4_RUNTIME_RESTARTS_PER_RUN - 1);
    }

    #[tokio::test]
    async fn k4_runtime_restarts_are_bounded_per_chunk_and_per_run() {
        let state = local_runtime_supervision_tests::test_app_state();
        let restart_calls = std::cell::Cell::new(0);
        let restart_that_does_not_help = || {
            restart_calls.set(restart_calls.get() + 1);
            async { Ok::<(), String>(()) }
        };
        *state.client.lock().expect("client") = Some(refused_connection_client());
        let mut per_chunk_restarts_left = K4_RUNTIME_RESTARTS_PER_RUN;
        let mut exhausted_run_restarts_left = 0;

        let per_chunk = k4_translate_chunk_with_runtime_recovery(
            &state,
            &mut refused_connection_client(),
            &fallback_request("Hello there."),
            &CancellationToken::new(),
            &mut per_chunk_restarts_left,
            restart_that_does_not_help,
            |_, _| {},
        )
        .await;
        let calls_after_one_chunk = restart_calls.get();
        let run_budget_spent = k4_translate_chunk_with_runtime_recovery(
            &state,
            &mut refused_connection_client(),
            &fallback_request("Hello there."),
            &CancellationToken::new(),
            &mut exhausted_run_restarts_left,
            restart_that_does_not_help,
            |_, _| {},
        )
        .await;

        for result in [per_chunk, run_budget_spent] {
            let error = result.expect_err("restart limit reached");
            assert!(error.contains("restart limit was reached"), "{error}");
            assert!(error.ends_with("[K4_RUNTIME_STOPPED]"), "{error}");
        }
        assert_eq!(calls_after_one_chunk, K4_RUNTIME_RESTARTS_PER_CHUNK);
        assert_eq!(restart_calls.get(), K4_RUNTIME_RESTARTS_PER_CHUNK);
    }

    #[tokio::test]
    async fn k4_model_failure_counts_as_runtime_loss_only_after_the_process_exited() {
        use std::os::windows::process::CommandExt;

        let (failing_server, failing_mock) = single_unit_server(500, "", 4).await;
        let running_state = local_runtime_supervision_tests::test_app_state();
        let stand_in = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(translator::runtime::CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn stand-in server process");
        *running_state.server_process.lock().expect("process") = Some((
            stand_in,
            SendHandle(windows::Win32::Foundation::HANDLE::default()),
        ));
        let exited_state = local_runtime_supervision_tests::test_app_state();
        let restart_calls = std::cell::Cell::new(0);
        let failed_restart = || {
            restart_calls.set(restart_calls.get() + 1);
            async { Err::<(), String>("engine missing".to_string()) }
        };
        let mut restarts_left = K4_RUNTIME_RESTARTS_PER_RUN;

        let while_running = k4_translate_chunk_with_runtime_recovery(
            &running_state,
            &mut single_unit_client(&failing_server),
            &fallback_request("Hello there."),
            &CancellationToken::new(),
            &mut restarts_left,
            failed_restart,
            |_, _| {},
        )
        .await;
        let calls_while_running = restart_calls.get();
        let after_exit = k4_translate_chunk_with_runtime_recovery(
            &exited_state,
            &mut single_unit_client(&failing_server),
            &fallback_request("Hello there."),
            &CancellationToken::new(),
            &mut restarts_left,
            failed_restart,
            |_, _| {},
        )
        .await;
        if let Some((mut stand_in, _)) =
            running_state.server_process.lock().expect("process").take()
        {
            let _ = stand_in.kill();
            let _ = stand_in.wait();
        }

        let outcomes = while_running.expect("model failures are unit results");
        assert!(
            matches!(
                outcomes.as_slice(),
                [Err(("local_model_unit_fallback_failed", _))]
            ),
            "{outcomes:?}"
        );
        assert_eq!(calls_while_running, 0);
        let error = after_exit.expect_err("exited runtime cannot continue");
        assert!(error.contains("its process exited"), "{error}");
        assert!(error.ends_with("[K4_RUNTIME_STOPPED]"), "{error}");
        assert_eq!(restart_calls.get(), 1);
        failing_mock.assert_async().await;
    }
}
#[tauri::command]
fn list_translation_jobs(
    state: tauri::State<'_, AppState>,
    profile_id: Option<String>,
) -> Result<Vec<translation_job::TranslationJob>, String> {
    let trimmed_profile_id = profile_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    cache
        .list_translation_jobs(trimmed_profile_id)
        .map_err(translation_job_error)
}

#[tauri::command]
fn get_translation_job_progress(
    state: tauri::State<'_, AppState>,
    job_id: String,
) -> Result<TranslationJobProgressSummary, String> {
    let trimmed_job_id = job_id.trim().to_string();
    if trimmed_job_id.is_empty() {
        return Err("Translation job ID is required [TRANSLATION_JOB_ID_EMPTY]".to_string());
    }
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    let job = cache
        .get_translation_job(&trimmed_job_id)
        .map_err(translation_job_error)?
        .ok_or_else(|| translation_job_error(translation_job::TranslationJobError::NotFound))?;
    let unit_results = cache
        .list_translation_job_unit_results(&trimmed_job_id)
        .map_err(translation_job_error)?;
    let (accepted_unit_count, failed_unit_count, review_unit_count) =
        k4_generation_unit_counts(&k4_frozen_text_by_unit(&job), &unit_results);
    Ok(TranslationJobProgressSummary {
        job_id: trimmed_job_id,
        total_unit_count: job.frozen_units.len(),
        attempted_unit_count: unit_results.len(),
        completed_unit_count: accepted_unit_count,
        accepted_unit_count,
        failed_unit_count,
        review_unit_count,
    })
}

#[tauri::command]
fn create_game_profile(
    state: tauri::State<'_, AppState>,
    request: profiles::CreateGameProfileRequest,
) -> Result<profiles::ProfileMutationResult, String> {
    let operation_id = profile_operation_id("create_game_profile");
    let started_at = Instant::now();
    let analysis_id = request.analysis_id.clone();
    let result = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache.create_game_profile(request).map_err(profile_error)
    };
    let profile_id = result
        .as_ref()
        .ok()
        .map(|mutation| mutation.profile.profile_id.as_str());
    let revision = result
        .as_ref()
        .ok()
        .map(|mutation| mutation.profile.revision);
    log_profile_operation(ProfileOperationLog {
        operation_id: &operation_id,
        command_name: "create_game_profile",
        status: result_status(&result),
        profile_id,
        analysis_id: Some(&analysis_id),
        revision,
        started_at,
        stale: result_has_error(&result, "[PROFILE_STALE]"),
        cancelled: result_has_error(&result, "CANCELED"),
    });
    result
}

#[tauri::command]
fn update_game_profile(
    state: tauri::State<'_, AppState>,
    request: profiles::UpdateGameProfileRequest,
) -> Result<profiles::ProfileMutationResult, String> {
    let operation_id = profile_operation_id("update_game_profile");
    let started_at = Instant::now();
    let profile_id = request.profile_id.clone();
    let expected_revision = request.expected_revision;
    let guard =
        ProfileOperationGuard::acquire(state.profile_operations.clone(), &request.profile_id);
    let _guard = match guard {
        Ok(guard) => guard,
        Err(error) => {
            let result = Err(error);
            log_profile_operation(ProfileOperationLog {
                operation_id: &operation_id,
                command_name: "update_game_profile",
                status: result_status(&result),
                profile_id: Some(&profile_id),
                analysis_id: None,
                revision: Some(expected_revision),
                started_at,
                stale: result_has_error(&result, "[PROFILE_STALE]"),
                cancelled: result_has_error(&result, "CANCELED"),
            });
            return result;
        }
    };
    let result = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache.update_game_profile(request).map_err(profile_error)
    };
    let revision = result
        .as_ref()
        .ok()
        .map(|mutation| mutation.profile.revision)
        .or(Some(expected_revision));
    log_profile_operation(ProfileOperationLog {
        operation_id: &operation_id,
        command_name: "update_game_profile",
        status: result_status(&result),
        profile_id: Some(&profile_id),
        analysis_id: None,
        revision,
        started_at,
        stale: result_has_error(&result, "[PROFILE_STALE]"),
        cancelled: result_has_error(&result, "CANCELED"),
    });
    result
}

#[tauri::command]
fn delete_game_profile(
    state: tauri::State<'_, AppState>,
    request: profiles::DeleteGameProfileRequest,
) -> Result<profiles::DeleteGameProfileResult, String> {
    let operation_id = profile_operation_id("delete_game_profile");
    let started_at = Instant::now();
    let profile_id = request.profile_id.clone();
    let expected_revision = request.expected_revision;
    let result = delete_game_profile_for_state(&state, request);
    log_profile_operation(ProfileOperationLog {
        operation_id: &operation_id,
        command_name: "delete_game_profile",
        status: result_status(&result),
        profile_id: Some(&profile_id),
        analysis_id: None,
        revision: Some(expected_revision),
        started_at,
        stale: result_has_error(&result, "[PROFILE_STALE]"),
        cancelled: result_has_error(&result, "CANCELED"),
    });
    result
}

/// Work on a game that its removal or a move of its saved folder must wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GameWorkRunning {
    Translation,
    FileChanges,
}

/// The caller holds the install lock, which also orders translation starts.
fn game_work_running(
    state: &AppState,
    installs: &translation_install::InstallRegistryState,
    profile_id: &str,
) -> Option<GameWorkRunning> {
    let profile_id = profile_id.trim();
    let translating = state
        .k4_generation_requests
        .lock()
        .map_or(true, |runs| runs.contains_key(profile_id));
    if translating {
        Some(GameWorkRunning::Translation)
    } else if installs.running_for(profile_id) {
        Some(GameWorkRunning::FileChanges)
    } else {
        None
    }
}

/// Refuses to remove a game whose translation runs or whose files Kotone is changing.
fn ensure_game_removable(
    state: &AppState,
    installs: &translation_install::InstallRegistryState,
    profile_id: &str,
) -> Result<(), String> {
    match game_work_running(state, installs, profile_id) {
        Some(GameWorkRunning::Translation) => Err(
            "Pause this game's translation before removing it from the library [PROFILE_TRANSLATION_RUNNING]"
                .to_string(),
        ),
        Some(GameWorkRunning::FileChanges) => Err(
            "Wait until Kotone finishes changing this game's files before removing it [PROFILE_INSTALL_RUNNING]"
                .to_string(),
        ),
        None => Ok(()),
    }
}

/// Refuses to move a game's saved folder while its translation runs or Kotone is changing
/// its files, because that work would go on in the old folder.
fn ensure_game_relinkable(
    state: &AppState,
    installs: &translation_install::InstallRegistryState,
    profile_id: &str,
) -> Result<(), String> {
    match game_work_running(state, installs, profile_id) {
        Some(GameWorkRunning::Translation) => Err(
            "Pause this game's translation before checking the game again [K4_GENERATION_ALREADY_RUNNING]"
                .to_string(),
        ),
        Some(GameWorkRunning::FileChanges) => Err(K4_INSTALL_RUNNING_MESSAGE.to_string()),
        None => Ok(()),
    }
}

fn relink_game_profile_for_state(
    state: &AppState,
    request: profiles::RelinkGameProfileRequest,
) -> Result<profiles::ProfileMutationResult, String> {
    let installs = state.translation_installs.lock();
    ensure_game_relinkable(state, &installs, &request.profile_id)?;
    let cache = state.cache.lock().map_err(|e| e.to_string())?;
    cache.relink_game_profile(request).map_err(profile_error)
}

fn delete_game_profile_for_state(
    state: &AppState,
    request: profiles::DeleteGameProfileRequest,
) -> Result<profiles::DeleteGameProfileResult, String> {
    let _guard =
        ProfileOperationGuard::acquire(state.profile_operations.clone(), &request.profile_id)?;
    let mut installs = state.translation_installs.lock();
    ensure_game_removable(state, &installs, &request.profile_id)?;
    let deleted = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        state
            .covers
            .delete_game_profile(&cache, request)
            .map_err(profile_error)?
    };
    installs.forget(&deleted.deleted_profile_id);
    Ok(deleted)
}

#[tauri::command]
fn match_game_profile(
    state: tauri::State<'_, AppState>,
    request: profiles::CreateGameProfileRequest,
) -> Result<profiles::MatchResult, String> {
    let operation_id = profile_operation_id("match_game_profile");
    let started_at = Instant::now();
    let analysis_id = request.analysis_id.clone();
    let result = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache.match_game_profile(request).map_err(profile_error)
    };
    let profile_id = result
        .as_ref()
        .ok()
        .and_then(|matched| matched.profile_id.as_deref());
    log_profile_operation(ProfileOperationLog {
        operation_id: &operation_id,
        command_name: "match_game_profile",
        status: result_status(&result),
        profile_id,
        analysis_id: Some(&analysis_id),
        revision: None,
        started_at,
        stale: result_has_error(&result, "[PROFILE_STALE]"),
        cancelled: result_has_error(&result, "CANCELED"),
    });
    result
}

#[tauri::command]
fn relink_game_profile(
    state: tauri::State<'_, AppState>,
    request: profiles::RelinkGameProfileRequest,
) -> Result<profiles::ProfileMutationResult, String> {
    let operation_id = profile_operation_id("relink_game_profile");
    let started_at = Instant::now();
    let profile_id = request.profile_id.clone();
    let analysis_id = request.target.analysis_id.clone();
    let expected_revision = request.expected_revision;
    let guard =
        ProfileOperationGuard::acquire(state.profile_operations.clone(), &request.profile_id);
    let _guard = match guard {
        Ok(guard) => guard,
        Err(error) => {
            let result = Err(error);
            log_profile_operation(ProfileOperationLog {
                operation_id: &operation_id,
                command_name: "relink_game_profile",
                status: result_status(&result),
                profile_id: Some(&profile_id),
                analysis_id: Some(&analysis_id),
                revision: Some(expected_revision),
                started_at,
                stale: result_has_error(&result, "[PROFILE_STALE]"),
                cancelled: result_has_error(&result, "CANCELED"),
            });
            return result;
        }
    };
    let result = relink_game_profile_for_state(&state, request);
    let revision = result
        .as_ref()
        .ok()
        .map(|mutation| mutation.profile.revision)
        .or(Some(expected_revision));
    log_profile_operation(ProfileOperationLog {
        operation_id: &operation_id,
        command_name: "relink_game_profile",
        status: result_status(&result),
        profile_id: Some(&profile_id),
        analysis_id: Some(&analysis_id),
        revision,
        started_at,
        stale: result_has_error(&result, "[PROFILE_STALE]"),
        cancelled: result_has_error(&result, "CANCELED"),
    });
    result
}

#[cfg(test)]
mod background_mode_tests {
    use super::*;

    /// A run as it is registered: before the local AI starts and the job is known.
    fn test_run(run_id: u64, profile_id: &str, keeps_awake: bool) -> K4GenerationRun {
        K4GenerationRun {
            run_id,
            cancel_token: CancellationToken::new(),
            profile_id: profile_id.to_string(),
            job_id: String::new(),
            game_name: "Test Game".to_string(),
            completed: 0,
            total: 0,
            status: "running",
            keeps_awake,
        }
    }

    fn remove_run(state: &AppState, run_id: u64) -> Option<K4GenerationRun> {
        remove_k4_generation(state, |run| run.run_id == run_id)
    }

    fn progress_event(job_id: &str, run_id: u64, completed: usize) -> K4GenerationProgressEvent {
        K4GenerationProgressEvent {
            run_id,
            profile_id: "profile-a".to_string(),
            job_id: job_id.to_string(),
            target_language: "th".to_string(),
            provider_identity: "local-llama-cpp".to_string(),
            model_identity: "model".to_string(),
            requested_unit_count: 40,
            completed_unit_count: completed,
            accepted_unit_count: completed,
            failed_unit_count: 0,
            review_unit_count: 0,
            current_unit_id: None,
            status: "running",
            checkpoint: "translation_in_progress",
            last_error: None,
        }
    }

    fn keep_awake_active(state: &AppState) -> bool {
        state.keep_awake.lock().expect("keep awake").is_active()
    }

    #[test]
    fn closing_the_window_keeps_the_app_when_close_to_tray_is_on_or_a_translation_runs() {
        assert_eq!(
            control_center_close_action(true, false),
            ControlCenterCloseAction::EnterMiniMode
        );
        assert_eq!(
            control_center_close_action(true, true),
            ControlCenterCloseAction::EnterMiniMode
        );
        assert_eq!(
            control_center_close_action(false, true),
            ControlCenterCloseAction::EnterMiniMode,
            "a running translation is never stopped by the close button"
        );
        assert_eq!(
            control_center_close_action(false, false),
            ControlCenterCloseAction::Exit
        );
    }

    #[test]
    fn tray_tooltip_shows_idle_or_the_running_game_progress() {
        for (language, translating) in
            [(UiLanguage::Th, "กำลังแปล"), (UiLanguage::En, "translating")]
        {
            assert_eq!(k4_tray_tooltip(None, language), "Kotone");
            let mut run = ActiveK4Generation {
                profile_id: "profile-a".to_string(),
                job_id: "job-a".to_string(),
                game_name: "Heaven Burns Red".to_string(),
                completed: 1_234,
                total: 5_000,
                status: "running",
            };
            assert_eq!(
                k4_tray_tooltip(Some(&run), language),
                format!("Kotone - {translating} Heaven Burns Red: 1234/5000 (24%)")
            );

            run.completed = 0;
            run.total = 0;
            assert_eq!(
                k4_tray_tooltip(Some(&run), language),
                format!("Kotone - {translating} Heaven Burns Red: 0/0 (0%)")
            );

            run.completed = 12;
            run.total = 10;
            run.game_name = "A".repeat(TRAY_TOOLTIP_GAME_NAME_MAX_CHARS + 5);
            let tooltip = k4_tray_tooltip(Some(&run), language);
            assert!(
                tooltip.ends_with(&format!(
                    "{}...: 10/10 (100%)",
                    "A".repeat(TRAY_TOOLTIP_GAME_NAME_MAX_CHARS)
                )),
                "{tooltip}"
            );
            // Windows keeps at most 127 UTF-16 units of a tray tooltip.
            assert!(tooltip.encode_utf16().count() < 128, "{tooltip}");
        }
    }

    #[test]
    fn only_one_translation_runs_at_a_time() {
        let state = local_runtime_supervision_tests::test_app_state();
        register_k4_generation(&state, test_run(1, "profile-a", false)).expect("a");

        let same_game = register_k4_generation(&state, test_run(2, "profile-a", false))
            .expect_err("the same game is already translating");
        assert!(
            same_game.contains("[K4_GENERATION_ALREADY_RUNNING]"),
            "{same_game}"
        );
        let other_game = register_k4_generation(&state, test_run(3, "profile-b", false))
            .expect_err("another game is translating");
        assert_eq!(
            other_game,
            "A translation for Test Game is running. Pause it before translating another game."
        );

        remove_run(&state, 1).expect("game A ends");
        register_k4_generation(&state, test_run(3, "profile-b", false))
            .expect("game B starts once game A ended");
    }

    #[test]
    fn keep_awake_is_held_from_registration_until_the_run_ends() {
        let state = local_runtime_supervision_tests::test_app_state();

        register_k4_generation(&state, test_run(1, "profile-a", true)).expect("a");
        assert!(
            keep_awake_active(&state),
            "held while the local AI starts and the game is scanned"
        );
        assert!(attach_k4_generation_job(&state, 1, "job-a", 10));
        assert!(remove_run(&state, 99).is_none());
        assert!(keep_awake_active(&state));
        remove_run(&state, 1).expect("remove a");
        assert!(!keep_awake_active(&state));

        register_k4_generation(&state, test_run(2, "profile-b", false)).expect("b");
        assert!(
            !keep_awake_active(&state),
            "this run started with the setting off"
        );
        remove_run(&state, 2).expect("remove b");

        register_k4_generation(&state, test_run(3, "profile-c", true)).expect("c");
        assert!(keep_awake_active(&state));
        cancel_active_k4_generations_for_cleanup(&state);
        assert!(!keep_awake_active(&state));
        assert!(!k4_generation_running(&state));
    }

    #[test]
    fn pausing_unregisters_and_cancels_the_run_of_that_job() {
        let state = local_runtime_supervision_tests::test_app_state();
        let run = test_run(1, "profile-a", false);
        let token = run.cancel_token.clone();
        register_k4_generation(&state, run).expect("register");

        assert!(
            !pause_k4_generation(&state, ""),
            "a starting run has no job ID to match"
        );
        assert!(attach_k4_generation_job(&state, 1, "job-a", 10));
        assert!(!pause_k4_generation(&state, "job-b"));
        assert!(!token.is_cancelled());

        assert!(pause_k4_generation(&state, "job-a"));
        assert!(token.is_cancelled());
        assert!(!k4_generation_running(&state));
        assert!(!pause_k4_generation(&state, "job-a"));
        assert!(
            !attach_k4_generation_job(&state, 1, "job-a", 10),
            "a paused run is not registered again"
        );
    }

    #[test]
    fn tray_pause_stops_a_run_that_is_still_starting() {
        let state = local_runtime_supervision_tests::test_app_state();
        let run = test_run(1, "profile-a", true);
        let token = run.cancel_token.clone();
        register_k4_generation(&state, run).expect("register");
        assert!(k4_generation_running(&state));
        assert!(ensure_ai_source_unlocked(&state).is_err());

        pause_all_k4_generations(&state);

        assert!(token.is_cancelled());
        assert!(!k4_generation_running(&state));
        assert!(!keep_awake_active(&state));
        assert_eq!(
            ensure_k4_generation_not_stopped(&token),
            Err(K4_STOPPED_BEFORE_TRANSLATION_MESSAGE.to_string())
        );
        assert!(!attach_k4_generation_job(&state, 1, "job-a", 10));
    }

    #[test]
    fn a_starting_run_shows_in_the_tray_but_is_reattached_only_once_its_job_is_known() {
        let state = local_runtime_supervision_tests::test_app_state();
        assert_eq!(active_k4_generation(&state), Ok(None));
        register_k4_generation(&state, test_run(7, "profile-a", false)).expect("a");

        let starting = active_k4_generation(&state)
            .expect("state")
            .expect("a starting run is active");
        assert_eq!(starting.job_id, "");
        assert_eq!(
            k4_tray_tooltip(Some(&starting), UiLanguage::En),
            "Kotone - translating Test Game: 0/0 (0%)"
        );
        assert_eq!(reattachable_k4_generation(&state), Ok(None));

        assert!(attach_k4_generation_job(&state, 7, "job-a", 40));
        record_k4_generation_progress(&state, &progress_event("job-a", 7, 12));
        record_k4_generation_progress(&state, &progress_event("job-a", 6, 30));

        let expected = ActiveK4Generation {
            profile_id: "profile-a".to_string(),
            job_id: "job-a".to_string(),
            game_name: "Test Game".to_string(),
            completed: 12,
            total: 40,
            status: "running",
        };
        assert_eq!(active_k4_generation(&state), Ok(Some(expected.clone())));
        assert_eq!(reattachable_k4_generation(&state), Ok(Some(expected)));
    }

    #[test]
    fn a_correction_is_refused_only_while_that_game_translates() {
        let state = local_runtime_supervision_tests::test_app_state();
        let request = |profile_id: &str| ManualCorrectionRequest {
            profile_id: profile_id.to_string(),
            source_text: "Hello there.".to_string(),
            corrected_text: "สวัสดีครับ".to_string(),
        };
        register_k4_generation(&state, test_run(1, "profile-a", false)).expect("register");

        assert_eq!(
            save_manual_correction_for_state(&state, &request(" profile-a ")),
            Err(
                "Pause or finish the translation of this game before saving a correction."
                    .to_string()
            )
        );
        let other_game = save_manual_correction_for_state(&state, &request("profile-b"))
            .expect_err("profile-b does not exist in this cache");
        assert!(
            other_game.contains("[PROFILE_NOT_FOUND]"),
            "another game is not blocked by the run: {other_game}"
        );
    }

    #[test]
    fn ai_source_commands_refuse_while_a_translation_runs() {
        let state = local_runtime_supervision_tests::test_app_state();
        let local_source = ActiveAiSource::Local {
            model_id: "model".to_string(),
            display_name: "Model".to_string(),
        };
        set_active_ai_source(&state, local_source).expect("set source");
        register_k4_generation(&state, test_run(1, "profile-a", false)).expect("register");
        let data_dir = std::env::temp_dir().join(format!("kotone_ai_lock_{}", std::process::id()));

        let locked = [
            ("start or set up a runtime", ensure_ai_source_unlocked(&state)),
            (
                "start the model a running setup just installed",
                ensure_setup_may_start_runtime(&state),
            ),
            ("clear the AI source", clear_ai_source(&state).map(|_| ())),
            (
                "select a cloud model",
                select_cloud_model(
                    &state,
                    cloud_provider_smoke::CloudProviderKind::Openai,
                    "any-model",
                )
                .map(|_| ()),
            ),
            (
                "select a local model",
                select_active_local_model(&state, &data_dir, translator::runtime::DEFAULT_MODEL_ID)
                    .map(|_| ())
                    .map_err(|error| {
                        assert_eq!(
                            error.code,
                            translator::model_catalog::ModelSelectionErrorCode::AiSourceLockedDuringTranslation
                        );
                        error.message
                    }),
            ),
        ];
        for (action, result) in locked {
            let error = result.expect_err(action);
            assert!(
                error.contains("[AI_SOURCE_LOCKED_DURING_TRANSLATION]"),
                "{action}: {error}"
            );
        }
        assert!(matches!(
            *state.active_ai_source.lock().expect("source"),
            ActiveAiSource::Local { .. }
        ));

        remove_run(&state, 1).expect("the run ends");
        assert_eq!(ensure_ai_source_unlocked(&state), Ok(()));
        assert_eq!(ensure_setup_may_start_runtime(&state), Ok(()));
        assert!(matches!(
            clear_ai_source(&state).expect("unlocked"),
            ActiveAiSource::None
        ));
    }

    #[test]
    fn auto_start_runs_only_for_a_stopped_runtime_with_an_installed_model() {
        assert_eq!(
            k4_runtime_preparation(false, true, false),
            K4RuntimePreparation::UseRunningRuntime
        );
        assert_eq!(
            k4_runtime_preparation(false, true, true),
            K4RuntimePreparation::UseRunningRuntime
        );
        assert_eq!(
            k4_runtime_preparation(false, false, true),
            K4RuntimePreparation::StartInstalledRuntime
        );
        assert_eq!(
            k4_runtime_preparation(false, false, false),
            K4RuntimePreparation::ModelNotInstalled
        );
    }

    #[test]
    fn a_translation_does_not_start_while_setup_may_replace_the_runtime() {
        for runtime_running in [false, true] {
            for model_installed in [false, true] {
                assert_eq!(
                    k4_runtime_preparation(true, runtime_running, model_installed),
                    K4RuntimePreparation::RuntimeBusy,
                    "running={runtime_running} installed={model_installed}"
                );
            }
        }
        assert_eq!(
            k4_runtime_not_ready_error(K4_RUNTIME_BUSY_MESSAGE),
            format!("{K4_RUNTIME_BUSY_MESSAGE} [K4_MODEL_RUNTIME_NOT_READY]")
        );
    }

    #[test]
    fn auto_start_uses_the_active_model_not_the_setup_target() {
        let state = local_runtime_supervision_tests::test_app_state();
        let data_dir =
            std::env::temp_dir().join(format!("kotone_auto_start_model_{}", std::process::id()));
        let catalog = translator::model_catalog::list_model_catalog(&data_dir);
        let active_id = catalog
            .iter()
            .map(|model| model.model_id.as_str())
            .find(|model_id| {
                *model_id != translator::runtime::DEFAULT_MODEL_ID
                    && select_active_local_model(&state, &data_dir, model_id).is_ok()
            })
            .expect("a second verified local model can be active")
            .to_string();
        set_runtime_setup_model_id(&state, translator::runtime::DEFAULT_MODEL_ID)
            .expect("the Setup window looks at the default model");

        let spec = active_local_model_spec(&data_dir, &state).expect("active model spec");

        assert_eq!(spec.model_id, active_id);
        assert_eq!(
            state.setup_model_id.lock().expect("setup model").as_deref(),
            Some(translator::runtime::DEFAULT_MODEL_ID),
            "the auto-start leaves the Setup window's model alone"
        );
    }

    #[test]
    fn runtime_not_ready_error_keeps_a_plain_cause_and_one_code() {
        assert_eq!(
            k4_runtime_not_ready_error(
                "Runtime files are missing. Open Setup to install Local AI. [SETUP_REQUIRED]"
            ),
            "Runtime files are missing. Open Setup to install Local AI. [K4_MODEL_RUNTIME_NOT_READY]"
        );
        assert_eq!(
            k4_runtime_not_ready_error("GPU [cuda] failed [GPU_START_2] and [CPU_FALLBACK]."),
            "GPU [cuda] failed and . [K4_MODEL_RUNTIME_NOT_READY]"
        );
    }

    #[test]
    fn an_interrupted_translation_keeps_its_cause_and_ends_with_its_own_code() {
        let runtime_stopped = k4_runtime_stopped_error(
            "connection refused",
            "the automatic restart limit was reached",
        );
        let error = k4_generation_interrupted_error(3, 40, &runtime_stopped);
        assert_eq!(
            error,
            "K4 generation stopped after 3/40 units; translated lines are saved for resume: \
             The local AI runtime stopped (connection refused); the automatic restart limit \
             was reached [K4_RUNTIME_STOPPED] [K4_GENERATION_INTERRUPTED]"
        );
        // The Control Center treats any message naming K4_GENERATION_STOPPED as a pause.
        assert!(
            !error.contains("K4_GENERATION_STOPPED"),
            "a failure must not read as a pause"
        );

        assert_eq!(
            k4_generation_interrupted_error(0, 9, "socket closed"),
            "K4 generation stopped after 0/9 units; translated lines are saved for resume: \
             socket closed [K4_GENERATION_INTERRUPTED]"
        );
    }

    #[test]
    fn a_saved_language_change_switches_the_tray_texts() {
        let state = local_runtime_supervision_tests::test_app_state();
        let run = ActiveK4Generation {
            profile_id: "profile-a".to_string(),
            job_id: "job-a".to_string(),
            game_name: "Test Game".to_string(),
            completed: 3,
            total: 4,
            status: "running",
        };
        let shown = |state: &AppState| {
            let language = current_app_settings(state).ui_language;
            (
                tray_menu_texts(language),
                k4_tray_tooltip(Some(&run), language),
            )
        };
        let thai = (
            ["เปิด Kotone", "หยุดการแปลชั่วคราว", "ออก"],
            "Kotone - กำลังแปล Test Game: 3/4 (75%)".to_string(),
        );
        assert_eq!(shown(&state), thai);

        for (language, expected) in [
            (
                UiLanguage::En,
                (
                    ["Open Kotone", "Pause translation", "Quit"],
                    "Kotone - translating Test Game: 3/4 (75%)".to_string(),
                ),
            ),
            (UiLanguage::Th, thai.clone()),
        ] {
            let saved = save_app_settings(
                &state,
                translator::cache::AppSettingsUpdate {
                    ui_language: Some(language),
                    ..Default::default()
                },
            )
            .expect("save settings");
            assert_eq!(saved.ui_language, language);
            assert_eq!(shown(&state), expected);
        }
    }

    #[test]
    fn saved_settings_update_the_copy_the_close_handler_reads() {
        let state = local_runtime_supervision_tests::test_app_state();
        assert!(current_app_settings(&state).close_to_tray);

        let saved = save_app_settings(
            &state,
            translator::cache::AppSettingsUpdate {
                close_to_tray: Some(false),
                ..Default::default()
            },
        )
        .expect("save settings");

        assert_eq!(current_app_settings(&state), saved);
        assert_eq!(
            state
                .cache
                .lock()
                .expect("cache")
                .get_app_settings()
                .expect("read settings"),
            saved
        );
        assert_eq!(
            control_center_close_action(current_app_settings(&state).close_to_tray, false),
            ControlCenterCloseAction::Exit
        );
        assert!(current_app_settings(&state).keep_awake_during_translation);
    }

    #[test]
    fn third_party_notices_resolve_from_the_bundled_licenses_folder() {
        let current_dir = std::env::current_dir().expect("current dir");
        let missing_resource_dir = std::env::temp_dir().join("kotone_missing_resources");

        let notices = read_third_party_notices(&bundled_resource_candidates(
            &missing_resource_dir,
            Some(&current_dir),
            THIRD_PARTY_NOTICES_PATH,
        ))
        .expect("notices ship in licenses/third-party");
        assert!(notices.contains("llama.cpp"), "{notices}");

        let missing = read_third_party_notices(&bundled_resource_candidates(
            &missing_resource_dir,
            None,
            THIRD_PARTY_NOTICES_PATH,
        ));
        assert_eq!(missing, Err(THIRD_PARTY_NOTICES_MISSING.to_string()));
    }
}

#[cfg(test)]
mod game_setup_and_removal_tests {
    use super::*;
    use k4_static_pipeline_status_tests::{
        accepted_results_for_job, create_ready_job, profile_request, temp_root, write_file,
    };
    use translation_install::{
        begin_install, run_install_steps, Begun, GameInstallSteps, InstallCode, InstallMode,
    };

    const SPEAKER_SCRIPT: &str = "label start:\n    e \"Hello there.\"\n    e \"Speaker line.\"\n";

    fn test_run(profile_id: &str) -> K4GenerationRun {
        K4GenerationRun {
            run_id: 1,
            cancel_token: CancellationToken::new(),
            profile_id: profile_id.to_string(),
            job_id: String::new(),
            game_name: "Test Game".to_string(),
            completed: 0,
            total: 0,
            status: "running",
            keeps_awake: false,
        }
    }

    fn add_profile(state: &AppState, root: &Path) -> profiles::GameProfile {
        state
            .cache
            .lock()
            .expect("cache")
            .create_game_profile(profile_request(root))
            .expect("create profile")
            .profile
    }

    fn delete_request(profile: &profiles::GameProfile) -> profiles::DeleteGameProfileRequest {
        profiles::DeleteGameProfileRequest {
            profile_id: profile.profile_id.clone(),
            expected_revision: profile.revision,
        }
    }

    #[tokio::test]
    async fn character_analysis_is_recorded_only_when_it_succeeds() {
        let state = local_runtime_supervision_tests::test_app_state();
        let analyzed_root = temp_root("setup_facts_analyzed");
        write_file(&analyzed_root.join("game/script.rpy"), SPEAKER_SCRIPT);
        let analyzed = add_profile(&state, &analyzed_root);
        let failing_root = temp_root("setup_facts_failing");
        write_file(&failing_root.join("game/script.rpy"), SPEAKER_SCRIPT);
        let failing = add_profile(&state, &failing_root);
        fs::remove_dir_all(&failing_root).expect("remove the failing game's folder");

        let rows = refresh_character_metadata_for_state(&state, &analyzed.profile_id).await;
        let failed = refresh_character_metadata_for_state(&state, &failing.profile_id).await;
        let missing = refresh_character_metadata_for_state(&state, "gp_missing").await;
        let empty = refresh_character_metadata_for_state(&state, "  ").await;
        let _ = fs::remove_dir_all(&analyzed_root);

        let rows = rows.expect("analysis of a readable game succeeds");
        assert!(rows.iter().any(|row| row.speaker_name == "e"), "{rows:#?}");
        let facts = game_setup_facts_for_state(&state, &analyzed.profile_id).expect("facts");
        assert!(facts.characters_analyzed_at.is_some());
        assert_eq!(facts.character_review, None);

        assert!(
            failed.is_err(),
            "a game whose folder is gone cannot be analyzed"
        );
        assert_eq!(
            game_setup_facts_for_state(&state, &failing.profile_id)
                .expect("facts")
                .characters_analyzed_at,
            None,
            "a failed analysis records nothing"
        );
        assert!(missing
            .expect_err("unknown game")
            .contains("[PROFILE_NOT_FOUND]"));
        assert!(empty.expect_err("empty id").contains("[PROFILE_ID_EMPTY]"));
    }

    #[test]
    fn the_character_review_is_recorded_as_reviewed_or_skipped() {
        let state = local_runtime_supervision_tests::test_app_state();
        let root = temp_root("setup_facts_review");
        let profile = add_profile(&state, &root);
        let _ = fs::remove_dir_all(&root);

        let skipped = finish_character_review_for_state(&state, &profile.profile_id, "skipped")
            .expect("skip the review");
        assert_eq!(
            skipped.character_review,
            Some(translator::cache::CharacterReview::Skipped)
        );
        assert_eq!(skipped.characters_analyzed_at, None);
        let reviewed = finish_character_review_for_state(
            &state,
            &format!(" {} ", profile.profile_id),
            " reviewed ",
        )
        .expect("finish the review");
        assert_eq!(
            reviewed.character_review,
            Some(translator::cache::CharacterReview::Reviewed)
        );
        assert_eq!(
            game_setup_facts_for_state(&state, &profile.profile_id).expect("facts"),
            reviewed
        );

        let invalid = finish_character_review_for_state(&state, &profile.profile_id, "later")
            .expect_err("an unknown review is refused");
        assert!(invalid.contains("[CHARACTER_REVIEW_INVALID]"), "{invalid}");
        for (profile_id, code) in [
            ("gp_missing", "[PROFILE_NOT_FOUND]"),
            (" ", "[PROFILE_ID_EMPTY]"),
        ] {
            let error = finish_character_review_for_state(&state, profile_id, "skipped")
                .expect_err("refused");
            assert!(error.contains(code), "{error}");
            let error = game_setup_facts_for_state(&state, profile_id).expect_err("refused");
            assert!(error.contains(code), "{error}");
        }
    }

    #[test]
    fn a_game_is_not_removed_while_it_translates_or_its_files_are_changing() {
        let state = local_runtime_supervision_tests::test_app_state();
        let root = temp_root("delete_while_busy");
        let data = temp_root("delete_while_busy_app_data");
        write_file(&root.join("game/script.rpy"), SPEAKER_SCRIPT);
        let profile = add_profile(&state, &root);
        {
            let cache = state.cache.lock().expect("cache");
            let (job, _) = create_ready_job(&cache, &profile);
            cache
                .upsert_translation_job_unit_results(&job.job_id, &accepted_results_for_job(&job))
                .expect("translate");
        }
        let exists = |state: &AppState| {
            state
                .cache
                .lock()
                .expect("cache")
                .get_game_profile(&profile.profile_id)
                .expect("read profile")
                .is_some()
        };

        register_k4_generation(&state, test_run(&profile.profile_id)).expect("translating");
        let translating = delete_game_profile_for_state(&state, delete_request(&profile));
        remove_k4_generation(&state, |_| true).expect("translation ends");

        let installed = match begin_install(
            &state,
            &data,
            &profile.profile_id,
            InstallMode::Install,
            "th",
        )
        .expect("begin")
        {
            Begun::Started(plan, claim) => {
                assert!(background_work_running(&state));
                let installing = delete_game_profile_for_state(&state, delete_request(&profile));
                let mut steps = GameInstallSteps {
                    state: &state,
                    local_data_dir: &data,
                    plan: &plan,
                };
                let result = run_install_steps(&plan, claim, &mut steps, &mut |_| {});
                (installing, result)
            }
            Begun::Refused(result) => panic!("the install starts: {result:#?}"),
        };
        let (installing, install_result) = installed;
        let result_kept = state
            .translation_installs
            .status(Some(&profile.profile_id))
            .last_result;
        let profile_kept = exists(&state);

        let deleted = delete_game_profile_for_state(&state, delete_request(&profile));
        let profile_gone = !exists(&state);
        let result_after_delete = state
            .translation_installs
            .status(Some(&profile.profile_id))
            .last_result;
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&data);

        assert!(translating
            .expect_err("refused while translating")
            .contains("[PROFILE_TRANSLATION_RUNNING]"));
        assert!(installing
            .expect_err("refused while installing")
            .contains("[PROFILE_INSTALL_RUNNING]"));
        assert!(profile_kept);
        assert_eq!(
            install_result.code,
            InstallCode::InstallDone,
            "{install_result:#?}"
        );
        assert_eq!(result_kept, Some(install_result));
        assert!(!background_work_running(&state));
        assert_eq!(
            deleted.expect("removed once idle").deleted_profile_id,
            profile.profile_id
        );
        assert!(profile_gone);
        assert_eq!(
            result_after_delete, None,
            "the removed game's result is dropped"
        );
    }

    #[test]
    fn a_game_is_not_moved_while_it_translates_or_its_files_are_changing() {
        let state = local_runtime_supervision_tests::test_app_state();
        let root = temp_root("relink_while_busy");
        let moved_root = temp_root("relink_while_busy_moved");
        for folder in [&root, &moved_root] {
            write_file(&folder.join("game/script.rpy"), SPEAKER_SCRIPT);
        }
        let profile = add_profile(&state, &root);
        let relink = || {
            relink_game_profile_for_state(
                &state,
                profiles::RelinkGameProfileRequest {
                    profile_id: profile.profile_id.clone(),
                    expected_revision: profile.revision,
                    target: profile_request(&moved_root),
                },
            )
        };

        register_k4_generation(&state, test_run(&profile.profile_id)).expect("translating");
        let translating = relink();
        remove_k4_generation(&state, |_| true).expect("translation ends");
        let claim = state
            .translation_installs
            .claim_developer_step(&profile.profile_id)
            .expect("changing files");
        let changing_files = relink();
        drop(claim);
        let saved_path_while_busy = state
            .cache
            .lock()
            .expect("cache")
            .get_game_profile(&profile.profile_id)
            .expect("read profile")
            .expect("profile")
            .canonical_installation_path;
        let moved = relink();
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&moved_root);

        assert!(translating
            .expect_err("refused while translating")
            .contains("[K4_GENERATION_ALREADY_RUNNING]"));
        assert!(changing_files
            .expect_err("refused while files change")
            .contains("[K4_INSTALL_RUNNING]"));
        assert_eq!(saved_path_while_busy, profile.canonical_installation_path);
        let moved_path = moved
            .expect("moved once idle")
            .profile
            .canonical_installation_path;
        let moved_folder = moved_root
            .file_name()
            .expect("folder name")
            .to_string_lossy();
        assert!(moved_path.ends_with(&*moved_folder), "{moved_path}");
    }

    #[test]
    fn a_requested_translation_is_visible_while_the_local_ai_starts() {
        let state = local_runtime_supervision_tests::test_app_state();
        register_k4_generation(&state, test_run("profile-a")).expect("register");

        let starting = active_k4_generation(&state)
            .expect("state")
            .expect("the requested run is active");
        assert_eq!(starting.status, K4_GENERATION_STARTING_STATUS);
        assert_eq!(starting.job_id, "");
        assert_eq!(starting.game_name, "Test Game");
        assert_eq!(reattachable_k4_generation(&state), Ok(None));
        assert!(background_work_running(&state));

        assert!(attach_k4_generation_job(&state, 1, "job-a", 10));
        let running = active_k4_generation(&state)
            .expect("state")
            .expect("active");
        assert_eq!(running.status, "running");
        assert_eq!(reattachable_k4_generation(&state), Ok(Some(running)));
    }
}

/// Shown in Thai and English, because the language setting is in the database that failed.
fn database_unavailable_text(db_path: &Path, error: &str) -> String {
    format!(
        "Kotone เปิดไฟล์ข้อมูลไม่ได้ จึงเริ่มทำงานไม่ได้ ตรวจว่าไดรฟ์ยังมีที่ว่างและไม่มีโปรแกรมอื่นล็อกไฟล์นี้ แล้วเปิด Kotone อีกครั้ง\n\nKotone could not open its data file, so it cannot start. Check that the drive has free space and that no other program locks this file, then open Kotone again.\n\n{}\n{error}",
        db_path.display()
    )
}

fn database_replaced_text(kept_at: &Path) -> String {
    format!(
        "ไฟล์ข้อมูลของ Kotone เสีย Kotone จึงเริ่มใหม่ด้วยคลังเกมว่าง เกมที่ติดตั้งคำแปลไว้ยังเล่นได้ เพิ่มเกมกลับเข้าคลังเพื่อถอดหรือแปลต่อ ไฟล์เดิมเก็บไว้ที่ตำแหน่งด้านล่าง\n\nKotone's data file was damaged, so Kotone started again with an empty library. Games with an installed translation still work; add them to the library again to remove or translate them. The old file is kept here:\n\n{}",
        kept_at.display()
    )
}

/// A message box of Windows itself, for an error before the app's own windows can show one.
fn show_startup_error(text: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    // SAFETY: both strings live until the call returns, and no owner window is given.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(APP_NAME),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cdw| {
            // Second instance launched — focus existing control center
            let _ = show_control_center_window(app);
        }))
        .setup(|app| {
            let local_data_dir = app.path().app_local_data_dir()?;

            std::fs::create_dir_all(&local_data_dir)
                .map_err(|e| tauri::Error::from(std::io::Error::other(e.to_string())))?;

            let db_path = local_data_dir.join("translation_cache.db");

            let (cache, damaged_database) = TranslationCache::open_or_replace_damaged(&db_path)
                .map_err(|error| {
                    // Without its data Kotone cannot start, and no window exists yet to say so.
                    show_startup_error(&database_unavailable_text(&db_path, &error.to_string()));
                    tauri::Error::from(std::io::Error::other(error.to_string()))
                })?;
            if let Some(kept_at) = damaged_database {
                app.dialog()
                    .message(database_replaced_text(&kept_at))
                    .title(APP_NAME)
                    .kind(MessageDialogKind::Warning)
                    .show(|_| {});
            }

            // Client is initialized lazily after runtime setup; None for now
            let client: Option<TranslationClient> = None;

            // Auto start if setup is completed
            let server_proc: Option<(std::process::Child, SendHandle)> = None;
            let server_id: Option<translator::runtime::ServerIdentity> = None;
            // Runtime is not auto-started; Control Center exposes explicit setup/start actions.

            // Unreadable saved settings fall back to the defaults, which keep translations
            // running and show Thai; get_app_settings reports the read error to the Control
            // Center.
            let app_settings = cache.app_settings_or_defaults();

            app.manage(AppState {
                cache: Mutex::new(cache),
                client: Mutex::new(client),
                server_process: Mutex::new(server_proc),
                server_identity: Mutex::new(server_id),
                local_runtime_session: Mutex::new(None),
                setup_model_id: Mutex::new(None),
                active_ai_source: Mutex::new(ActiveAiSource::default()),
                chat_test_requests: Mutex::new(HashMap::new()),
                k4_generation_requests: Mutex::new(HashMap::new()),
                profile_operations: Arc::new(Mutex::new(HashSet::new())),
                game_analysis: Mutex::new(game_analysis::GameAnalysisState::default()),
                app_settings: Mutex::new(app_settings),
                keep_awake: Mutex::new(keep_awake::KeepAwake::default()),
                covers: game_covers::CoverStore::new(
                    local_data_dir.join(game_covers::COVERS_DIR_NAME),
                ),
                translation_installs: translation_install::InstallRegistry::default(),
                keep_local_ai: AtomicBool::new(false),
                runtime_setup_running: AtomicBool::new(false),
                colab_results_read: Mutex::new(HashMap::new()),
            });

            use tauri::menu::{Menu, MenuItem};
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

            let [open_text, pause_text, quit_text] = tray_menu_texts(app_settings.ui_language);
            let open_item = MenuItem::with_id(app, TRAY_MENU_OPEN, open_text, true, None::<&str>)?;
            let pause_item =
                MenuItem::with_id(app, TRAY_MENU_PAUSE, pause_text, false, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, TRAY_MENU_QUIT, quit_text, true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &pause_item, &quit_item])?;
            app.manage(TrayControls {
                open_item,
                pause_item,
                quit_item,
            });

            TrayIconBuilder::with_id(TRAY_ID)
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip(TRAY_IDLE_TOOLTIP)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    TRAY_MENU_OPEN => {
                        if show_control_center_window(app).is_err() {
                            if let Some(setup) = app.get_webview_window(SETUP_WINDOW_LABEL) {
                                let _ = focus_window(&setup);
                            }
                        }
                    }
                    TRAY_MENU_PAUSE => pause_k4_generations_from_tray(app),
                    TRAY_MENU_QUIT => request_quit(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let _ = show_control_center_window(tray.app_handle());
                    }
                })
                .build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == CONTROL_CENTER_LABEL {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    handle_control_center_close(window.app_handle());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            select_game_executable,
            select_game_directory,
            analyze_game_path,
            cancel_game_analysis,
            list_game_profiles,
            get_game_profile_patch_marker_status,
            launch_game_profile,
            list_character_metadata,
            upsert_character_metadata,
            refresh_character_metadata_from_profile,
            get_game_setup_facts,
            finish_character_review,
            get_k4_static_pipeline_status,
            generate_k4_static_patch_artifact,
            control_k4_static_generation,
            get_k4_static_patch_artifact_status,
            build_static_patch_artifact,
            run_static_patch_operation,
            translation_install::run_k4_translation_install,
            translation_install::get_k4_translation_install_status,
            list_translation_jobs,
            get_translation_job_progress,
            create_game_profile,
            update_game_profile,
            delete_game_profile,
            list_game_covers,
            ensure_game_cover,
            choose_game_cover_file,
            reset_game_cover,
            match_game_profile,
            relink_game_profile,
            get_runtime_readiness,
            list_models,
            get_active_model,
            set_active_model,
            get_model_runtime_status,
            get_model_runtime_status_for_model,
            get_runtime_setup_model,
            set_runtime_setup_model,
            list_curated_cloud_models,
            save_gemini_key,
            estimate_gemini_run,
            open_gemini_key_page,
            export_colab_notebook,
            import_colab_result,
            select_colab_result,
            open_colab,
            get_active_ai_source,
            clear_active_ai_source,
            set_active_cloud_model,
            save_cloud_provider_api_key,
            remove_cloud_provider_api_key,
            list_configured_cloud_providers,
            refresh_saved_cloud_provider_models,
            send_cloud_chat_test_message,
            send_local_chat_test_message,
            cancel_chat_test_request,
            open_runtime_setup_window,
            show_control_center,
            finish_runtime_setup,
            get_app_storage_stats,
            get_app_storage_diagnostics,
            start_runtime_setup,
            start_installed_runtime,
            pause_runtime_setup,
            get_active_k4_generation,
            enter_mini_mode,
            get_app_settings,
            set_app_settings,
            save_manual_correction,
            clear_translation_cache,
            get_third_party_notices
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| match event {
        // Every window closed without app.exit (background mode): keep running in the tray.
        tauri::RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        tauri::RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<AppState>() {
                cancel_active_game_analysis_for_cleanup(&state);
                cancel_active_k4_generations_for_cleanup(&state);
                if let Ok(mut server_guard) = state.server_process.lock() {
                    if let Some((mut child, job)) = server_guard.take() {
                        translator::runtime::shutdown_llama_server(&mut child, job);
                    }
                }
            }
        }
        _ => {}
    });
}
