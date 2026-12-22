// Checks what the AI page says about the local AI: the model's plain name, size and the
// catalog's recommendation, its state in plain words, and that only the actions that apply are
// offered. A state that is not known is never shown as installed or running.
import assert from "node:assert/strict";
import { SUPPORTED_UI_LANGUAGES, setUiLanguage, t, translationKeys } from "./i18n.js";
import {
  AI_PAGE_STATE,
  catalogRecommends,
  formatModelSize,
  hasLoadedRuntimeModel,
  localAiView,
  modelFacts,
  plainModelName,
} from "./control-center/ai-view.js";

const GB = 1024 ** 3;
const model = (overrides = {}) => ({
  model_id: "gemma-4-E4B-it-Q4_K_M",
  display_name: "Gemma 4 E4B Q4_K_M",
  quantization: "Q4_K_M",
  recommended_use: "recommended local VN translation: best Thai quality here, runs fully on a 4 GB+ GPU",
  installed_size_estimate_bytes: 3.2 * GB,
  download_size_bytes: 3.2 * GB,
  installation_state: "installed",
  ...overrides,
});
const status = (overrides = {}) => ({
  installed_state: "installed",
  loaded_state: "not_loaded",
  running_state: "not_running",
  health_state: "unknown",
  provider_state: "provider_not_ready",
  compute_backend: null,
  ...overrides,
});
const running = (computeBackend = null) => status({
  loaded_state: "loaded",
  running_state: "running",
  health_state: "healthy",
  provider_state: "provider_ready",
  compute_backend: computeBackend,
});
const summary = (view) => [view.state, view.stateKey, view.reasonKey, view.actions.setup, view.actions.start, view.actions.check];
const keysUsed = new Set();
const use = (view) => [view.stateKey, view.reasonKey, view.setupKey].filter(Boolean).forEach((key) => keysUsed.add(key));

// The model as the user knows it.
assert.equal(plainModelName(model()), "Gemma 4 E4B", "the quantization suffix is a technical detail");
assert.equal(plainModelName(model({ display_name: "Qwen3.5 2B Q4_K_M" })), "Qwen3.5 2B");
assert.equal(plainModelName(model({ display_name: "Custom model", quantization: "Q8_0" })), "Custom model", "a name without the suffix stays as it is");
assert.equal(plainModelName(null), "");
// The model a translation uses (the model gate's active_model) carries no quantization field, so
// the wizard, the Game page checklist and the AI page still give one model one name.
const activeModel = (displayName) => ({ model_id: "gemma-4-E4B-it-Q4_K_M", display_name: displayName });
assert.equal(plainModelName(activeModel("Gemma 4 E4B Q4_K_M")), "Gemma 4 E4B");
assert.equal(plainModelName(activeModel("Qwen3.5 4B IQ4_XS")), "Qwen3.5 4B");
assert.equal(plainModelName(activeModel("Gemma 4 E2B Q8_0")), "Gemma 4 E2B");
assert.equal(plainModelName(activeModel("Local model BF16")), "Local model");
assert.equal(plainModelName(activeModel("Gemma 4 E4B")), "Gemma 4 E4B", "a plain name stays as it is");
assert.equal(plainModelName(activeModel("Model Q4")), "Model Q4", "only a whole GGUF tag is removed");
assert.equal(catalogRecommends(model()), true, "the catalog's measured recommendation");
assert.equal(catalogRecommends(model({ recommended_use: "smaller Gemma 4 option for low-memory and CPU-only machines" })), false);
assert.equal(catalogRecommends(model({ recommended_use: "not recommended for Thai" })), false, "only a use that starts with the recommendation");
assert.equal(catalogRecommends({}), false);
assert.equal(formatModelSize(3_106_736_256), "2.9 GB");
assert.equal(formatModelSize(1_270_808_032), "1.2 GB");
assert.equal(formatModelSize(512), "512 B");
assert.equal(formatModelSize(0), "—", "an unknown size is not shown as zero");
assert.equal(formatModelSize(null), "—");
assert.deepEqual(modelFacts(model()), [
  { key: "ai.size", params: { size: "3.2 GB" } },
  { key: "ai.recommended", params: {}, badge: true },
]);
assert.deepEqual(
  modelFacts(model({ recommended_use: "compact", installation_state: "not_installed", installed_size_estimate_bytes: null }), { installed: true }),
  [{ key: "ai.size", params: { size: "3.2 GB" } }, { key: "ai.notInstalled", params: {} }],
  "the download size stands in for an unknown installed size",
);
assert.deepEqual(modelFacts(model(), { installed: true }).at(-1), { key: "ai.installed", params: {} });
assert.equal(hasLoadedRuntimeModel(running()), true);
assert.equal(hasLoadedRuntimeModel(status({ loaded_state: "loaded", running_state: "running", health_state: "failed" })), false);
assert.equal(hasLoadedRuntimeModel(null), false);

// Each state shows its plain words and only the actions that apply.
const cases = [
  ["not installed", { model: model(), runtimeStatus: status({ installed_state: "not_installed" }) },
    [AI_PAGE_STATE.MISSING, "ai.state.missing", null, true, false, true]],
  ["installed and stopped", { model: model(), runtimeStatus: status() },
    [AI_PAGE_STATE.INSTALLED, "ai.state.installed", null, false, true, true]],
  ["starting from this page", { model: model(), runtimeStatus: status(), startInFlight: true },
    [AI_PAGE_STATE.STARTING, "ai.state.starting", null, false, false, false]],
  ["started by a translation", { model: model(), runtimeStatus: status(), translationStarting: true },
    [AI_PAGE_STATE.STARTING, "ai.state.starting", null, false, false, true]],
  ["running", { model: model(), runtimeStatus: running() },
    [AI_PAGE_STATE.RUNNING, "ai.state.running", null, false, false, true]],
  ["running on the graphics card", { model: model(), runtimeStatus: running({ kind: "gpu", device_name: "Vulkan0" }) },
    [AI_PAGE_STATE.RUNNING, "ai.state.runningGpu", null, false, false, true]],
  ["running on the CPU", { model: model(), runtimeStatus: running({ kind: "cpu", fallback_reason: "no GPU" }) },
    [AI_PAGE_STATE.RUNNING, "ai.state.runningCpu", null, false, false, true]],
  ["open but not answering", { model: model(), runtimeStatus: status({ health_state: "failed" }) },
    [AI_PAGE_STATE.PROBLEM, "ai.state.problem", "ai.reason.notResponding", true, true, true]],
  ["a start that failed", { model: model(), runtimeStatus: status(), startError: "the engine is missing" },
    [AI_PAGE_STATE.PROBLEM, "ai.state.problem", "ai.reason.startFailed", true, true, true]],
  ["a status that cannot be read", { model: model(), statusError: "locked" },
    [AI_PAGE_STATE.PROBLEM, "ai.state.problem", "ai.reason.statusUnavailable", false, false, true]],
  ["a model list that cannot be read", { model: null, catalogError: "disk" },
    [AI_PAGE_STATE.PROBLEM, "ai.state.problem", "ai.reason.catalogUnavailable", false, false, true]],
  ["the first read", { model: null, checking: true },
    [AI_PAGE_STATE.CHECKING, "ai.state.checking", null, false, false, false]],
  ["a status not read yet", { model: model(), runtimeStatus: null },
    [AI_PAGE_STATE.CHECKING, "ai.state.checking", null, false, false, false]],
  ["no model to choose", { model: null },
    [AI_PAGE_STATE.NONE, "ai.state.none", null, false, false, true]],
];
for (const [name, input, expected] of cases) {
  const view = localAiView(input);
  assert.deepEqual(summary(view), expected, name);
  assert.equal(view.actions.stop, view.state === AI_PAGE_STATE.RUNNING, `${name}: only a running AI can be stopped`);
  use(view);
}
// A start that failed because the model files are missing asks for the setup, not a restart.
assert.deepEqual(
  summary(localAiView({ model: model(), runtimeStatus: status({ installed_state: "not_installed" }), startError: "Runtime files are missing" })),
  [AI_PAGE_STATE.MISSING, "ai.state.missing", null, true, false, true],
);
assert.deepEqual(localAiView({ model: model(), runtimeStatus: status(), startError: "busy" }).reasonParams, { reason: "busy" });
assert.equal(localAiView({ model: model(), runtimeStatus: status({ installed_state: "not_installed" }) }).setupKey, "ai.action.setup");
assert.equal(localAiView({ model: model(), runtimeStatus: status({ installed_state: "not_installed" }) }).setupPrimary, true, "setting up is the main step of a missing AI");
assert.equal(localAiView({ model: model(), runtimeStatus: status({ health_state: "failed" }) }).setupKey, "ai.action.setupAgain");
assert.equal(localAiView({ model: model(), runtimeStatus: status({ health_state: "failed" }) }).setupPrimary, false, "starting again is the main step of a problem");
assert.deepEqual(
  [localAiView({ model: model(), runtimeStatus: running() }).tone, localAiView({ model: model(), runtimeStatus: status({ health_state: "failed" }) }).tone],
  ["success", "danger"],
);

// Every text key the page uses exists in both languages and reads naturally with its params.
keysUsed.add("ai.size").add("ai.recommended").add("ai.installed").add("ai.notInstalled");
for (const language of SUPPORTED_UI_LANGUAGES) {
  setUiLanguage(language);
  const known = new Set(translationKeys(language));
  for (const key of keysUsed) assert.ok(known.has(key), `${key} exists in ${language}`);
  assert.ok(!t("ai.reason.startFailed", { reason: "x" }).includes("{"), language);
}
setUiLanguage("th");

console.log("AI page view tests passed");
