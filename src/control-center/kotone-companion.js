// Kotone companion: a pose image with a speech bubble in Kotone's own voice. The bubble carries its
// text key, so a language switch re-translates it; a hidden polite region beside it speaks a new
// line, and a line whose numbers move (a percent) only now and then (live-announcer.js).

import { setTranslatedText, t } from "../i18n.js";
import { announce } from "./live-announcer.js";

const POSE_FOLDER = "assets/ui";
const REDUCED_MOTION_QUERY = "(prefers-reduced-motion: reduce)";
const LEAVING_IMAGE_CLASS = "cc-companion-image--leaving";

export const KOTONE_POSE_FILES = Object.freeze({
  welcome: "kotone-dashboard-portrait.webp",
  idle: "kotone-status-idle.webp",
  scanning: "kotone-status-scanning.webp",
  translating: "kotone-status-translating.webp",
  success: "kotone-status-success.webp",
  error: "kotone-status-error.webp",
  "empty-library": "kotone-empty-no-game.webp",
  "model-installing": "kotone-model-installing.webp",
});

/** Page-relative image path of a pose; an unknown pose is a programming error. */
export function kotonePoseSource(pose) {
  if (!Object.hasOwn(KOTONE_POSE_FILES, pose)) throw new Error(`Unknown Kotone pose: ${pose}`);
  return `${POSE_FOLDER}/${KOTONE_POSE_FILES[pose]}`;
}

// Card states Kotone talks about, most important first: a running translation or install, then
// a problem the user has to fix, a game updated since its translation, and a finished translation
// waiting to be installed. A line `withPercent` matches only cards with a percent.
const LIBRARY_CARD_LINES = [
  { state: "translating", pose: "translating", messageKey: "kotone.libraryTranslating", withPercent: true },
  { state: "translating", pose: "translating", messageKey: "kotone.libraryPreparing" },
  { state: "installing", pose: "translating", messageKey: "kotone.libraryInstalling" },
  { state: "error", pose: "error", messageKey: "kotone.libraryGameError" },
  { state: "missing", pose: "error", messageKey: "kotone.libraryGameMissing" },
  { state: "changed", pose: "idle", messageKey: "kotone.libraryGameChanged" },
  { state: "translated", pose: "success", messageKey: "kotone.libraryTranslated" },
];

/**
 * What Kotone shows on the Library page. A library that has not loaded yet is never shown as
 * empty, and a library error wins over every other state. `cards` lists each game as
 * { name, state, percent } from its card. A line that names a game also returns `messageParams`.
 */
export function libraryCompanionView({ loaded, loading, failed, gameCount, cards = [] }) {
  if (failed) return { pose: "error", messageKey: "kotone.libraryError" };
  if (!loaded || (loading && gameCount === 0)) return { pose: "idle", messageKey: "kotone.libraryLoading" };
  if (gameCount === 0) return { pose: "empty-library", messageKey: "kotone.libraryEmpty" };
  for (const line of LIBRARY_CARD_LINES) {
    const card = cards.find((item) => item.state === line.state && (!line.withPercent || item.percent !== null));
    if (!card) continue;
    const messageParams = line.withPercent ? { name: card.name, percent: card.percent } : { name: card.name };
    return { pose: line.pose, messageKey: line.messageKey, messageParams };
  }
  return { pose: "welcome", messageKey: "kotone.libraryWelcome" };
}

const companionParts = new WeakMap();

function companionPartsFor(container) {
  let parts = companionParts.get(container);
  if (!parts) {
    const poseFrame = document.createElement("div");
    poseFrame.className = "cc-companion-pose";
    const bubble = document.createElement("p");
    bubble.className = "cc-companion-bubble";
    const spoken = document.createElement("p");
    spoken.className = "cc-visually-hidden";
    spoken.setAttribute("aria-live", "polite");
    container.replaceChildren(poseFrame, bubble, spoken);
    parts = { poseFrame, bubble, spoken, image: null, pose: null, message: null };
    companionParts.set(container, parts);
  }
  return parts;
}

function prefersReducedMotion() {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    && window.matchMedia(REDUCED_MOTION_QUERY).matches;
}

// The new pose fades in while the old one, laid over it, fades out and then leaves. Without motion
// the old pose goes at once. Replacing the frame's children also drops an older image still leaving.
function showPose(parts, source) {
  const image = document.createElement("img");
  image.className = "cc-companion-image";
  image.src = source;
  image.alt = "";
  const previous = parts.image;
  if (previous && !prefersReducedMotion()) {
    previous.classList.add(LEAVING_IMAGE_CLASS);
    previous.addEventListener("animationend", () => previous.remove(), { once: true });
    parts.poseFrame.replaceChildren(image, previous);
  } else {
    parts.poseFrame.replaceChildren(image);
  }
  parts.image = image;
}

/**
 * Shows `pose` and the text of `messageKey` (with `messageParams`) in `container`; unchanged
 * parts are left alone.
 */
export function renderKotoneCompanion(container, { pose, messageKey, messageParams = {} }) {
  const source = kotonePoseSource(pose);
  if (!container) return;
  const parts = companionPartsFor(container);
  if (parts.pose !== pose) {
    showPose(parts, source);
    parts.pose = pose;
  }
  const message = `${messageKey} ${JSON.stringify(messageParams)}`;
  if (parts.message !== message) {
    setTranslatedText(parts.bubble, messageKey, messageParams);
    parts.message = message;
  }
  announce(parts.spoken, { key: messageKey, text: t(messageKey, messageParams) });
}
