// Game covers: the stored cover of each game, filling in covers that are missing from the game
// folder, the user's own image, the automatic choice, and drawing a cover or its placeholder.

import { convertFileSrc, invoke } from "./tauri.js";
import { userFacingGameName } from "./dom.js";
import { coverNeedsEnsure, gameInitial, normalizeGameCover } from "./game-card-state.js";

const coverByProfileId = new Map();
// Each cover request gets a number; only the latest request for a game may store its answer.
const latestCoverRequestByProfileId = new Map();
let coverRequestSeq = 0;
let coverLoadEpoch = 0;

function beginCoverRequest(profileId) {
  coverRequestSeq += 1;
  latestCoverRequestByProfileId.set(profileId, coverRequestSeq);
  return coverRequestSeq;
}

function storeCover(profileId, request, cover) {
  if (latestCoverRequestByProfileId.get(profileId) !== request) return false;
  coverByProfileId.set(profileId, cover);
  return true;
}

/**
 * Reads every stored cover once, then asks the backend to fill in the missing ones one game at
 * a time. `onChange` runs after each change. A cover that cannot be filled in keeps the
 * placeholder and is tried again on the next load, never in a loop.
 */
export async function loadGameCovers(profiles, onChange) {
  coverLoadEpoch += 1;
  const epoch = coverLoadEpoch;
  const listedAfter = coverRequestSeq;
  let stored;
  try {
    stored = (await invoke("list_game_covers")).map(normalizeGameCover);
  } catch (err) {
    console.warn("[Kotone] Game covers could not be loaded:", err);
    return;
  }
  if (epoch !== coverLoadEpoch) return;
  const storedByProfileId = new Map(stored.map((cover) => [cover.profile_id, cover]));
  for (const { profile_id: profileId } of profiles) {
    // A cover request started after the list was read already holds the newer answer.
    if ((latestCoverRequestByProfileId.get(profileId) ?? 0) > listedAfter) continue;
    const cover = storedByProfileId.get(profileId);
    if (cover) coverByProfileId.set(profileId, cover);
    else coverByProfileId.delete(profileId);
  }
  onChange();

  for (const profile of profiles) {
    if (epoch !== coverLoadEpoch) return;
    if (await ensureGameCover(profile.profile_id)) onChange();
  }
}

/**
 * Fills in one game's cover when it has none stored or its file went missing; resolves true
 * when the cover changed. A failure keeps the placeholder and is only logged.
 */
export async function ensureGameCover(profileId) {
  if (!coverNeedsEnsure(coverByProfileId.get(profileId))) return false;
  const request = beginCoverRequest(profileId);
  try {
    const cover = normalizeGameCover(await invoke("ensure_game_cover", { profileId }));
    return storeCover(profileId, request, cover);
  } catch (err) {
    console.warn(`[Kotone] The cover of ${profileId} could not be prepared:`, err);
    return false;
  }
}

/** Opens the image picker for a game's cover; resolves with the new cover, or null when cancelled. */
export async function chooseGameCover(profileId) {
  const request = beginCoverRequest(profileId);
  const result = await invoke("choose_game_cover_file", { profileId });
  if (result === null) return null;
  const cover = normalizeGameCover(result);
  storeCover(profileId, request, cover);
  return cover;
}

/** Replaces a game's cover with the automatic choice from its folder. */
export async function resetGameCover(profileId) {
  const request = beginCoverRequest(profileId);
  const cover = normalizeGameCover(await invoke("reset_game_cover", { profileId }));
  storeCover(profileId, request, cover);
  return cover;
}

/** The game's stored cover (normalizeGameCover), or null while none is stored. */
export function storedGameCover(profileId) {
  return coverByProfileId.get(profileId) ?? null;
}

/** Drops a removed game's cover from this window. */
export function forgetGameCover(profileId) {
  coverByProfileId.delete(profileId);
  latestCoverRequestByProfileId.delete(profileId);
}

function showCoverPlaceholder(container, initial) {
  const letter = document.createElement("span");
  letter.className = "cc-game-cover-initial";
  letter.setAttribute("aria-hidden", "true");
  letter.textContent = initial;
  container.replaceChildren(letter);
}

/** Shows the game's cover image in `container`, or the themed placeholder with its initial. */
export function renderGameCover(container, profile) {
  if (!container) return;
  const path = coverByProfileId.get(profile.profile_id)?.file_path || null;
  const initial = gameInitial(userFacingGameName(profile));
  const shown = path ? `image:${path}` : `initial:${initial}`;
  if (container.dataset.cover === shown) return;
  container.dataset.cover = shown;
  if (!path) {
    showCoverPlaceholder(container, initial);
    return;
  }
  const image = document.createElement("img");
  image.className = "cc-game-cover-image";
  image.alt = "";
  // A file that will not load shows the placeholder instead of a broken image.
  image.addEventListener("error", () => {
    console.warn(`[Kotone] The cover image of ${profile.profile_id} could not be shown`);
    showCoverPlaceholder(container, initial);
  });
  image.src = convertFileSrc(path);
  container.replaceChildren(image);
}
