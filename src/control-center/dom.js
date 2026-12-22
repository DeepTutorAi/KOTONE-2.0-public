// DOM helpers and display labels shared by the Control Center pages.

import { clearTranslatedText, setTranslatedText } from "../i18n.js";
import {
  isRecord,
  optionalString,
  supportedK4TargetLanguage,
} from "../control-center-profile-validation.js";

export function selectedTargetLanguage() {
  return supportedK4TargetLanguage(document.querySelector("#target-lang-select")?.value);
}

export function languageLabel(value) {
  const map = {
    auto: "Auto-detect",
    ja: "Japanese",
    "zh-Hans": "Chinese (Simplified)",
    "zh-Hant": "Chinese (Traditional)",
    ko: "Korean",
    en: "English",
    th: "Thai",
  };
  return map[value] || labelFor(value);
}

export function statusColor(tone) {
  if (tone === "success") return "var(--cc-success)";
  if (tone === "error") return "var(--cc-error)";
  return "var(--cc-warning)";
}

export function setStatusValue(selector, value, tone) {
  const el = document.querySelector(selector);
  if (!el) return;
  el.textContent = value;
  el.style.color = statusColor(tone);
}

const GAME_ANALYSIS_LABELS = {
  unity_mono: "Unity Mono",
  unity_il2_cpp: "Unity IL2CPP",
  renpy: "Ren'Py",
  rpg_maker: "RPG Maker",
  kirikiri: "Kirikiri",
  tyrano_script: "TyranoScript",
  nscripter: "NScripter",
  siglus_engine: "SiglusEngine",
  artemis_system_nnn: "Artemis",
  iga0_himorogi: "IGA0 / Himorogi",
  unreal: "Unreal",
  unknown: "Unknown",
  high: "High",
  medium: "Medium",
  low: "Low",
  none: "None",
  x86: "x86",
  x64: "x64",
  arm64: "ARM64",
  safe_offline: "Safe Offline",
  likely_offline: "Likely Offline",
  unknown_mixed: "Unknown / Mixed",
  online_or_anti_cheat_risk: "Online or Anti-Cheat Risk",
  informational: "Informational",
  warning: "Warning",
  blocking: "Blocking",
  supported: "Supported",
  candidate: "Candidate",
  manual_review: "Manual Review",
  unsupported: "Unsupported",
  requires_verified_adapter: "Requires Verified Adapter",
  blocked: "Blocked",
  available: "Available",
  recommended_fallback: "Recommended Fallback",
  restricted: "Restricted",
  implemented_unverified: "Implemented, Runtime Unverified",
  backend_tested: "Backend Tested",
  backend_tested_temp_fixture_only: "Backend Tested (Temp Fixtures)",
  not_proven: "Not Proven",
  not_performed: "Not Performed",
  display_only_disabled: "Display Only (Disabled)",
  model_ready: "Model Ready",
  model_ready_with_warnings: "Model Ready With Warnings",
  denied_runtime_not_loaded: "Runtime Not Loaded",
  denied_runtime_not_running: "Runtime Not Running",
  denied_health_not_ready: "Runtime Health Not Ready",
  denied_provider_not_ready: "Provider Not Ready",
  denied_active_model_invalid: "Active Model Invalid",
  local_llama_cpp: "Local llama.cpp",
  verified_production_manifest: "Verified local setup",
  candidate_manifest_not_verified: "Unavailable until verified",
  existing_setup_flow_available: "Installable with Setup",
  disabled_candidate_manifest_not_verified: "Not available for install yet",
  installed: "Installed",
  not_installed: "Not installed",
  runtime_missing: "Runtime missing",
  model_missing: "Model missing",
  manifest_not_verified: "Unavailable until verified",
  openai: "OpenAI",
  gemini: "Gemini",
  deepseek: "DeepSeek",
  qwen: "Qwen",
  claude: "Claude",
  testing: "Testing",
  passed: "Passed",
  failed: "Failed",
  unverified: "Unverified",
  rate_limited: "Rate Limited",
  provider_unreachable: "Provider Unreachable",
};

export function labelFor(value) {
  if (!value) return "\u2014";
  return GAME_ANALYSIS_LABELS[value] || String(value).replace(/_/g, " ");
}

function lastPathSegment(path) {
  const trimmed = optionalString(path);
  if (!trimmed) return "";
  return trimmed.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean).pop() || "";
}

export function readableGameNameFromPath(path) {
  return lastPathSegment(path)
    .replace(/[_-]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

export function userFacingGameName(profile) {
  if (!isRecord(profile)) return "No game";
  const stored = optionalString(profile.display_name);
  if (stored && stored.toLowerCase() !== "game") return stored;
  return readableGameNameFromPath(profile.canonical_installation_path)
    || readableGameNameFromPath(profile.canonical_executable_path)
    || stored
    || "Saved game";
}

export function escapeHtml(str) {
  const d = document.createElement("div");
  d.textContent = str;
  return d.innerHTML;
}

export function setText(selector, value) {
  const el = document.querySelector(selector);
  if (el) el.textContent = value || "\u2014";
}

/**
 * Adds a term and its value to a description list. The term is the text of `labelKey`; the
 * value is the text of `{ key, params }`, or `{ text }` shown as it is. Returns [term, value].
 */
export function appendTranslatedMeta(container, labelKey, value) {
  const dt = document.createElement("dt");
  setTranslatedText(dt, labelKey);
  const dd = document.createElement("dd");
  if (value.key) setTranslatedText(dd, value.key, value.params);
  else dd.textContent = value.text || "—";
  container.append(dt, dd);
  return [dt, dd];
}

export function setOptionalMessage(selector, message) {
  const el = document.querySelector(selector);
  if (!el) return;
  clearTranslatedText(el);
  el.textContent = message;
  el.classList.toggle("hidden", !message);
}

/** Shows the text of `key` in a message element; a language switch translates it again. */
export function setOptionalTranslatedMessage(selector, key, params = {}) {
  const el = document.querySelector(selector);
  if (!el) return;
  setTranslatedText(el, key, params);
  el.classList.remove("hidden");
}
