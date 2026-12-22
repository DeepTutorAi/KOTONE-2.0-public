// The choice of the AI that translates games: one card for each, and below them what the chosen one
// needs. The AI page and the add-game wizard's AI step both show it, and stay the same.

import { clearTranslatedText, setMessageText, setTranslatedAttribute, setTranslatedText } from "../i18n.js";
import { userFacingErrorMessage } from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { k4PipelineStatus } from "./state.js";
import { refreshK4StaticPipelineStatus } from "./k4-pipeline.js";
import { redrawKeepingFocus } from "./kotone-dialogue.js";
import { ENGINE, ENGINE_CHOICES, ENGINE_TEXT_KEYS } from "./engine-view.js";

const GEMINI_PROVIDER = "gemini";
// The parts of each place that shows the choice (buildChooser), by its host element.
const choosers = new Map();
// Shared by every chooser. `busy` is "engine" while the choice is saved, "key" while a key is
// checked or removed, or "". `picked` is a choice that is not saved yet. `replacing` shows the key
// field although a key is saved.
let busy = "";
let picked = null;
let replacing = false;
let error = null;
let typedKey = "";

/** The chosen AI as the backend knows it: { engine, geminiKey, ... } (normalizeTranslationEngine), or null. */
export function translationEngine() {
  return k4PipelineStatus?.translation_engine ?? null;
}

export function chosenEngine() {
  return translationEngine()?.engine ?? ENGINE.LOCAL;
}

function element(tag, className = "", textKey = null) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (textKey) setTranslatedText(node, textKey);
  return node;
}

function button(className, textKey, onClick) {
  const node = element("button", `cc-btn ${className}`, textKey);
  node.type = "button";
  node.addEventListener("click", onClick);
  return node;
}

// Runs one change of the choice or the key; only one runs at a time.
async function change(kind, work) {
  if (busy) return;
  busy = kind;
  error = null;
  renderEngineChoosers();
  try {
    await work();
  } catch (err) {
    error = userFacingErrorMessage(err);
  }
  // The answer also redraws the cards, the wizard and the Game page, which depend on the choice.
  await refreshK4StaticPipelineStatus();
  busy = "";
  renderEngineChoosers();
}

// The arrow keys can pass a card before its choice is saved, so the last one picked is saved too.
async function chooseEngine(engine) {
  picked = engine;
  if (busy) return;
  while (picked) {
    const saving = picked;
    await change("engine", () => invoke("set_app_settings", { update: { translationEngine: saving } }));
    if (picked === saving) picked = null;
  }
  renderEngineChoosers();
}

const saveKey = () => change("key", async () => {
  await invoke("save_gemini_key", { apiKey: typedKey });
  typedKey = "";
  replacing = false;
});

const removeKey = () => change("key", async () => {
  await invoke("remove_cloud_provider_api_key", { providerKind: GEMINI_PROVIDER });
  replacing = false;
});

function replaceKey(replace) {
  replacing = replace;
  typedKey = "";
  error = null;
  renderEngineChoosers();
}

function openKeyPage() {
  invoke("open_gemini_key_page").catch((err) => {
    error = userFacingErrorMessage(err);
    renderEngineChoosers();
  });
}

function buildChooser(host, localPanels) {
  const name = `engine-${host.id}`;
  const cards = element("div", "cc-engine-cards");
  cards.setAttribute("role", "radiogroup");
  setTranslatedAttribute(cards, "aria-label", "engine.choose");
  const radios = ENGINE_CHOICES.map((engine) => {
    const card = element("label", "cc-engine-card");
    card.dataset.engine = engine;
    const radio = element("input");
    radio.type = "radio";
    radio.name = name;
    radio.value = engine;
    radio.addEventListener("change", () => void chooseEngine(engine));
    card.append(
      radio,
      element("strong", "cc-engine-title", ENGINE_TEXT_KEYS[engine].title),
      element("span", "cc-engine-text", ENGINE_TEXT_KEYS[engine].text),
    );
    cards.appendChild(card);
    return radio;
  });

  const gemini = element("div", "cc-engine-panel");
  const saved = element("div", "cc-engine-key-saved");
  const savedText = element("p", "cc-progress-headline");
  savedText.id = `${name}-saved`;
  savedText.dataset.tone = "success";
  savedText.tabIndex = -1;
  const savedActions = element("div", "cc-run-actions");
  const replace = button("cc-btn-secondary", "engine.gemini.replace", () => replaceKey(true));
  const remove = button("cc-btn-secondary", "engine.gemini.remove", () => void removeKey());
  savedActions.append(replace, remove);
  saved.append(savedText, savedActions);

  const form = element("form", "cc-engine-key-form");
  const label = element("label", "cc-field-label", "engine.gemini.key");
  const input = element("input", "cc-text-input");
  input.type = "password";
  input.id = `${name}-key`;
  input.autocomplete = "off";
  input.spellcheck = false;
  label.htmlFor = input.id;
  input.addEventListener("input", () => {
    typedKey = input.value;
    renderEngineChoosers();
  });
  const formActions = element("div", "cc-run-actions");
  const save = element("button", "cc-btn cc-btn-primary");
  save.type = "submit";
  const getKey = button("cc-btn-secondary", "engine.gemini.getKey", openKeyPage);
  const cancel = button("cc-btn-secondary", "dialogue.cancel", () => replaceKey(false));
  formActions.append(save, getKey, cancel);
  form.append(label, input, element("p", "cc-settings-note", "engine.gemini.keyHelp"), formActions);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!typedKey.trim()) return;
    // The field keeps the focus while the key is tried, ready to correct a key that is refused.
    input.focus();
    void saveKey();
  });
  gemini.append(saved, form, element("p", "cc-settings-note", "engine.gemini.privacy"));

  const colab = element("div", "cc-engine-panel");
  colab.append(element("p", "cc-settings-note", "engine.colab.how"), element("p", "cc-settings-note", "engine.colab.privacy"));

  const errorText = element("p", "cc-analysis-error hidden");
  errorText.setAttribute("role", "alert");
  // Above the key field, so a refused key says why without scrolling.
  host.replaceChildren(cards, errorText, gemini, colab);
  return { radios, localPanels, gemini, saved, savedText, replace, remove, form, input, save, cancel, colab, errorText };
}

function drawChooser(chooser) {
  const status = translationEngine();
  const engine = picked ?? chosenEngine();
  for (const radio of chooser.radios) {
    radio.checked = radio.value === engine;
    radio.disabled = busy === "key" || !status;
  }
  chooser.localPanels?.classList.toggle("hidden", engine !== ENGINE.LOCAL);
  const asksKey = !status?.geminiKey || replacing;
  chooser.gemini.classList.toggle("hidden", engine !== ENGINE.GEMINI);
  chooser.saved.classList.toggle("hidden", asksKey);
  chooser.form.classList.toggle("hidden", !asksKey);
  setTranslatedText(chooser.savedText, "engine.gemini.saved", { key: status?.geminiKey || "" });
  setTranslatedText(chooser.save, busy === "key" ? "engine.gemini.checking" : "engine.gemini.save");
  if (chooser.input.value !== typedKey) chooser.input.value = typedKey;
  chooser.input.readOnly = busy === "key";
  chooser.save.disabled = Boolean(busy) || !typedKey.trim();
  chooser.replace.disabled = Boolean(busy);
  chooser.remove.disabled = Boolean(busy);
  chooser.cancel.classList.toggle("hidden", !status?.geminiKey);
  chooser.colab.classList.toggle("hidden", engine !== ENGINE.COLAB);
  const shownError = error || (engine === ENGINE.GEMINI && status?.geminiKeyError ? { key: "engine.gemini.keyUnreadable", params: {} } : null);
  if (shownError) {
    setMessageText(chooser.errorText, shownError);
  } else {
    clearTranslatedText(chooser.errorText);
    chooser.errorText.textContent = "";
  }
  chooser.errorText.classList.toggle("hidden", !shownError);
}

/** Draws the choice into `host`. `localPanels` is about the local AI and shows with that choice only. */
export function renderEngineChooser(host, localPanels) {
  if (!host) return;
  if (!choosers.has(host)) choosers.set(host, buildChooser(host, localPanels));
  renderEngineChoosers();
}

/** Draws every place that shows the choice again. */
export function renderEngineChoosers() {
  for (const chooser of choosers.values()) {
    // A key field that hides once its key is saved gives the focus to the text that says so.
    redrawKeepingFocus(() => drawChooser(chooser), `#${chooser.savedText.id}`);
  }
}
