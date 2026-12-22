// Checks the Control Center shell components (Kotone companion, dialogue box, toasts), the
// rail section of every page and the UI text keys, using a minimal stand-in for the DOM.
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { mock } from "node:test";
import {
  applyTranslations,
  clearTranslatedText,
  setMessageText,
  setTranslatedAttribute,
  setTranslatedLabel,
  setTranslatedText,
  setUiLanguage,
  t,
  translationKeys,
} from "./i18n.js";
import {
  appendTranslatedMeta,
  setOptionalMessage,
  setOptionalTranslatedMessage,
} from "./control-center/dom.js";
import {
  KOTONE_POSE_FILES,
  kotonePoseSource,
  libraryCompanionView,
  renderKotoneCompanion,
} from "./control-center/kotone-companion.js";
import {
  askKotone,
  dialogueTabTarget,
  normalizeDialogueChoices,
  restoreFocus,
} from "./control-center/kotone-dialogue.js";
import { showToast, TOAST_DISMISS_MS, TOAST_STACK_LIMIT } from "./control-center/toast.js";
import {
  announce,
  PHASE_CORRECTION_MS,
  PROGRESS_ANNOUNCE_INTERVAL_MS,
  shouldAnnounce,
  SPOKEN_TEXT_CLEAR_MS,
} from "./control-center/live-announcer.js";
import { DEVELOPER_PAGES, railSectionForPage } from "./control-center/navigation.js";

class FakeClassList {
  constructor() { this.names = new Set(); }
  add(...names) { for (const name of names) this.names.add(name); }
  remove(...names) { for (const name of names) this.names.delete(name); }
  toggle(name, force = !this.names.has(name)) {
    if (force) this.names.add(name);
    else this.names.delete(name);
    return force;
  }
  contains(name) { return this.names.has(name); }
}

class FakeElement {
  constructor(tagName) {
    this.tagName = tagName;
    this.children = [];
    this.parent = null;
    this.classList = new FakeClassList();
    this.attributes = new Map();
    this.listeners = new Map();
    this.dataset = {};
    this.className = "";
    this.textContent = "";
    this.open = false;
    this.isConnected = true;
    this.rendered = true;
  }
  checkVisibility() { return this.rendered; }
  setAttribute(name, value) { this.attributes.set(name, String(value)); }
  getAttribute(name) { return this.attributes.has(name) ? this.attributes.get(name) : null; }
  removeAttribute(name) { this.attributes.delete(name); }
  addEventListener(type, listener) {
    if (!this.listeners.has(type)) this.listeners.set(type, []);
    this.listeners.get(type).push(listener);
  }
  dispatch(type, init = {}) {
    const event = { type, target: this, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, ...init };
    for (const listener of this.listeners.get(type) || []) listener(event);
    return event;
  }
  append(...nodes) {
    for (const node of nodes) {
      node.remove();
      node.parent = this;
      this.children.push(node);
    }
  }
  appendChild(node) { this.append(node); return node; }
  replaceChildren(...nodes) {
    for (const child of this.children) child.parent = null;
    this.children = [];
    this.append(...nodes);
  }
  remove() {
    if (!this.parent) return;
    this.parent.children = this.parent.children.filter((child) => child !== this);
    this.parent = null;
  }
  focus() { globalThis.document.activeElement = this; }
  showModal() {
    if (this.open) throw new Error("InvalidStateError: the dialog is already open");
    this.open = true;
  }
  // Browsers fire the close event in a later task, after close() returned.
  close() {
    if (!this.open) return;
    this.open = false;
    setImmediate(() => this.dispatch("close"));
  }
}

const elementsBySelector = new Map();
globalThis.document = {
  activeElement: null,
  querySelector: (selector) => elementsBySelector.get(selector) ?? null,
  createElement: (tagName) => new FakeElement(tagName),
};
const nextTask = () => new Promise((resolve) => setImmediate(resolve));

// Kotone poses: every pose has its image in the app's own asset folder.
assert.deepEqual(Object.keys(KOTONE_POSE_FILES).sort(), [
  "empty-library", "error", "idle", "model-installing", "scanning", "success", "translating", "welcome",
]);
for (const pose of Object.keys(KOTONE_POSE_FILES)) {
  const source = kotonePoseSource(pose);
  assert.match(source, /^assets\/ui\/kotone-[\w-]+\.webp$/);
  assert.ok(existsSync(new URL(source, import.meta.url)), `${source} exists`);
}
assert.equal(kotonePoseSource("welcome"), "assets/ui/kotone-dashboard-portrait.webp");
assert.equal(kotonePoseSource("empty-library"), "assets/ui/kotone-empty-no-game.webp");
assert.throws(() => kotonePoseSource("toString"), /Unknown Kotone pose/);
assert.throws(() => kotonePoseSource("happy"), /Unknown Kotone pose/);

// Library companion: unknown never reads as empty, and an error wins.
assert.deepEqual(libraryCompanionView({ loaded: false, loading: false, failed: false, gameCount: 0 }), { pose: "idle", messageKey: "kotone.libraryLoading" });
assert.deepEqual(libraryCompanionView({ loaded: false, loading: true, failed: false, gameCount: 0 }), { pose: "idle", messageKey: "kotone.libraryLoading" });
assert.deepEqual(libraryCompanionView({ loaded: true, loading: true, failed: false, gameCount: 0 }), { pose: "idle", messageKey: "kotone.libraryLoading" });
assert.deepEqual(libraryCompanionView({ loaded: true, loading: false, failed: false, gameCount: 0 }), { pose: "empty-library", messageKey: "kotone.libraryEmpty" });
assert.deepEqual(libraryCompanionView({ loaded: true, loading: true, failed: false, gameCount: 2 }), { pose: "welcome", messageKey: "kotone.libraryWelcome" });
assert.deepEqual(libraryCompanionView({ loaded: true, loading: false, failed: false, gameCount: 2 }), { pose: "welcome", messageKey: "kotone.libraryWelcome" });
assert.deepEqual(libraryCompanionView({ loaded: false, loading: false, failed: true, gameCount: 0 }), { pose: "error", messageKey: "kotone.libraryError" });
assert.deepEqual(libraryCompanionView({ loaded: true, loading: false, failed: true, gameCount: 3 }), { pose: "error", messageKey: "kotone.libraryError" });

// Library companion with game cards: a running translation first, then a game with a problem,
// a game whose folder is gone, a finished translation, and otherwise the welcome line.
const card = (name, state, percent = null) => ({ name, state, percent });
const loadedLibrary = { loaded: true, loading: false, failed: false, gameCount: 4 };
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "translated"), card("B", "error"), card("C", "translating", 45)] }),
  { pose: "translating", messageKey: "kotone.libraryTranslating", messageParams: { name: "C", percent: 45 } },
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "translated"), card("B", "missing"), card("C", "error")] }),
  { pose: "error", messageKey: "kotone.libraryGameError", messageParams: { name: "C" } },
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "translated"), card("B", "missing")] }),
  { pose: "error", messageKey: "kotone.libraryGameMissing", messageParams: { name: "B" } },
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "translated"), card("B", "changed")] }),
  { pose: "idle", messageKey: "kotone.libraryGameChanged", messageParams: { name: "B" } },
  "a game updated since its translation is neither missing nor a problem",
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "missing"), card("B", "installed")] }),
  { pose: "error", messageKey: "kotone.libraryGameMissing", messageParams: { name: "A" } },
  "a game whose folder is gone keeps the missing line",
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "installed"), card("B", "translated")] }),
  { pose: "success", messageKey: "kotone.libraryTranslated", messageParams: { name: "B" } },
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "installed"), card("B", "unknown"), card("C", "paused", 10)] }),
  { pose: "welcome", messageKey: "kotone.libraryWelcome" },
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, failed: true, cards: [card("C", "translating", 45)] }),
  { pose: "error", messageKey: "kotone.libraryError" },
  "a library error wins over the cards",
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "translated"), card("B", "translating", null, "gameCard.state.starting")] }),
  { pose: "translating", messageKey: "kotone.libraryPreparing", messageParams: { name: "B" } },
  "a translation that has no percent yet is getting ready, not 0% done",
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "error"), card("B", "installing", null, "gameCard.state.installing")] }),
  { pose: "translating", messageKey: "kotone.libraryInstalling", messageParams: { name: "B" } },
  "an install in progress comes before a game with a problem",
);
assert.deepEqual(
  libraryCompanionView({ ...loadedLibrary, cards: [card("A", "installing"), card("B", "translating", 30)] }),
  { pose: "translating", messageKey: "kotone.libraryTranslating", messageParams: { name: "B", percent: 30 } },
  "a running translation with a percent comes first",
);

// Companion rendering: the bubble keeps its text key, a hidden polite region beside it speaks new
// lines, and only a pose change replaces the image. Spoken text is weighed after the task.
setUiLanguage("th");
const companion = new FakeElement("div");
renderKotoneCompanion(companion, { pose: "welcome", messageKey: "kotone.libraryWelcome" });
await nextTask();
const [poseFrame, bubble, spoken] = companion.children;
const firstImage = poseFrame.children[0];
assert.equal(firstImage.src, "assets/ui/kotone-dashboard-portrait.webp");
assert.equal(firstImage.alt, "");
assert.equal(bubble.getAttribute("aria-live"), null, "the visible bubble is not itself a live region");
assert.equal(spoken.getAttribute("aria-live"), "polite");
assert.equal(spoken.className, "cc-visually-hidden");
assert.equal(spoken.textContent, "", "the first line is shown, not read out");
assert.equal(bubble.getAttribute("data-i18n"), "kotone.libraryWelcome");
assert.equal(bubble.textContent, t("kotone.libraryWelcome"));
renderKotoneCompanion(companion, { pose: "welcome", messageKey: "kotone.libraryWelcome" });
assert.equal(poseFrame.children[0], firstImage, "an unchanged pose keeps its image");
assert.equal(poseFrame.children.length, 1);
renderKotoneCompanion(companion, { pose: "empty-library", messageKey: "kotone.libraryEmpty" });
await nextTask();
assert.deepEqual(companion.children, [poseFrame, bubble, spoken], "the bubble and the live region stay in place");
assert.notEqual(poseFrame.children[0], firstImage);
assert.equal(poseFrame.children[0].src, "assets/ui/kotone-empty-no-game.webp");
assert.equal(bubble.textContent, t("kotone.libraryEmpty"));
assert.equal(spoken.textContent, t("kotone.libraryEmpty"), "a new line is spoken at once");
// Crossfade: the old pose stays behind the new one, marked as leaving, until its fade-out ends.
assert.deepEqual(poseFrame.children, [poseFrame.children[0], firstImage]);
assert.ok(firstImage.classList.contains("cc-companion-image--leaving"));
assert.ok(!poseFrame.children[0].classList.contains("cc-companion-image--leaving"));
firstImage.dispatch("animationend");
assert.equal(firstImage.parent, null, "the old pose leaves when its fade-out ends");
assert.equal(poseFrame.children.length, 1);
assert.throws(() => renderKotoneCompanion(companion, { pose: "happy", messageKey: "kotone.libraryEmpty" }), /Unknown Kotone pose/);
assert.equal(poseFrame.children[0].src, "assets/ui/kotone-empty-no-game.webp", "a bad pose changes nothing");
// Two quick pose changes keep at most one leaving image.
renderKotoneCompanion(companion, { pose: "idle", messageKey: "kotone.libraryEmpty" });
renderKotoneCompanion(companion, { pose: "scanning", messageKey: "kotone.libraryEmpty" });
assert.deepEqual(poseFrame.children.map((image) => image.src), ["assets/ui/kotone-status-scanning.webp", "assets/ui/kotone-status-idle.webp"]);
// With reduced motion the old pose goes at once.
globalThis.window = { matchMedia: (query) => ({ matches: query === "(prefers-reduced-motion: reduce)" }) };
renderKotoneCompanion(companion, { pose: "empty-library", messageKey: "kotone.libraryEmpty" });
assert.deepEqual(poseFrame.children.map((image) => image.src), ["assets/ui/kotone-empty-no-game.webp"], "no crossfade under reduced motion");
delete globalThis.window;

// A line with a game name and percent keeps its params, so a language switch re-translates it.
// A new percent updates the bubble at once but is spoken at most once per interval.
const realNow = Date.now;
let fakeNow = realNow();
Date.now = () => fakeNow;
renderKotoneCompanion(companion, { pose: "translating", messageKey: "kotone.libraryTranslating", messageParams: { name: "Alpha", percent: 45 } });
await nextTask();
assert.equal(bubble.textContent, t("kotone.libraryTranslating", { name: "Alpha", percent: 45 }));
assert.equal(spoken.textContent, bubble.textContent, "a new line is spoken");
assert.match(bubble.textContent, /Alpha/);
assert.match(bubble.textContent, /45%/);
assert.equal(bubble.getAttribute("data-i18n"), "kotone.libraryTranslating");
assert.deepEqual(JSON.parse(bubble.getAttribute("data-i18n-params")), { name: "Alpha", percent: 45 });
fakeNow += 1000;
renderKotoneCompanion(companion, { pose: "translating", messageKey: "kotone.libraryTranslating", messageParams: { name: "Alpha", percent: 46 } });
await nextTask();
assert.match(bubble.textContent, /46%/, "a new percent updates the bubble");
assert.match(spoken.textContent, /45%/, "a percent a second later is not spoken");
fakeNow += PROGRESS_ANNOUNCE_INTERVAL_MS;
renderKotoneCompanion(companion, { pose: "translating", messageKey: "kotone.libraryTranslating", messageParams: { name: "Alpha", percent: 47 } });
renderKotoneCompanion(companion, { pose: "translating", messageKey: "kotone.libraryTranslating", messageParams: { name: "Alpha", percent: 48 } });
await nextTask();
assert.match(spoken.textContent, /48%/, "after the interval the last percent of the task is spoken");
Date.now = realNow;

// Spoken progress (live-announcer.js): a new key at once, the same key with new numbers only after
// the interval, the same text never twice; the first message of a scope is only remembered.
assert.equal(PROGRESS_ANNOUNCE_INTERVAL_MS >= 3000, true, "progress is spoken at most every few seconds");
assert.equal(shouldAnnounce(null, { key: "a", text: "A" }, 0), true);
assert.equal(shouldAnnounce({ key: "a", text: "A 1", at: 0 }, { key: "b", text: "B" }, 1), true);
assert.equal(shouldAnnounce({ key: "a", text: "A 1", at: 0 }, { key: "a", text: "A 2" }, PROGRESS_ANNOUNCE_INTERVAL_MS - 1), false);
assert.equal(shouldAnnounce({ key: "a", text: "A 1", at: 0 }, { key: "a", text: "A 2" }, PROGRESS_ANNOUNCE_INTERVAL_MS), true);
assert.equal(shouldAnnounce({ key: "a", text: "A 1", at: 0 }, { key: "a", text: "A 1" }, PROGRESS_ANNOUNCE_INTERVAL_MS * 2), false);
assert.equal(shouldAnnounce({ key: "a", text: "A 1", at: 0 }, { key: "b", text: "" }, 1), false);
const region = new FakeElement("p");
announce(region, { key: "a", text: "A 1", scope: "game-1" }, 0);
await nextTask();
assert.equal(region.textContent, "", "opening a view does not read its state");
announce(region, { key: "b", text: "B 1", scope: "game-1" }, 10);
announce(region, { key: "b", text: "B 2", scope: "game-1" }, 11);
assert.equal(region.textContent, "", "nothing is spoken before the task ends");
await nextTask();
assert.equal(region.textContent, "B 2", "only the last message of a task is spoken");
announce(region, { key: "c", text: "C", scope: "game-2" }, 20);
await nextTask();
assert.equal(region.textContent, "", "another game starts a new baseline");
announce(null, { key: "c", text: "C" }, 30);

// A new phase spoken with numbers read before its event is corrected by the redraw that follows
// soon after; the correction is not corrected again, and later numbers wait for the interval.
assert.equal(PROGRESS_ANNOUNCE_INTERVAL_MS >= 30000, true, "a long translation is not read out every few seconds");
assert.equal(PHASE_CORRECTION_MS < PROGRESS_ANNOUNCE_INTERVAL_MS, true);
const spokenPhase = { key: "paused", text: "Paused at 40", at: 0, newPhase: true };
assert.equal(shouldAnnounce(spokenPhase, { key: "paused", text: "Paused at 64" }, PHASE_CORRECTION_MS - 1), true, "a quick same-phase redraw corrects the spoken numbers");
assert.equal(shouldAnnounce(spokenPhase, { key: "paused", text: "Paused at 64" }, PHASE_CORRECTION_MS), false, "a later count waits for the interval");
assert.equal(shouldAnnounce({ ...spokenPhase, newPhase: false }, { key: "paused", text: "Paused at 64" }, 1), false, "only a new phase is corrected");
mock.timers.enable({ apis: ["setTimeout"] });
const pauseRegion = new FakeElement("p");
announce(pauseRegion, { key: "translating", text: "Translating 60", scope: "game-1" }, 0);
await nextTask();
announce(pauseRegion, { key: "paused", text: "Paused at 40", scope: "game-1" }, 100);
await nextTask();
assert.equal(pauseRegion.textContent, "Paused at 40", "the new phase is spoken at once");
announce(pauseRegion, { key: "paused", text: "Paused at 64", scope: "game-1" }, 400);
await nextTask();
assert.equal(pauseRegion.textContent, "Paused at 64", "the corrected count replaces the stale one");
announce(pauseRegion, { key: "paused", text: "Paused at 65", scope: "game-1" }, 600);
await nextTask();
assert.equal(pauseRegion.textContent, "Paused at 64", "a correction is not corrected again");
// The spoken copy leaves the hidden region once it was read, so browse mode finds no stale or
// second copy of the visible text, for example after a language switch.
mock.timers.tick(SPOKEN_TEXT_CLEAR_MS - 1);
assert.equal(pauseRegion.textContent, "Paused at 64");
mock.timers.tick(1);
assert.equal(pauseRegion.textContent, "", "the spoken copy is emptied after it was read");
mock.timers.reset();

// Translated messages keep their key and params, so a language switch translates them again;
// plain text such as a backend error replaces the key, so a switch cannot bring an old message back.
const message = new FakeElement("p");
elementsBySelector.set("#message", message);
setOptionalTranslatedMessage("#message", "game.removeError", { reason: "busy" });
assert.equal(message.textContent, t("game.removeError", { reason: "busy" }));
assert.equal(message.getAttribute("data-i18n"), "game.removeError");
assert.deepEqual(JSON.parse(message.getAttribute("data-i18n-params")), { reason: "busy" });
assert.equal(message.classList.contains("hidden"), false);
setOptionalMessage("#message", "The backend refused it");
assert.equal(message.textContent, "The backend refused it");
assert.equal(message.getAttribute("data-i18n"), null);
assert.equal(message.getAttribute("data-i18n-params"), null);
setOptionalMessage("#message", "");
assert.equal(message.classList.contains("hidden"), true);
elementsBySelector.delete("#message");

// A message ({ key, params } or { text }) is shown the same way: a keyed one, also one given as a
// placeholder value, is translated again after a language switch; plain text drops an older key.
const runError = new FakeElement("p");
setMessageText(runError, { key: "game.removeError", params: { reason: { key: "error.profileBusy", params: {} } } });
assert.equal(runError.textContent, t("game.removeError", { reason: t("error.profileBusy") }));
setUiLanguage("en");
applyTranslations({ querySelectorAll: (selector) => (selector === "[data-i18n]" ? [runError] : []) });
assert.equal(runError.textContent, t("game.removeError", { reason: t("error.profileBusy") }), "the nested reason follows the new language");
assert.doesNotMatch(runError.textContent, /[฀-๿]/, "no Thai is left in English");
setUiLanguage("th");
setMessageText(runError, { text: "connection refused" });
assert.equal(runError.textContent, "connection refused");
assert.equal(runError.getAttribute("data-i18n"), null);
assert.equal(runError.getAttribute("data-i18n-params"), null);

const menuButton = new FakeElement("button");
setTranslatedText(menuButton, "gameCard.menuOpen");
setTranslatedLabel(menuButton, "gameCard.menu", { name: "Alpha" });
clearTranslatedText(menuButton);
assert.equal(menuButton.getAttribute("data-i18n"), null);
assert.deepEqual(JSON.parse(menuButton.getAttribute("data-i18n-params")), { name: "Alpha" }, "the label keeps its params");

// A title or placeholder set from script keeps its key, so a language switch translates it again;
// an attribute without a translated marker is refused.
const chatInput = new FakeElement("textarea");
setTranslatedAttribute(chatInput, "placeholder", "developer.chat.typeMessage");
assert.equal(chatInput.getAttribute("placeholder"), t("developer.chat.typeMessage"));
assert.equal(chatInput.getAttribute("data-i18n-placeholder"), "developer.chat.typeMessage");
setTranslatedAttribute(chatInput, "title", "developer.chat.stopped", { name: "Kotone" });
assert.equal(chatInput.getAttribute("title"), t("developer.chat.stopped", { name: "Kotone" }));
assert.deepEqual(JSON.parse(chatInput.getAttribute("data-i18n-params")), { name: "Kotone" });
assert.throws(() => setTranslatedAttribute(chatInput, "aria-valuetext", "developer.chat.typeMessage"), /not translated/);

const jobFacts = new FakeElement("dl");
appendTranslatedMeta(jobFacts, "jobs.model", { key: "jobs.modelNotRecorded" });
appendTranslatedMeta(jobFacts, "jobs.progress", { key: "jobs.progressValue", params: { percent: 45, completed: 18, total: 40, accepted: 17, failed: 1, review: 0 } });
appendTranslatedMeta(jobFacts, "jobs.updated", { text: "2026-11-15 10:00:00" });
appendTranslatedMeta(jobFacts, "jobs.updated", { text: null });
assert.deepEqual(jobFacts.children.map((node) => [node.tagName, node.textContent]), [
  ["dt", t("jobs.model")],
  ["dd", t("jobs.modelNotRecorded")],
  ["dt", t("jobs.progress")],
  ["dd", t("jobs.progressValue", { percent: 45, completed: 18, total: 40, accepted: 17, failed: 1, review: 0 })],
  ["dt", t("jobs.updated")],
  ["dd", "2026-11-15 10:00:00"],
  ["dt", t("jobs.updated")],
  ["dd", "—"],
]);
assert.equal(jobFacts.children[1].getAttribute("data-i18n"), "jobs.modelNotRecorded");
assert.equal(jobFacts.children[5].getAttribute("data-i18n"), null, "a stored value is not a text key");
setUiLanguage("en");
assert.doesNotMatch(t("jobs.progressValue", { percent: 1, completed: 1, total: 1, accepted: 1, failed: 0, review: 0 }), /unit/i, "no internal terms");
setUiLanguage("th");

// Rail sections: every page belongs to one section, and the developer pages to Developer.
for (const page of ["library", "game"]) assert.equal(railSectionForPage(page), "library");
for (const page of ["dashboard", "history", "translation", "add-game", "chat-test", "cloud-chat-test"]) assert.equal(railSectionForPage(page), null, `${page} was retired`);
assert.deepEqual(DEVELOPER_PAGES, ["developer"], "the chat tests, cloud keys and diagnostics share one Developer page");
assert.equal(railSectionForPage("model"), "ai");
assert.equal(railSectionForPage("settings"), "settings");
for (const page of DEVELOPER_PAGES) assert.equal(railSectionForPage(page), "developer");
assert.equal(railSectionForPage("overlay"), null);
assert.equal(railSectionForPage("constructor"), null);

// Dialogue choices: exactly one safe cancel choice, unique ids and a known tone.
const removeChoices = [
  { id: "remove", label: "Remove", tone: "danger" },
  { id: "cancel", label: "Cancel", cancel: true },
];
assert.deepEqual(normalizeDialogueChoices(removeChoices), {
  choices: [
    { id: "remove", label: "Remove", cancel: false, className: "cc-btn cc-btn-danger" },
    { id: "cancel", label: "Cancel", cancel: true, className: "cc-btn cc-btn-secondary" },
  ],
  cancelId: "cancel",
});
assert.equal(normalizeDialogueChoices([{ id: "go", label: "Go" }, { id: "no", label: "No", cancel: true }]).choices[0].className, "cc-btn cc-btn-primary");
assert.throws(() => normalizeDialogueChoices([{ id: "cancel", label: "Cancel", cancel: true }]), /at least two/);
assert.throws(() => normalizeDialogueChoices([{ id: "a", label: "A" }, { id: "b", label: "B" }]), /exactly one cancel/);
assert.throws(() => normalizeDialogueChoices([{ id: "a", label: "A", cancel: true }, { id: "b", label: "B", cancel: true }]), /exactly one cancel/);
assert.throws(() => normalizeDialogueChoices([{ id: "a", label: "A" }, { id: "a", label: "B", cancel: true }]), /Duplicate/);
assert.throws(() => normalizeDialogueChoices([{ id: "a", label: " " }, { id: "b", label: "B", cancel: true }]), /id and a label/);
assert.throws(() => normalizeDialogueChoices([{ id: "a", label: "A", tone: "loud" }, { id: "b", label: "B", cancel: true }]), /Unknown Kotone dialogue tone/);

// Tab moves through the choices and wraps at both ends.
const [tabA, tabB, tabC] = ["a", "b", "c"].map((name) => new FakeElement(name));
assert.equal(dialogueTabTarget([tabA, tabB, tabC], tabA, false), tabB);
assert.equal(dialogueTabTarget([tabA, tabB, tabC], tabC, false), tabA);
assert.equal(dialogueTabTarget([tabA, tabB, tabC], tabA, true), tabC);
assert.equal(dialogueTabTarget([tabA, tabB, tabC], null, false), tabA);
assert.equal(dialogueTabTarget([tabA, tabB, tabC], null, true), tabC);
assert.equal(dialogueTabTarget([], null, false), null);

// The dialogue box must be on the page.
assert.throws(() => askKotone({ message: "?", choices: removeChoices }), /dialogue box is missing/);

const dialog = new FakeElement("dialog");
const dialogMessage = new FakeElement("p");
const dialogChoices = new FakeElement("div");
const dialogContent = new FakeElement("div");
elementsBySelector.set("#kotone-dialogue", dialog);
elementsBySelector.set("#kotone-dialogue-message", dialogMessage);
elementsBySelector.set("#kotone-dialogue-choices", dialogChoices);
const choiceButton = (id) => dialogChoices.children.find((button) => button.dataset.choice === id);
const answerState = (promise) => Promise.race([promise, nextTask().then(() => "still open")]);

// A choice resolves with its id; focus starts on the safe choice and returns afterwards.
const opener = new FakeElement("button");
opener.focus();
let answer = askKotone({ message: "<b>Remove \"Game\"?</b>", choices: removeChoices });
assert.equal(dialog.open, true);
assert.equal(dialogMessage.textContent, "<b>Remove \"Game\"?</b>", "the message is plain text");
assert.deepEqual(dialogChoices.children.map((button) => [button.dataset.choice, button.textContent, button.className, button.type]), [
  ["remove", "Remove", "cc-btn cc-btn-danger", "button"],
  ["cancel", "Cancel", "cc-btn cc-btn-secondary", "button"],
]);
assert.equal(document.activeElement, choiceButton("cancel"), "focus starts on the safe choice");
choiceButton("remove").dispatch("click");
assert.equal(await answer, "remove");
assert.equal(dialog.open, false);
assert.equal(document.activeElement, opener, "focus returns to where it was");
await nextTask();

// When the element that had focus is hidden or disabled by the time of the answer, focus goes to
// the title of the page now shown instead of being lost.
const shownPageTitle = new FakeElement("h2");
elementsBySelector.set(".cc-page.active .cc-page-title", shownPageTitle);
opener.focus();
answer = askKotone({ message: "Install?", choices: removeChoices });
opener.rendered = false;
choiceButton("cancel").dispatch("click");
assert.equal(await answer, "cancel");
assert.equal(document.activeElement, shownPageTitle, "a hidden opener hands focus to the page title");
await nextTask();
opener.rendered = true;
opener.focus();
answer = askKotone({ message: "Install?", choices: removeChoices });
opener.disabled = true;
choiceButton("remove").dispatch("click");
assert.equal(await answer, "remove");
assert.equal(document.activeElement, shownPageTitle, "a disabled opener hands focus to the page title");
await nextTask();
// While the add-game wizard shows, its step heading takes focus instead of the hidden page's title.
const wizardStepTitle = new FakeElement("h3");
elementsBySelector.set("#wizard-step-title", wizardStepTitle);
opener.focus();
answer = askKotone({ message: "Install?", choices: removeChoices });
choiceButton("remove").dispatch("click");
assert.equal(await answer, "remove");
assert.equal(document.activeElement, wizardStepTitle, "a disabled opener in the wizard hands focus to the step heading");
await nextTask();
wizardStepTitle.rendered = false;
restoreFocus(opener);
assert.equal(document.activeElement, shownPageTitle, "a hidden wizard leaves focus to the page title");
opener.disabled = false;
restoreFocus(opener);
assert.equal(document.activeElement, opener, "a usable element gets focus back");
elementsBySelector.delete("#wizard-step-title");
elementsBySelector.delete(".cc-page.active .cc-page-title");
await nextTask();

// Esc resolves with the cancel choice and does not let the browser close the box by itself.
answer = askKotone({ message: "Stop?", choices: removeChoices });
const escape = dialog.dispatch("cancel");
assert.equal(escape.defaultPrevented, true);
assert.equal(await answer, "cancel");
assert.equal(dialog.open, false);
await nextTask();

// A click on the backdrop cancels; a click inside the box does not.
answer = askKotone({ message: "Clear?", choices: removeChoices });
dialog.dispatch("click", { target: dialogContent });
assert.equal(await answerState(answer), "still open");
dialog.dispatch("click", { target: dialog });
assert.equal(await answer, "cancel");
await nextTask();

// Tab stays inside the box.
answer = askKotone({ message: "Finish?", choices: removeChoices });
const tab = dialog.dispatch("keydown", { key: "Tab", shiftKey: false });
assert.equal(tab.defaultPrevented, true);
assert.equal(document.activeElement, choiceButton("remove"), "Tab from the last choice wraps to the first");
dialog.dispatch("keydown", { key: "Tab", shiftKey: true });
assert.equal(document.activeElement, choiceButton("cancel"), "Shift+Tab from the first choice wraps to the last");
assert.equal(dialog.dispatch("keydown", { key: "Enter" }).defaultPrevented, false);

// A newer question answers the open one with its safe choice, and the late close event of the
// first question does not cancel the second.
const second = askKotone({ message: "Apply?", choices: [{ id: "apply", label: "Apply" }, { id: "no", label: "No", cancel: true }] });
assert.equal(await answer, "cancel");
await nextTask();
assert.equal(dialog.open, true);
assert.equal(await answerState(second), "still open");
choiceButton("apply").dispatch("click");
assert.equal(await second, "apply");
await nextTask();

// A dialog that closes some other way counts as cancel.
answer = askKotone({ message: "Remove?", choices: removeChoices });
dialog.close();
assert.equal(await answer, "cancel");

// Toasts: plain text, a translated close button, closing by hand or after the named delay,
// and at most TOAST_STACK_LIMIT at once.
assert.throws(() => showToast("Saved."), /toast region is missing/);
const toastRegion = new FakeElement("div");
elementsBySelector.set("#toast-region", toastRegion);
mock.timers.enable({ apis: ["setTimeout"] });
setUiLanguage("en");
const closeFirst = showToast("<i>Copied</i>");
const [firstToast] = toastRegion.children;
const [toastText, toastClose] = firstToast.children;
assert.equal(firstToast.className, "cc-toast");
assert.equal(toastText.textContent, "<i>Copied</i>");
assert.equal(toastClose.type, "button");
assert.equal(toastClose.getAttribute("aria-label"), "Close");
toastClose.dispatch("click");
assert.equal(toastRegion.children.length, 0);
closeFirst();
assert.equal(toastRegion.children.length, 0, "closing twice is harmless");

showToast("Removed.");
mock.timers.tick(TOAST_DISMISS_MS - 1);
assert.equal(toastRegion.children.length, 1);
mock.timers.tick(1);
assert.equal(toastRegion.children.length, 0);

for (let index = 0; index <= TOAST_STACK_LIMIT; index += 1) showToast(`Result ${index}`);
assert.deepEqual(
  toastRegion.children.map((toast) => toast.children[0].textContent),
  Array.from({ length: TOAST_STACK_LIMIT }, (_, index) => `Result ${index + 1}`),
  "the oldest toast makes room",
);
mock.timers.tick(TOAST_DISMISS_MS);
assert.equal(toastRegion.children.length, 0);
mock.timers.reset();
setUiLanguage("th");

// Game page progress view and setup checklist. The renderers sit in dashboard.js, whose imports
// reach the Tauri bridge, so a bridge that refuses every command stands in for it.
globalThis.window = {
  __TAURI__: {
    core: { invoke: async () => { throw new Error("no backend in this test"); }, convertFileSrc: (path) => path },
    event: { listen: async () => () => {} },
  },
};
const { renderSetupChecklistInto, renderTranslationProgress } = await import("./control-center/dashboard.js");
const { setupChecklistItems, translationProgressView } = await import("./control-center/translation-view.js");
const { AI_MISSING } = await import("./control-center/game-card-state.js");
const progressParts = Object.fromEntries(
  ["companion", "headline", "bar", "barFill", "percent", "phase", "announcer", "steps", "note", "trayNote"].map((name) => [name, new FakeElement("div")]),
);
progressParts.barFill.style = {};
const translatingStatus = { state: "translating", labelKey: "gameCard.state.translating", labelParams: { percent: 40 }, percent: 40 };
renderTranslationProgress(progressParts, translationProgressView({
  status: translatingStatus,
  run: { phase: "", completed: 40, total: 100, failed: 0 },
}), "gp_a");
assert.equal(progressParts.bar.getAttribute("aria-valuenow"), "40", "the bar's value is the backend's percent");
assert.equal(progressParts.bar.getAttribute("aria-valuetext"), t("progress.phase.translating", { completed: 40, total: 100 }));
assert.equal(progressParts.bar.classList.contains("cc-progress-shell--indeterminate"), false);
assert.equal(progressParts.barFill.style.width, "40%");
assert.equal(progressParts.percent.textContent, "40%");
assert.equal(progressParts.headline.textContent, t("gameCard.state.translating", { percent: 40 }));
assert.equal(progressParts.headline.dataset.tone, "accent");
assert.equal(progressParts.trayNote.classList.contains("hidden"), false, "the note says that the window may close while translating");
assert.equal(progressParts.companion.classList.contains("hidden"), false);
assert.equal(progressParts.bar.classList.contains("cc-progress-shell--running"), true, "a running translation shimmers");
await nextTask();
assert.equal(progressParts.announcer.textContent, "", "opening the game does not read out its progress");
renderTranslationProgress(progressParts, translationProgressView({
  status: { state: "translating", labelKey: "gameCard.state.starting", labelParams: {}, percent: null },
  run: { phase: "preparing_ai", completed: 0, total: 0, failed: 0 },
}), "gp_a");
await nextTask();
assert.equal(progressParts.announcer.textContent, t("progress.phase.preparingAi"), "a new phase is spoken at once");
assert.equal(progressParts.bar.getAttribute("aria-valuenow"), null, "no percent yet means no value, not 0");
assert.equal(progressParts.bar.classList.contains("cc-progress-shell--indeterminate"), true);
assert.equal(progressParts.bar.getAttribute("aria-valuetext"), t("progress.phase.preparingAi"));
assert.equal(progressParts.barFill.style.width, "");
assert.equal(progressParts.percent.classList.contains("hidden"), true);
assert.equal(progressParts.trayNote.classList.contains("hidden"), false, "the window may also close while the AI starts");
renderTranslationProgress(progressParts, translationProgressView({
  status: { state: "installing", labelKey: "gameCard.state.updating", labelParams: {}, percent: null },
  install: { mode: "update", statuses: { remove: "done", build: "running" } },
}), "gp_a");
await nextTask();
assert.equal(progressParts.announcer.textContent, t("install.step.build"), "each install step is spoken");
assert.equal(progressParts.bar.classList.contains("cc-progress-shell--running"), true);
assert.equal(progressParts.steps.classList.contains("hidden"), false);
assert.deepEqual(
  progressParts.steps.children.map((row) => [row.dataset.status, row.getAttribute("aria-current")]),
  [["done", null], ["running", "step"], ["pending", null], ["pending", null], ["pending", null]],
  "install steps show what is done and mark the running step",
);
assert.equal(progressParts.phase.textContent, t("install.step.build"));
renderTranslationProgress(progressParts, translationProgressView({
  status: { state: "paused", labelKey: "gameCard.state.paused", labelParams: { percent: 40 }, percent: 40 },
  run: { completed: 40, total: 100, failed: 0 },
}), "gp_a");
assert.equal(progressParts.bar.classList.contains("cc-progress-shell--running"), false, "a paused bar does not shimmer");
await nextTask();
assert.equal(progressParts.announcer.textContent, t("progress.phase.paused", { completed: 40, total: 100 }));
renderTranslationProgress(progressParts, translationProgressView({
  status: { state: "translated", labelKey: "gameCard.state.translated", labelParams: {}, percent: 100 },
}), "gp_a");
await nextTask();
assert.equal(progressParts.announcer.textContent, t("gameCard.state.translated"), "without a phase the new state is spoken");

const checklist = new FakeElement("ul");
renderSetupChecklistInto(checklist, setupChecklistItems({
  profile: { profile_id: "gp_a", installation_status: "available" },
  status: { state: "setup_ai", labelKey: "gameCard.state.setupAi", labelParams: {}, percent: null },
  facts: {
    status: "loaded",
    job: null,
    setup: { characters_analyzed_at: "2026-11-15 10:00:00", character_review: "reviewed" },
    characters: { status: "loaded", total: 3 },
    lastInstall: null,
  },
  marker: { state: "absent" },
  ai: AI_MISSING,
  aiModel: { name: "", running: false },
}));
assert.deepEqual(
  checklist.children.map((row) => [row.dataset.item, row.dataset.state, row.children[2]?.dataset.setupAction ?? null]),
  [["files", "done", null], ["characters", "done", null], ["ai", "action", "setup_ai"], ["translation", "action", null], ["install", "waiting", null]],
  "only an item the user can fix from the checklist has a button",
);
assert.equal(checklist.children[2].children[2].textContent, t("gameCard.action.setupAi"));
assert.equal(checklist.children[2].children[0].textContent, t("setup.state.action"), "each state has a word, not only a colour");

// UI text keys: every key is used by the Control Center or setup pages, and every key they
// use exists, so the Thai and English dictionaries hold no dead or missing text.
const srcUrl = new URL("./", import.meta.url);
const sourceFiles = [
  ...readdirSync(srcUrl).filter((name) => /\.(js|html)$/.test(name)).map((name) => new URL(name, srcUrl)),
  ...readdirSync(new URL("control-center/", srcUrl)).filter((name) => name.endsWith(".js")).map((name) => new URL(`control-center/${name}`, srcUrl)),
];
const sources = sourceFiles.map((file) => readFileSync(file, "utf8")).join("\n");
const keys = translationKeys("th");
assert.deepEqual(keys.filter((key) => !sources.includes(`"${key}"`)), [], "unused UI text keys");
const usedKeys = [
  ...[...sources.matchAll(/\bt\("([\w.]+)"/g)].map((match) => match[1]),
  ...[...sources.matchAll(/data-i18n(?:-[\w-]+)?="([\w.]+)"/g)].map((match) => match[1]),
  ...[...sources.matchAll(/(?:messageKey|choiceKey|labelKey): "([\w.]+)"/g)].map((match) => match[1]),
  ...[...sources.matchAll(/setTranslated(?:Text|Label)\([\w.]+, "([\w.]+)"/g)].map((match) => match[1]),
  ...[...sources.matchAll(/setTranslatedAttribute\([\w.]+, "[\w-]+", "([\w.]+)"/g)].map((match) => match[1]),
  ...[...sources.matchAll(/(?:stateKey|setupKey|reasonKey|emptyKey|textKey|messageKey): "([\w.]+)"/g)].map((match) => match[1]),
];
assert.ok(usedKeys.length > 0);
assert.deepEqual([...new Set(usedKeys)].filter((key) => !keys.includes(key)), [], "UI text keys that do not exist");

console.log("control-center component tests passed");
