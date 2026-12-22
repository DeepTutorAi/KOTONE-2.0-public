// Toasts: short results stacked at the bottom right. Each closes by itself after
// TOAST_DISMISS_MS or from its close button; past TOAST_STACK_LIMIT the oldest closes first.

import { t } from "../i18n.js";

export const TOAST_DISMISS_MS = 6000;
export const TOAST_STACK_LIMIT = 3;

const openToasts = [];

function closeToast(entry) {
  const index = openToasts.indexOf(entry);
  if (index === -1) return;
  openToasts.splice(index, 1);
  clearTimeout(entry.timer);
  entry.element.remove();
}

/** Shows `message` as plain text in the toast stack and returns a function that closes it. */
export function showToast(message) {
  const region = document.querySelector("#toast-region");
  if (!region) throw new Error("The toast region is missing from the page");
  const element = document.createElement("div");
  element.className = "cc-toast";
  const text = document.createElement("p");
  text.className = "cc-toast-message";
  text.textContent = message;
  const close = document.createElement("button");
  close.type = "button";
  close.className = "cc-toast-close";
  close.setAttribute("aria-label", t("toast.close"));
  close.textContent = "×";
  element.append(text, close);

  const entry = { element, timer: null };
  close.addEventListener("click", () => closeToast(entry));
  entry.timer = setTimeout(() => closeToast(entry), TOAST_DISMISS_MS);
  openToasts.push(entry);
  region.appendChild(element);
  while (openToasts.length > TOAST_STACK_LIMIT) closeToast(openToasts[0]);
  return () => closeToast(entry);
}
