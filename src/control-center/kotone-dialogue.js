// Kotone's dialogue box: a modal question near the bottom of the window that replaces
// window.confirm. askKotone resolves with the id of the chosen answer; Esc, a click on the
// backdrop and a newer question all resolve with the cancel choice, which is the safe one.
// Callers re-check their state after the await, because progress events and timers keep
// running while the question is open.

const DIALOGUE_TONE_CLASSES = {
  primary: "cc-btn cc-btn-primary",
  secondary: "cc-btn cc-btn-secondary",
  danger: "cc-btn cc-btn-danger",
};

/**
 * Checks the answers of one question. Each choice is `{ id, label, tone, cancel }`; exactly
 * one choice has `cancel: true`, and it is the safe answer that keyboard focus starts on.
 */
export function normalizeDialogueChoices(choices) {
  if (!Array.isArray(choices) || choices.length < 2) {
    throw new Error("A Kotone dialogue needs at least two choices");
  }
  const ids = new Set();
  const normalized = choices.map((choice) => {
    const id = typeof choice?.id === "string" ? choice.id.trim() : "";
    const label = typeof choice?.label === "string" ? choice.label.trim() : "";
    if (!id || !label) throw new Error("Each Kotone dialogue choice needs an id and a label");
    if (ids.has(id)) throw new Error(`Duplicate Kotone dialogue choice: ${id}`);
    ids.add(id);
    const cancel = choice.cancel === true;
    const tone = choice.tone ?? (cancel ? "secondary" : "primary");
    if (!(tone in DIALOGUE_TONE_CLASSES)) throw new Error(`Unknown Kotone dialogue tone: ${tone}`);
    return { id, label, cancel, className: DIALOGUE_TONE_CLASSES[tone] };
  });
  const cancelChoices = normalized.filter((choice) => choice.cancel);
  if (cancelChoices.length !== 1) throw new Error("A Kotone dialogue needs exactly one cancel choice");
  return { choices: normalized, cancelId: cancelChoices[0].id };
}

/** The element Tab moves to from `current` inside the dialogue, wrapping at both ends. */
export function dialogueTabTarget(buttons, current, backwards) {
  if (!buttons.length) return null;
  const index = buttons.indexOf(current);
  if (index === -1) return backwards ? buttons[buttons.length - 1] : buttons[0];
  const next = backwards ? index - 1 : index + 1;
  return buttons[(next + buttons.length) % buttons.length];
}

let openQuestion = null;
let dialogueWired = false;
// Take focus after a question when the element that had it is gone, hidden or disabled by then,
// for example a card button on a page that a card action left: the add-game wizard's step
// heading while the wizard shows, otherwise the shown page's title.
const FOCUS_FALLBACK_SELECTORS = ["#wizard-step-title", ".cc-page.active .cc-page-title"];

function usableFocusTarget(element) {
  return Boolean(element?.isConnected)
    && element !== document.body
    && !element.disabled
    && element.checkVisibility();
}

/**
 * Gives keyboard focus back to `element` after a question or a closed view, or to the shown
 * heading when that element is gone, hidden or disabled by then.
 */
export function restoreFocus(element) {
  if (usableFocusTarget(element)) {
    element.focus();
    return;
  }
  FOCUS_FALLBACK_SELECTORS.map((selector) => document.querySelector(selector)).find(usableFocusTarget)?.focus();
}

/**
 * Runs `redraw` and keeps keyboard focus on the page: when the focused control was usable before
 * and the redraw hid or disabled it, for example a button that turned into a disabled Pause,
 * focus moves to the element of `fallbackSelector` (or the shown heading, as restoreFocus does).
 */
export function redrawKeepingFocus(redraw, fallbackSelector) {
  const focused = document.activeElement;
  const wasUsable = usableFocusTarget(focused);
  redraw();
  if (!wasUsable || usableFocusTarget(focused) || usableFocusTarget(document.activeElement)) return;
  restoreFocus(document.querySelector(fallbackSelector));
}

function dialogueParts() {
  const dialog = document.querySelector("#kotone-dialogue");
  const message = document.querySelector("#kotone-dialogue-message");
  const choiceList = document.querySelector("#kotone-dialogue-choices");
  if (!dialog || !message || !choiceList) throw new Error("The Kotone dialogue box is missing from the page");
  return { dialog, message, choiceList };
}

function answerOpenQuestion(choiceId) {
  const question = openQuestion;
  if (!question) return;
  openQuestion = null;
  if (question.dialog.open) question.dialog.close();
  question.resolve(choiceId ?? question.cancelId);
  restoreFocus(question.returnFocus);
}

function wireDialogue(dialog) {
  if (dialogueWired) return;
  dialogueWired = true;
  // Esc fires cancel. A close event also arrives after every close() and can land after the
  // next question opened, so it only answers a question whose dialog is really closed.
  dialog.addEventListener("cancel", (event) => {
    event.preventDefault();
    answerOpenQuestion(null);
  });
  dialog.addEventListener("close", () => {
    if (!dialog.open) answerOpenQuestion(null);
  });
  // The content fills the dialog box, so a click whose target is the dialog itself hit the backdrop.
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) answerOpenQuestion(null);
  });
  dialog.addEventListener("keydown", (event) => {
    if (event.key !== "Tab" || !openQuestion) return;
    event.preventDefault();
    dialogueTabTarget(openQuestion.buttons, document.activeElement, event.shiftKey)?.focus();
  });
}

/**
 * Shows `message` in Kotone's dialogue box with one button per choice and resolves with the
 * id of the answer. The message and labels are shown as plain text.
 */
export function askKotone({ message, choices }) {
  const { choices: normalized, cancelId } = normalizeDialogueChoices(choices);
  const parts = dialogueParts();
  wireDialogue(parts.dialog);
  // A newer question replaces an open one, which is answered with its safe choice.
  answerOpenQuestion(null);
  const returnFocus = document.activeElement;
  const buttons = normalized.map((choice) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = choice.className;
    button.dataset.choice = choice.id;
    button.textContent = choice.label;
    button.addEventListener("click", () => answerOpenQuestion(choice.id));
    return button;
  });
  parts.message.textContent = message;
  parts.choiceList.replaceChildren(...buttons);
  return new Promise((resolve) => {
    parts.dialog.showModal();
    openQuestion = { dialog: parts.dialog, resolve, cancelId, buttons, returnFocus };
    buttons[normalized.findIndex((choice) => choice.cancel)].focus();
  });
}
