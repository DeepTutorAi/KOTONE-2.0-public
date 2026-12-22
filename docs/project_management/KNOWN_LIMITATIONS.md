# Known Limitations

What Kotone 2.0 cannot do yet, as of December 2026. The overlay and OCR of the first version were
removed, so their limitations are no longer listed.

## Games

- **Ren'Py games are read but not translated.** The patch writer exists, but nothing gives the game
  a Thai font yet, so the game check refuses them (`TranslationSupport::NeedsThaiFont`).
- **RPG Maker XP, VX and Ace, and games with packed or encrypted text** are not readable.
- **RPG Maker text outside events is not translated:** item, skill and enemy names, system terms
  and text drawn by plugins stay in the original language.
- **RPG Maker messages are translated line by line**, as the game stores them. A sentence that runs
  over several lines can read unevenly.
- **Games with anti-cheat or online parts** are refused on purpose.

## Translation

- **Lines that fail the check twice stay in the original language.** Resuming or "Try the last
  lines again" sends them to the AI once more. A line keeps failing when the model changes a game
  code or answers in another script.
- **Changing a character's name or gender affects later lines only.** Lines already translated are
  kept as they are.
- **Corrections need the exact original line.** There is no list of translated lines to search yet.

## Gemini and Google Colab

- **A free Gemini key has few requests:** about 5 a minute and 25 a day for each model in December
  2026. Kotone sends up to 80 lines in one request and goes on to the next model when one has
  nothing left; when all are used up, the translation goes on the next day. The limits belong to the
  key's project, so several keys of one project share them.
- **A key whose project pays in advance stops when its credit is used up** (HTTP 402). A free key
  needs a project without billing.
- **Kotone has no spending limit for a paid key.** It shows an estimated cost before the translation
  starts; a limit can be set in Google AI Studio.
- **Text that Google blocks stays in the original language**, together with up to seven lines around
  it.
- **Colab needs two steps by hand:** uploading the notebook and pressing Run all. Google's rules
  forbid using Colab as a service for another program, also through a tunnel, so Kotone does not
  connect to it.
- **Colab gives no promise of a graphics card**, and ends a session that is left alone. Pressing Run
  all again in the same session goes on where it stopped; in a new session it starts again.
- **Other cloud providers are a chat test only**, on the Developer page.

## Local AI

- The measured setup, memory use and open questions are in
  [LOCAL_AI_RUNTIME_PLAYBOOK.md](../architecture/LOCAL_AI_RUNTIME_PLAYBOOK.md).
- Only one game is translated at a time.

## Install and data

- **The originals of replaced files live in the game's `.kotone` folder.** When that folder is
  deleted, removing the translation needs the store's "verify game files" or a reinstall.
- **The uninstaller of version 0.1.5 deletes all of Kotone's data**, also when the installer of a
  newer version offers to uninstall first. Choose "Do not uninstall" when upgrading from 0.1.5, or
  copy `%LOCALAPPDATA%\com.kotone.vntranslator` first. Later versions keep the data.
