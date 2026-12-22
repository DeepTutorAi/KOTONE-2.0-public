// Checks the Local AI Setup window's plain-language view (src/setup-view.js) and its static
// markup: steps from real backend progress, real numbers only, the buttons per step, error
// explanations, and every text going through the UI text layer in Thai and English.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { SUPPORTED_UI_LANGUAGES, setUiLanguage, t, translationKeys } from "./i18n.js";
import {
  NO_PROGRESS,
  SETUP_PHASE,
  classifySetupError,
  etaText,
  sanitizeDetail,
  setupModelView,
  setupProgressView,
  setupScreen,
  setupStageKey,
  stoppedProgress,
} from "./setup-view.js";

const MB = 1024 * 1024;

// ===== Progress events: the step and the numbers the backend reports =====
const event = (status, progress, extra = {}) => ({ status, progress, message: "backend text", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null, ...extra });
const counted = { downloaded_bytes: 100 * MB, total_bytes: 400 * MB, speed_bps: 5 * MB, eta_seconds: 60 };

assert.deepEqual(setupProgressView(event("downloading_server", 0)), { ...NO_PROGRESS, phase: "engineDownload" }, "a download that has not reported bytes yet is indeterminate");
assert.deepEqual(
  setupProgressView(event("downloading_server", 25, counted)),
  { phase: "engineDownload", percent: 25, downloadedBytes: 100 * MB, totalBytes: 400 * MB, speedBps: 5 * MB, etaSeconds: 60 },
);
assert.equal(setupProgressView(event("downloading_server", 99)).phase, "checking", "the engine file check after its download");
assert.equal(setupProgressView(event("downloading_server", 99)).percent, null);
assert.deepEqual(setupProgressView(event("extracting_server", 99.5)), { ...NO_PROGRESS, phase: "engineInstall" });
assert.equal(setupProgressView(event("downloading_model", 0)).phase, "modelDownload");
assert.equal(setupProgressView(event("downloading_model", 42.5, counted)).percent, 42.5);
assert.equal(setupProgressView(event("downloading_model", 99)).phase, "checking", "the model file check after its download");
assert.equal(setupProgressView(event("downloading_model", 99.9)).phase, "checking");
assert.deepEqual(setupProgressView(event("files_verified", 100)), { ...NO_PROGRESS, phase: "checking" }, "files_verified is followed by the model check, not a finished setup");
assert.deepEqual(setupProgressView(event("starting_server", 99.95)), { ...NO_PROGRESS, phase: "starting" });
assert.deepEqual(setupProgressView(event("completed", 100)), { ...NO_PROGRESS, phase: "done", percent: 100 });
assert.equal(setupProgressView(event("paused", 30)).phase, "paused");
assert.deepEqual(setupProgressView(event("something_new", 50, counted)), { phase: "working", percent: 50, downloadedBytes: 100 * MB, totalBytes: 400 * MB, speedBps: 5 * MB, etaSeconds: 60 }, "an unknown step is never shown as a known one");
assert.deepEqual(setupProgressView({}), { ...NO_PROGRESS, phase: "working" });
assert.equal(setupProgressView(event("downloading_model", 10, { ...counted, total_bytes: 0 })).percent, null, "no total means no percent");
assert.equal(setupProgressView(event("downloading_model", 120, counted)).percent, 100, "the percent is kept within 0-100");
assert.equal(setupProgressView(event("downloading_model", undefined, counted)).percent, 25, "a missing percent comes from the byte counts");
const slowStart = setupProgressView(event("downloading_model", 1, { ...counted, speed_bps: 0, eta_seconds: 0 }));
assert.equal(slowStart.speedBps, null, "no speed is shown before the backend measures one");
assert.equal(slowStart.etaSeconds, null);
assert.deepEqual(
  stoppedProgress(setupProgressView(event("downloading_model", 25, counted))),
  { phase: "modelDownload", percent: 25, downloadedBytes: 100 * MB, totalBytes: 400 * MB, speedBps: null, etaSeconds: null },
  "a stopped download keeps its amounts but not its speed or time left",
);

// ===== The screen per step: text, tone, Kotone and the buttons that apply =====
const RUNNING = ["preparing", "engineDownload", "engineInstall", "modelDownload", "checking", "starting", "working"];
assert.deepEqual(Object.values(SETUP_PHASE).filter((phase) => setupScreen(phase).running), RUNNING);
const buttons = (phase, options) => {
  const { actions } = setupScreen(phase, options);
  return [actions.start ? `${actions.start.labelKey}${actions.start.primary ? "*" : ""}${actions.start.disabled ? " (disabled)" : ""}` : null, actions.cancelKey, actions.retry, actions.finish, actions.copy];
};
assert.deepEqual(buttons("ready"), ["aiSetup.action.install*", "dialogue.cancel", false, false, false]);
for (const phase of ["engineDownload", "modelDownload"]) {
  assert.deepEqual(buttons(phase), ["aiSetup.action.pause", "dialogue.close", false, false, false], `${phase}: Pause and Close`);
}
// Preparing has no download the backend could pause yet: Pause takes Install's place but waits,
// so a double-click on Install neither pauses nor presses the button beside it.
assert.deepEqual(buttons("preparing"), ["aiSetup.action.pause (disabled)", "dialogue.close", false, false, false]);
for (const phase of ["engineInstall", "checking", "starting", "working"]) {
  assert.deepEqual(buttons(phase), [null, "dialogue.close", false, false, false], `${phase}: nothing to pause, Close only`);
}
assert.deepEqual(buttons("paused"), ["aiSetup.action.resume*", "dialogue.close", false, false, false]);
assert.deepEqual(buttons("problem"), [null, "dialogue.close", true, false, false]);
assert.deepEqual(buttons("problem", { developerMode: true }), [null, "dialogue.close", true, false, true], "technical details can be copied in developer mode");
assert.deepEqual(buttons("done"), [null, null, false, true, false], "a finished setup offers Finish only");
assert.deepEqual(buttons("done", { developerMode: true }), [null, null, false, true, false]);
for (const phase of Object.values(SETUP_PHASE)) {
  const screen = setupScreen(phase);
  assert.equal(screen.stageKey, setupStageKey(phase));
  assert.equal(screen.closeNote, RUNNING.includes(phase), `${phase}: the note that closing keeps the setup running`);
  assert.equal(screen.running, RUNNING.includes(phase));
}
assert.deepEqual(
  Object.fromEntries(Object.values(SETUP_PHASE).map((phase) => [phase, [setupScreen(phase).tone, setupScreen(phase).companion.pose, setupScreen(phase).statusKey]])),
  {
    ready: ["muted", "model-installing", null],
    preparing: ["accent", "model-installing", null],
    engineDownload: ["accent", "model-installing", null],
    engineInstall: ["accent", "model-installing", null],
    modelDownload: ["accent", "model-installing", null],
    checking: ["accent", "model-installing", "aiSetup.detail.checking"],
    starting: ["accent", "model-installing", "aiSetup.detail.starting"],
    done: ["success", "success", "aiSetup.detail.done"],
    paused: ["warning", "idle", "aiSetup.detail.paused"],
    problem: ["danger", "error", null],
    working: ["accent", "model-installing", null],
  },
);

// ===== The model, the time left and the technical text =====
const gemma = { display_name: "Gemma 4 E4B Q4_K_M", quantization: "Q4_K_M", download_size_bytes: 5_100_000_000, installed_size_estimate_bytes: 5_000_000_000, installation_state: "not_installed" };
assert.deepEqual(setupModelView(gemma), { name: "Gemma 4 E4B", sizeKey: "aiSetup.model.size", sizeParams: { size: "4.7 GB" }, planKey: "aiSetup.model.plan" });
// Without a quantization field the trailing GGUF tag still goes, so the model keeps one name.
assert.deepEqual(setupModelView({ ...gemma, quantization: null, download_size_bytes: null, installation_state: "installed" }), { name: "Gemma 4 E4B", sizeKey: "aiSetup.model.size", sizeParams: { size: "4.7 GB" }, planKey: "aiSetup.model.planInstalled" });
assert.deepEqual(setupModelView({ ...gemma, download_size_bytes: null, installed_size_estimate_bytes: null }).sizeKey, "aiSetup.model.sizeUnknown");
assert.equal(etaText(null), null);
assert.equal(etaText(0), null);
assert.deepEqual(etaText(27), { key: "aiSetup.eta.seconds", params: { seconds: 27 } });
assert.deepEqual(etaText(125), { key: "aiSetup.eta.minutes", params: { minutes: 2, seconds: 5 } });
assert.deepEqual(etaText(3725), { key: "aiSetup.eta.hours", params: { hours: 1, minutes: 2 } });
assert.equal(
  sanitizeDetail("Authorization: Bearer abc.def --api-key sk-123 then Bearer xyz"),
  "Authorization: Bearer [redacted] --api-key [redacted] then Bearer [redacted]",
);
assert.equal(sanitizeDetail(new Error("boom")), "Error: boom");

// ===== Error explanations: the backend's code first, then the words of an error without one =====
const ERROR_SAMPLES = [
  ["Pause or finish the translation before changing the AI model. [AI_SOURCE_LOCKED_DURING_TRANSLATION]", "AI_SOURCE_LOCKED", "error.aiSourceLocked"],
  ["The model is installed. Start it after the translation finishes. [AI_SOURCE_LOCKED_DURING_TRANSLATION]", "AI_SOURCE_LOCKED", "error.aiSourceLocked"],
  ["Insufficient disk space: need 5 GB [DISK_SPACE]", "DISK_SPACE", "aiSetup.error.diskSpace.title"],
  ["operation timed out while connecting", "TIMEOUT", "aiSetup.error.timeout.title"],
  ["Download request failed: dns error", "NETWORK_OFFLINE", "aiSetup.error.network.title"],
  ["HTTP_404 file not found", "HTTP_404", "aiSetup.error.notFound.title"],
  ["Server returned HTTP 503", "HTTP_FAILURE", "aiSetup.error.server.title"],
  ["Download incomplete: 10 of 20 bytes", "INCOMPLETE_DOWNLOAD", "aiSetup.error.incomplete.title"],
  ["Model checksum verification FAILED [CHECKSUM_MISMATCH]", "SHA256_MISMATCH", "aiSetup.error.checksum.title"],
  ["Failed to write model file", "FILE_WRITE_FAILED", "aiSetup.error.writeFailed.title"],
  ["The process cannot access the file because it is being used by another process", "FILE_LOCKED", "aiSetup.error.fileLocked.title"],
  ["llama-server failed to become ready", "LLAMA_SERVER_START_FAILED", "aiSetup.error.startFailed.title"],
  ["Model verification failed for the installed file", "MODEL_VERIFICATION_FAILED", "aiSetup.error.verifyFailed.title"],
  // Kept from the old order: the 404 rule's "not found" comes first and takes this message.
  ["AI runtime files not found after install", "HTTP_404", "aiSetup.error.notFound.title"],
  // The words of a path or a nested message never win over the code.
  ["Failed to finalize C:\\Users\\connect\\timeout\\model.gguf: access denied [FILE_WRITE_FAILED]", "FILE_WRITE_FAILED", "aiSetup.error.writeFailed.title"],
  ["Runtime engine zip checksum FAILED for llama-server [CHECKSUM_MISMATCH]", "SHA256_MISMATCH", "aiSetup.error.checksum.title"],
  ["llama-server exited before it was ready: failed to connect [LLAMA_SERVER_EXITED]", "LLAMA_SERVER_START_FAILED", "aiSetup.error.startFailed.title"],
  ["model.gguf is not readable: not found [RUNTIME_FILE_NOT_READABLE]", "MODEL_VERIFICATION_FAILED", "aiSetup.error.verifyFailed.title"],
  ["Download failed after 6 attempts: DNS resolution failed [DNS_FAILURE]", "NETWORK_OFFLINE", "aiSetup.error.network.title"],
  ["Something unexpected", "SETUP_FAILED", "aiSetup.error.failed.title"],
  ["", "SETUP_FAILED", "aiSetup.error.failed.title"],
];
for (const [text, code, titleKey] of ERROR_SAMPLES) {
  const classified = classifySetupError(text);
  assert.equal(classified.code, code, text);
  assert.equal(classified.titleKey, titleKey, text);
}

// ===== Every text the window can show exists in both languages, in that language only =====
const SHARED_NAMES = /\b(?:AI|Kotone|[KMG]?B)\b/g;
const PLACEHOLDER = /\{\w+\}/g;
const setupKeys = [
  ...translationKeys("th").filter((key) => key.startsWith("aiSetup.") || key.startsWith("kotone.setup")),
  "dialogue.cancel", "dialogue.close", "run.retry", "error.aiSourceLocked",
];
const reachable = new Set([
  ...Object.values(SETUP_PHASE).flatMap((phase) => {
    const screen = setupScreen(phase, { developerMode: true });
    return [screen.stageKey, screen.statusKey, screen.companion.messageKey, screen.actions.start?.labelKey, screen.actions.cancelKey].filter(Boolean);
  }),
  ...ERROR_SAMPLES.flatMap(([text]) => [classifySetupError(text).titleKey, classifySetupError(text).adviceKey]),
]);
for (const key of reachable) assert.ok(setupKeys.includes(key), `${key} is a setup window text`);
for (const language of SUPPORTED_UI_LANGUAGES) {
  setUiLanguage(language);
  for (const key of setupKeys) {
    const text = t(key, { count: 2 });
    assert.notEqual(text, key, `${language}: ${key} has text`);
    if (language === "th") assert.doesNotMatch(text.replace(PLACEHOLDER, "").replace(SHARED_NAMES, ""), /[A-Za-z]/, `th ${key} has no English words`);
    else assert.doesNotMatch(text, /[฀-๿]/, `en ${key} has no Thai`);
  }
}
setUiLanguage("th");

// ===== Static markup: themed like the Control Center, every text translated =====
const html = readFileSync(new URL("./setup.html", import.meta.url), "utf8");
assert.match(html, /<html lang="th">/, "the setup window follows the saved theme instead of a locked one");
assert.doesNotMatch(html, /data-theme=/);
assert.ok(html.indexOf('<script src="theme-boot.js"></script>') !== -1 && html.indexOf('<script src="theme-boot.js"></script>') < html.indexOf('href="styles.css"'), "theme-boot.js runs before the first paint");
assert.doesNotMatch(html, /\sstyle=/i, "no inline style attribute (CSP style-src 'self')");
const VOID_ELEMENTS = new Set(["br", "img", "input", "link", "meta"]);
const LETTERS = /[A-Za-z฀-๿]/;
const bodyStart = html.indexOf("<body");
const stack = [];
const token = /<!--[\s\S]*?-->|<(\/?)([a-zA-Z][\w-]*)([^>]*?)(\/?)>|([^<]+)/g;
token.lastIndex = bodyStart;
const attributes = (source) => Object.fromEntries([...source.matchAll(/([\w:-]+)(?:\s*=\s*"([^"]*)")?/g)].map((match) => [match[1], match[2] ?? ""]));
let match;
let textCount = 0;
while ((match = token.exec(html))) {
  const [, closing, tag, attributeSource, selfClosing, text] = match;
  if (text !== undefined) {
    if (!LETTERS.test(text)) continue;
    const owner = stack.at(-1);
    assert.ok(owner?.attributes["data-i18n"], `"${text.trim()}" in <${owner?.name}> goes through the UI text layer`);
    assert.equal(text.trim(), t(owner.attributes["data-i18n"]), `the markup holds the Thai text of ${owner.attributes["data-i18n"]}`);
    textCount += 1;
    continue;
  }
  if (!tag) continue;
  const name = tag.toLowerCase();
  if (closing) {
    while (stack.length && stack.pop().name !== name);
    continue;
  }
  const element = { name, attributes: attributes(attributeSource) };
  for (const attribute of ["aria-label", "title", "placeholder"]) {
    if (element.attributes[attribute] === undefined) continue;
    assert.ok(element.attributes[`data-i18n-${attribute}`], `the ${attribute} of <${name}> is translated`);
    assert.equal(element.attributes[attribute], t(element.attributes[`data-i18n-${attribute}`]));
  }
  if (!selfClosing && !VOID_ELEMENTS.has(name)) stack.push(element);
}
assert.ok(textCount > 20, "the markup texts were checked");
for (const id of ["setup-technical-details", "setup-error-technical"]) {
  assert.match(html, new RegExp(`<details id="${id}" class="setup-technical-details hidden" data-developer-only>`), `#${id} shows in developer mode only`);
}
for (const id of ["setup-current-model", "setup-install-target", "setup-runtime-executable-path", "setup-model-file-path"]) {
  const detailsStart = html.indexOf('<details id="setup-technical-details"');
  const position = html.indexOf(`id="${id}"`);
  assert.ok(position > detailsStart && position < html.indexOf("</details>", detailsStart), `#${id} is inside the technical details`);
}
assert.match(html, /role="progressbar" aria-valuemin="0" aria-valuemax="100"/);
