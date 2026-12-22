// Spoken status for screen readers. Visible progress text can change with every translated line,
// so it is not a live region itself; a hidden polite region next to it speaks a new phase at once
// and the same phase with new numbers at most once per PROGRESS_ANNOUNCE_INTERVAL_MS.

// A translation can run for hours; one progress line a minute keeps other speech audible.
export const PROGRESS_ANNOUNCE_INTERVAL_MS = 60000;
// The first redraw after an event can show numbers read before it, and a later redraw corrects
// them. A same-phase change this soon after a new phase was spoken replaces what was spoken.
export const PHASE_CORRECTION_MS = 1000;
// The spoken copy is emptied this long after it was spoken, so a screen reader's browse mode
// does not read it beside the visible text, or find it in an older language after a switch.
export const SPOKEN_TEXT_CLEAR_MS = 3000;

/**
 * Whether `next` ({ key, text }) is spoken after `last` ({ key, text, at, newPhase } or null) at
 * time `now`: new text with a new key is spoken at once; new text with the same key corrects a
 * new phase spoken less than PHASE_CORRECTION_MS before, and otherwise waits for the interval.
 */
export function shouldAnnounce(last, next, now, intervalMs = PROGRESS_ANNOUNCE_INTERVAL_MS) {
  if (!next.text || next.text === last?.text) return false;
  if (!last || last.key !== next.key) return true;
  if (last.newPhase && now - last.at < PHASE_CORRECTION_MS) return true;
  return now - last.at >= intervalMs;
}

// Per live region: the message last spoken (or remembered) and the one waiting to be spoken.
const regions = new WeakMap();

function speakPending(region, entry) {
  const next = entry.pending;
  entry.pending = null;
  // The first message for a scope (for example the open game) is only remembered, so opening a
  // view does not read out its current state.
  if (!entry.last || entry.last.scope !== next.scope) {
    entry.last = next;
    region.textContent = "";
    return;
  }
  if (!shouldAnnounce(entry.last, next, next.at)) return;
  // A correction is itself a same-phase message, so it is not corrected again.
  entry.last = { ...next, newPhase: entry.last.key !== next.key };
  region.textContent = next.text;
  setTimeout(() => {
    if (region.textContent === next.text) region.textContent = "";
  }, SPOKEN_TEXT_CLEAR_MS);
}

/**
 * Asks the live region `region` to speak `message` ({ key, text, scope }). Several redraws in one
 * task are collected and only the last message is weighed, after the task, by shouldAnnounce.
 */
export function announce(region, { key, text, scope = null }, now = Date.now()) {
  if (!region) return;
  let entry = regions.get(region);
  if (!entry) {
    entry = { last: null, pending: null };
    regions.set(region, entry);
  }
  if (!entry.pending) queueMicrotask(() => speakPending(region, entry));
  entry.pending = { key, text, scope, at: now };
}
