// The choice of the AI that translates games: its readiness, its waiting texts, and the payloads of
// the Gemini estimate and the Google Colab files.
import assert from "node:assert/strict";
import {
  k4ModelStartBlocker,
  knownErrorText,
  nextGeminiDay,
  normalizeTranslationEngine,
  TRANSLATION_ENGINES,
} from "./control-center-profile-validation.js";
import { t } from "./i18n.js";
import { AI_FAILED, AI_MISSING, AI_READY, AI_UNKNOWN } from "./control-center/game-card-state.js";
import {
  cloudPhase,
  ENGINE,
  ENGINE_CHOICES,
  ENGINE_TEXT_KEYS,
  engineReadiness,
  engineStartBlocker,
  normalizeColabImport,
  normalizeColabNotebook,
  normalizeGeminiEstimate,
} from "./control-center/engine-view.js";
import { wizardAiView } from "./control-center/wizard-steps.js";

const installed = { runtime_status: { installed_state: "installed" } };
const missing = { runtime_status: { installed_state: "not_installed" } };
const engine = (value) => normalizeTranslationEngine(value);

assert.deepEqual([...ENGINE_CHOICES], [ENGINE.LOCAL, ENGINE.GEMINI, ENGINE.COLAB]);
for (const choice of TRANSLATION_ENGINES) {
  for (const key of Object.values(ENGINE_TEXT_KEYS[choice])) assert.notEqual(t(key), key, `${key} has a text`);
}

assert.equal(engine(undefined), null);
assert.equal(engine({ engine: "cloud" }), null);
const gemini = engine({ engine: "gemini", gemini_key: "AQ...gg", gemini_key_error: null, gemini_model: "Gemini 4 Hydrogen" });
assert.deepEqual(gemini, { engine: "gemini", geminiKey: "AQ...gg", geminiKeyError: null, geminiModel: "Gemini 4 Hydrogen" });
const noKey = engine({ engine: "gemini", gemini_key: null });
const unreadable = engine({ engine: "gemini", gemini_key_error: "access denied" });
const colab = engine({ engine: "colab" });
const local = engine({ engine: "local" });

// Another AI than the local one does not wait for the local model.
assert.deepEqual([null, local, gemini, noKey, unreadable, colab].map((status) => engineReadiness(status, missing)), [AI_MISSING, AI_MISSING, AI_READY, AI_MISSING, AI_FAILED, AI_READY]);
assert.equal(engineReadiness(local, installed), AI_READY);
assert.equal(engineReadiness(null, undefined), AI_UNKNOWN);
assert.equal(engineStartBlocker(local, missing), k4ModelStartBlocker(missing));
assert.equal(engineStartBlocker(local, installed), null);
assert.equal(engineStartBlocker(gemini, missing), null);
assert.equal(engineStartBlocker(colab, missing), null);
assert.equal(engineStartBlocker(noKey, installed), t("error.cloudKeyMissing"));
assert.equal(engineStartBlocker(unreadable, installed), t("engine.gemini.keyUnreadable"));

assert.deepEqual(cloudPhase("cloud_waiting", "41"), { key: "progress.phase.cloudWaiting", params: { seconds: "41" } });
assert.deepEqual(cloudPhase("cloud_model_changed", "Gemini 3.8 Flash"), { key: "progress.phase.cloudModelChanged", params: { model: "Gemini 3.8 Flash" } });
assert.equal(cloudPhase("translation_in_progress", ""), null);

// A cloud AI's own codes come before the one of the stopped run.
const stopped = (code) => knownErrorText(`K4 generation stopped after 80/200 units; translated lines are saved for resume: Google said no [${code}] [K4_GENERATION_INTERRUPTED]`);
assert.equal(stopped("CLOUD_NO_CREDIT").key, "error.cloudNoCredit");
assert.equal(stopped("CLOUD_KEY_REJECTED").key, "error.cloudKeyRejected");
const daily = stopped("CLOUD_DAILY_LIMIT");
assert.equal(daily.key, "error.cloudDailyLimit");
assert.match(daily.params.time, /\d/);
// Midnight in California is 08:00 UTC in winter and 07:00 UTC in summer.
assert.equal(nextGeminiDay(new Date("2026-12-14T04:30:15Z")).toISOString(), "2026-12-14T08:00:00.000Z");
assert.equal(nextGeminiDay(new Date("2026-12-14T08:00:01Z")).toISOString(), "2026-12-15T08:00:00.000Z");
assert.equal(nextGeminiDay(new Date("2026-07-01T12:00:00Z")).toISOString(), "2026-07-02T07:00:00.000Z");

assert.deepEqual(normalizeGeminiEstimate({ lines: 3258, requests: 41, paid_cost_usd: 1.5 }), { lines: 3258, requests: 41, cost: 1.5 });
for (const wrong of [null, {}, { lines: 1, requests: 1 }, { lines: 1, requests: -1, paid_cost_usd: 0 }]) assert.throws(() => normalizeGeminiEstimate(wrong));
assert.deepEqual(normalizeColabNotebook({ path: "C:\\x.ipynb", file_name: "x.ipynb", open_lines: 5 }), { path: "C:\\x.ipynb", fileName: "x.ipynb", openLines: 5 });
assert.throws(() => normalizeColabNotebook({ path: "C:\\x.ipynb", file_name: "", open_lines: 5 }));
assert.equal(normalizeColabImport(null), null);
assert.deepEqual(normalizeColabImport({ translated: 4, rejected: 1 }), { translated: 4, rejected: 1 });
assert.throws(() => normalizeColabImport({ translated: "4", rejected: 1 }));

// The wizard's AI step goes on with a key or with Colab, also without a local model.
assert.equal(wizardAiView({ engine: ENGINE.COLAB, ai: AI_READY }).canContinue, true);
assert.equal(wizardAiView({ engine: ENGINE.GEMINI, ai: AI_READY }).canContinue, true);
const asksKey = wizardAiView({ engine: ENGINE.GEMINI, ai: AI_MISSING });
assert.deepEqual([asksKey.canContinue, asksKey.reasonKey, asksKey.setupButton], [false, "wizard.ai.needsKey", false]);
assert.equal(wizardAiView({ ai: AI_MISSING }).setupButton, true, "the local AI still offers its setup");

console.log("engine view tests passed");
