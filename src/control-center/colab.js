// Translating with Google Colab: Kotone writes one notebook file, the user runs it in Colab, and
// the result file it downloads comes back into the game. The dialog shows the steps; the result is
// also found while the dialog is closed, as soon as it is in the Downloads folder.

import { clearTranslatedText, setMessageText, setTranslatedText, t } from "../i18n.js";
import { userFacingErrorMessage } from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { userFacingGameName } from "./dom.js";
import { activeGameProfile, k4PatchOperationInFlight, runningGeneration } from "./state.js";
import { GENERATION_KNOWN } from "./game-card-state.js";
import { refreshGameCard, refreshRunningGeneration, saveCharacterEdits } from "./library.js";
import { refreshK4StaticPipelineStatus } from "./k4-pipeline.js";
import { showToast } from "./toast.js";
import { ENGINE, normalizeColabImport, normalizeColabNotebook } from "./engine-view.js";
import { chosenEngine } from "./engine.js";

const RESULT_CHECK_MS = 6000;
// The game the dialog is about and its notebook: { profile, notebook, error }, or null when closed.
let shown = null;
// "notebook" while one is written, "import" while a result is read, or "".
let busy = "";

const part = (selector) => document.querySelector(selector);

function render() {
  const { notebook = null, error = null } = shown || {};
  const create = part("#btn-colab-create");
  create.disabled = Boolean(busy);
  setTranslatedText(create, busy === "notebook" ? "colab.creating" : notebook ? "colab.createAgain" : "colab.create");
  create.classList.toggle("cc-btn-primary", !notebook);
  create.classList.toggle("cc-btn-secondary", Boolean(notebook));
  const file = part("#colab-file");
  file.classList.toggle("hidden", !notebook);
  if (notebook) setTranslatedText(file, "colab.file", { file: notebook.fileName, count: notebook.openLines });
  part("#btn-colab-import").disabled = Boolean(busy);
  const errorText = part("#colab-error");
  if (error) {
    setMessageText(errorText, error);
  } else {
    clearTranslatedText(errorText);
    errorText.textContent = "";
  }
  errorText.classList.toggle("hidden", !error);
}

/** Shows how the open game is translated with Colab. */
export function openColabDialog() {
  const profile = activeGameProfile;
  if (!profile) return;
  shown = { profile, notebook: null, error: null };
  setTranslatedText(part("#colab-title"), "colab.title", { name: userFacingGameName(profile) });
  render();
  part("#colab-dialog").showModal();
}

async function writeNotebook() {
  const dialog = shown;
  if (!dialog || busy) return;
  busy = "notebook";
  dialog.error = null;
  render();
  try {
    // The notebook carries the saved names, so an entry that was not confirmed is saved first.
    await saveCharacterEdits(dialog.profile.profile_id);
    dialog.notebook = normalizeColabNotebook(await invoke("export_colab_notebook", { profileId: dialog.profile.profile_id }));
    await invoke("open_colab", { notebookPath: dialog.notebook.path });
  } catch (err) {
    dialog.error = userFacingErrorMessage(err);
  }
  busy = "";
  render();
  // Lines that need no AI were filled in, which can change the game's card.
  void refreshGameCard(dialog.profile.profile_id);
  void refreshRunningGeneration();
}

// Reads a result file of `profile`: the one at `path`, or the newest one in the Downloads folder.
// Returns whether it brought translations. The regular look into the folder stays out of sight.
async function readResult(profile, path = null) {
  busy = "import";
  if (path) render();
  let found = null;
  try {
    found = normalizeColabImport(await invoke("import_colab_result", { profileId: profile.profile_id, path }));
  } finally {
    busy = "";
    if (path) render();
  }
  if (!found) return false;
  showToast(t(found.rejected > 0 ? "toast.colabImportedPartly" : "toast.colabImported", {
    name: userFacingGameName(profile), count: found.translated, rejected: found.rejected,
  }));
  if (shown?.profile.profile_id === profile.profile_id) part("#colab-dialog").close();
  await refreshGameCard(profile.profile_id);
  await refreshRunningGeneration();
  await refreshK4StaticPipelineStatus();
  return true;
}

async function importPickedFile() {
  const dialog = shown;
  if (!dialog || busy) return;
  dialog.error = null;
  try {
    const path = await invoke("select_colab_result");
    if (path && !(await readResult(dialog.profile, path))) dialog.error = { key: "colab.nothingNew", params: {} };
  } catch (err) {
    dialog.error = userFacingErrorMessage(err);
  }
  render();
}

// Looks for the open game's result while Colab is the chosen AI and nothing else works on a game.
async function checkDownloads() {
  const profile = activeGameProfile;
  if (!profile || busy || k4PatchOperationInFlight || chosenEngine() !== ENGINE.COLAB || document.hidden) return;
  if (runningGeneration.status !== GENERATION_KNOWN || runningGeneration.generation) return;
  try {
    await readResult(profile);
  } catch (err) {
    // A file that cannot be read yet is tried again; picking it by hand shows the reason.
    console.warn("Colab result check failed:", err);
  }
}

export function initColab() {
  part("#btn-colab-create")?.addEventListener("click", writeNotebook);
  part("#btn-colab-import")?.addEventListener("click", importPickedFile);
  part("#btn-colab-close")?.addEventListener("click", () => part("#colab-dialog").close());
  part("#colab-dialog")?.addEventListener("close", () => { shown = null; });
  const timer = setInterval(checkDownloads, RESULT_CHECK_MS);
  window.addEventListener("beforeunload", () => clearInterval(timer));
}
