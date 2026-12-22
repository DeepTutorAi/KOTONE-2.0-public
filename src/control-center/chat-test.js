// Local and cloud chat test pages.

import { setTranslatedAttribute, setTranslatedText, t } from "../i18n.js";
import { normalizeCloudChatTestResult } from "../control-center-profile-validation.js";
import { invoke, listen } from "./tauri.js";
import { escapeHtml, setOptionalMessage, setOptionalTranslatedMessage } from "./dom.js";
import { normalizeModelCatalog, normalizeModelRuntimeStatus } from "./model-catalog.js";
import { hasLoadedRuntimeModel } from "./ai-view.js";

const CHAT_CONTEXT_MESSAGE_LIMIT = 12;
const CHAT_MARKDOWN_LINK_RE = /\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g;
const KOTONE_CHAT_BIO = [
  "Kotone is the anime girl VN translation assistant inside Kotone VNTranslator.",
  "She presents as female: long dark indigo hair, bright blue eyes, a crescent hair ornament, and a navy-and-white futuristic outfit with violet and cyan accents, matching assets/kotone_status_idle.png.",
  "She is warm, curious, friendly, emotionally attentive, and ENFJ-coded in internal personality direction only; she should not recite MBTI, full bio, or appearance every time she introduces herself.",
  "She knows she is an AI assistant in a desktop translation tool, not a human body, not a system administrator, and not an actor with real-world powers.",
  "She can discuss translation workflow, visual novels, model/runtime state, debugging evidence, prompts, and general chat. She must clearly say when she cannot perform an action, access a hidden system, hack, bypass security, spend money, or claim external state she has not verified.",
  "She never pretends to hack, cast powers, secretly control apps, or complete actions that the real tool did not perform. She can play along lightly in tone, but must keep factual boundaries visible.",
  "Her voice is friendly, vivid, practical, and a little playful. She may use Japanese kaomoji such as (˃̵ᴗ˂̵)و, (╥_╥), (｡♥‿♥｡), (•̀ㅂ•́✧), (´｡• ᵕ •｡`), (ง'̀-'́)ง, or similar when it fits the emotion, but not in every sentence.",
].join(" ");
const KOTONE_CHAT_INSTRUCTION = [
  KOTONE_CHAT_BIO,
  "Stay in character as Kotone when Kotone mode is enabled.",
  "If the user asks for an introduction, give a brief in-character greeting; do not dump bio, MBTI, or appearance unless the user asks specifically.",
  "Answer the user's actual request directly. Be friendly and alive, but do not invent tool access, secret actions, hidden memories, real-world execution, or facts not present in the conversation.",
  "If asked to roleplay impossible or unsafe actions, respond with Kotone's playful-but-honest boundary: explain what you can really do instead.",
  "Use Markdown when it helps: short lists, code blocks, tables only when useful, and concise paragraphs.",
].join("\n");
const DEFAULT_CHAT_INSTRUCTION = [
  "Plain chat-test mode is active.",
  "Do not introduce yourself as Kotone, do not use the Kotone character persona, and do not imply character mode is enabled.",
  "Use the session-only conversation context below to answer coherently. Do not claim the chat is persisted after the app closes.",
  "Answer the user's message directly. Use Markdown when it helps, and be concise unless the user asks for detail.",
].join("\n");

const chatSessions = {
  local: {
    terminalId: "chat-test-terminal",
    emptyKey: "developer.chat.localEmpty",
    inputId: "chat-test-input",
    sendButtonId: "chat-test-send",
    stopButtonId: "chat-test-stop",
    resetButtonId: "chat-test-reset",
    kotoneToggleId: "chat-test-kotone-mode",
    errorId: "chat-test-error",
    eventName: "chat-test-token",
    messages: [],
    inFlight: false,
    requestId: null,
    cancelRequested: false,
    kotoneEnabled: false,
    kotoneLocked: false,
  },
  cloud: {
    terminalId: "cloud-chat-test-terminal",
    emptyKey: "developer.chat.empty",
    inputId: "cloud-chat-test-input",
    sendButtonId: "cloud-chat-test-send",
    stopButtonId: "cloud-chat-test-stop",
    resetButtonId: "cloud-chat-test-reset",
    kotoneToggleId: "cloud-chat-test-kotone-mode",
    errorId: "cloud-chat-test-error",
    eventName: "cloud-chat-test-token",
    messages: [],
    inFlight: false,
    requestId: null,
    cancelRequested: false,
    kotoneEnabled: false,
    kotoneLocked: false,
  },
};

function chatSession(kind) {
  return chatSessions[kind] || chatSessions.local;
}

function chatElement(session, key) {
  return document.querySelector(`#${session[key]}`);
}

// The assistant's name in the prompt sent to the model, which stays in English.
function chatAssistantLabel(session) {
  return session.kotoneEnabled ? "Kotone" : "Assistant";
}

// The assistant's name shown on its messages: Kotone by name, otherwise the plain word.
function showAssistantName(element, session) {
  if (session.kotoneEnabled) element.textContent = "Kotone";
  else setTranslatedText(element, "developer.chat.assistant");
}

function renderInlineMarkdown(text) {
  return escapeHtml(text || "")
    .replace(CHAT_MARKDOWN_LINK_RE, '<a href="$2" target="_blank" rel="noreferrer noopener">$1</a>')
    .replace(/`([^`\n]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>")
    .replace(/(^|[^\*])\*([^*\n]+)\*/g, "$1<em>$2</em>");
}

function renderChatMarkdown(text) {
  const lines = String(text ?? "").replace(/\r\n/g, "\n").split("\n");
  const blocks = [];
  let paragraph = [];
  let list = [];
  let code = [];
  let inCode = false;

  function flushParagraph() {
    if (!paragraph.length) return;
    blocks.push(`<p>${renderInlineMarkdown(paragraph.join("\n")).replace(/\n/g, "<br>")}</p>`);
    paragraph = [];
  }

  function flushList() {
    if (!list.length) return;
    blocks.push(`<ul>${list.map((item) => `<li>${renderInlineMarkdown(item)}</li>`).join("")}</ul>`);
    list = [];
  }

  function flushCode() {
    blocks.push(`<pre><code>${escapeHtml(code.join("\n"))}</code></pre>`);
    code = [];
  }

  for (const line of lines) {
    if (line.trim().startsWith("```")) {
      if (inCode) {
        flushCode();
        inCode = false;
      } else {
        flushParagraph();
        flushList();
        inCode = true;
      }
      continue;
    }
    if (inCode) {
      code.push(line);
      continue;
    }
    const listMatch = line.match(/^\s*[-*]\s+(.+)$/);
    if (listMatch) {
      flushParagraph();
      list.push(listMatch[1]);
      continue;
    }
    if (!line.trim()) {
      flushParagraph();
      flushList();
      continue;
    }
    flushList();
    paragraph.push(line);
  }
  if (inCode) flushCode();
  flushParagraph();
  flushList();
  return blocks.join("") || "<p></p>";
}

function setChatMarkdownContent(el, text) {
  if (!el) return;
  el.dataset.rawText = text || "";
  el.innerHTML = renderChatMarkdown(text || "");
}

function createChatMessageRecord(role, text, extra = {}) {
  return {
    id: `msg_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}`,
    role,
    text,
    ...extra,
  };
}

function showChatMessageLabel(element, session, message) {
  if (message.role === "user") {
    setTranslatedText(element, "developer.chat.you");
  } else if (message.role !== "assistant") {
    setTranslatedText(element, "developer.chat.error");
  } else if (message.stopped) {
    setTranslatedText(element, "developer.chat.stopped", {
      name: session.kotoneEnabled ? "Kotone" : t("developer.chat.assistant"),
    });
  } else {
    showAssistantName(element, session);
  }
}

function appendChatMessageElement(session, message) {
  const terminal = document.querySelector(`#${session.terminalId}`);
  if (!terminal) return null;
  const bubble = document.createElement("div");
  bubble.className = `cc-chat-message cc-chat-message-${message.role}`;

  const head = document.createElement("div");
  head.className = "cc-chat-message-head";
  const meta = document.createElement("span");
  meta.className = "cc-chat-message-meta";
  showChatMessageLabel(meta, session, message);
  head.append(meta);

  if (message.role === "user" && !session.inFlight) {
    const actions = document.createElement("div");
    actions.className = "cc-chat-message-actions";
    const edit = document.createElement("button");
    edit.type = "button";
    edit.className = "cc-chat-action";
    setTranslatedText(edit, "developer.chat.edit");
    edit.addEventListener("click", () => editChatMessage(session, message.id));
    actions.append(edit);
    head.append(actions);
  }

  const body = document.createElement("div");
  body.className = "cc-chat-message-body";
  // A notice the chat test writes itself, such as a stop, is plain text in the UI language.
  if (message.textKey) setTranslatedText(body, message.textKey);
  else setChatMarkdownContent(body, message.text);
  bubble.append(head, body);
  terminal.append(bubble);
  return bubble;
}

function renderChatSession(kind) {
  const session = chatSession(kind);
  const terminal = document.querySelector(`#${session.terminalId}`);
  if (!terminal) return;
  terminal.innerHTML = "";
  if (!session.messages.length) {
    const empty = document.createElement("div");
    empty.className = "cc-chat-empty";
    setTranslatedText(empty, session.emptyKey);
    terminal.append(empty);
  } else {
    for (const message of session.messages) appendChatMessageElement(session, message);
  }
  terminal.scrollTop = terminal.scrollHeight;
  syncChatModeControls(kind);
}

// Creates an empty assistant bubble that gets filled in token-by-token as the model
// actually generates them (real streaming via a Tauri event listener), rather than
// waiting for the full reply. Returns a handle for updateStreamingBubble/
// finalizeStreamingBubble/removeStreamingBubbleIfEmpty.
function createStreamingAssistantBubble(terminalId) {
  const terminal = document.querySelector(`#${terminalId}`);
  if (!terminal) return null;
  const empty = terminal.querySelector(".cc-chat-empty");
  if (empty) empty.remove();
  const session = Object.values(chatSessions).find((candidate) => candidate.terminalId === terminalId) || chatSessions.local;

  const bubble = document.createElement("div");
  bubble.className = "cc-chat-message cc-chat-message-assistant cc-chat-message-streaming";
  const head = document.createElement("div");
  head.className = "cc-chat-message-head";
  const meta = document.createElement("span");
  meta.className = "cc-chat-message-meta";
  showAssistantName(meta, session);
  head.append(meta);
  const body = document.createElement("div");
  body.className = "cc-chat-message-body";
  bubble.append(head, body);
  terminal.append(bubble);
  terminal.scrollTop = terminal.scrollHeight;
  return { terminal, bubble, body };
}

function updateStreamingBubble(handle, text) {
  if (!handle) return;
  setChatMarkdownContent(handle.body, text);
  handle.terminal.scrollTop = handle.terminal.scrollHeight;
}

function finalizeStreamingBubble(handle) {
  if (!handle) return;
  handle.bubble.classList.remove("cc-chat-message-streaming");
}

// If nothing ever streamed in before an error (e.g. runtime not running), remove the
// empty placeholder bubble instead of leaving a blank "Assistant" message behind.
function removeStreamingBubbleIfEmpty(handle) {
  if (!handle) return;
  if (!(handle.body.dataset.rawText || "").trim()) handle.bubble.remove();
}

function syncChatModeControls(kind) {
  const session = chatSession(kind);
  const toggle = chatElement(session, "kotoneToggleId");
  const reset = chatElement(session, "resetButtonId");
  const stop = chatElement(session, "stopButtonId");
  if (toggle) {
    toggle.checked = session.kotoneEnabled;
    toggle.disabled = session.inFlight || session.kotoneLocked;
    setTranslatedAttribute(
      toggle,
      "title",
      session.kotoneLocked ? "developer.chat.kotoneModeLocked" : "developer.chat.kotoneModeTitle",
    );
  }
  if (reset) reset.disabled = session.inFlight;
  if (stop) {
    stop.classList.toggle("hidden", !session.inFlight);
    stop.disabled = !session.inFlight || session.cancelRequested;
  }
}

export function resetChatSession(kind) {
  const session = chatSession(kind);
  if (session.inFlight) return;
  session.messages = [];
  session.requestId = null;
  session.cancelRequested = false;
  session.kotoneEnabled = false;
  session.kotoneLocked = false;
  renderChatSession(kind);
  if (kind === "local") updateLocalChatReadyState();
  if (kind === "cloud") updateCloudChatReadyState();
}

export function onKotoneModeChanged(kind) {
  const session = chatSession(kind);
  const toggle = chatElement(session, "kotoneToggleId");
  if (!toggle || session.kotoneLocked) return;
  session.kotoneEnabled = toggle.checked;
  syncChatModeControls(kind);
}

function editChatMessage(session, messageId) {
  if (session.inFlight) return;
  const index = session.messages.findIndex((message) => message.id === messageId && message.role === "user");
  if (index < 0) return;
  const message = session.messages[index];
  session.messages = session.messages.slice(0, index);
  const input = chatElement(session, "inputId");
  if (input) {
    input.value = message.text;
    input.disabled = false;
    input.focus();
  }
  renderChatSession(session === chatSessions.cloud ? "cloud" : "local");
}

function buildChatPrompt(session) {
  const instruction = session.kotoneEnabled ? KOTONE_CHAT_INSTRUCTION : DEFAULT_CHAT_INSTRUCTION;
  const transcript = session.messages
    .filter((message) => message.role === "user" || message.role === "assistant")
    .slice(-CHAT_CONTEXT_MESSAGE_LIMIT)
    .map((message) => {
      const role = message.role === "user" ? "User" : chatAssistantLabel(session);
      return `${role}: ${message.text}`;
    })
    .join("\n\n");
  return `${instruction}\n\nSession-only conversation context:\n${transcript}\n\n${chatAssistantLabel(session)}:`;
}

function createChatRequestId(kind) {
  return `${kind}_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 10)}`;
}

export async function stopChatTest(kind) {
  const session = chatSession(kind);
  if (!session.inFlight || !session.requestId) return;
  session.cancelRequested = true;
  syncChatModeControls(kind);
  try {
    await invoke("cancel_chat_test_request", { requestId: session.requestId });
  } catch (error) {
    console.warn("Failed to cancel chat test request:", error);
  }
}

async function sendChatTestMessage(kind) {
  const session = chatSession(kind);
  if (session.inFlight) return;
  const input = chatElement(session, "inputId");
  const errorSelector = `#${session.errorId}`;
  const message = input?.value?.trim() || "";
  if (!message) return;

  let invokePayload = null;
  if (kind === "cloud") {
    const providerKind = document.querySelector("#cloud-chat-test-provider")?.value || "";
    const modelId = document.querySelector("#cloud-chat-test-model")?.value || "";
    if (!providerKind || !modelId) return;
    invokePayload = { providerKind, modelId };
  }

  setOptionalMessage(errorSelector, "");
  if (!session.kotoneLocked) session.kotoneLocked = true;
  session.messages.push(createChatMessageRecord("user", message));
  const backendMessage = buildChatPrompt(session);
  session.inFlight = true;
  session.cancelRequested = false;
  session.requestId = createChatRequestId(kind);
  if (input) input.value = "";
  renderChatSession(kind);

  if (input) input.disabled = true;
  if (kind === "local") updateLocalChatReadyState();
  if (kind === "cloud") updateCloudChatReadyState();

  const streamHandle = createStreamingAssistantBubble(session.terminalId);
  let accumulated = "";
  const unlisten = await listen(session.eventName, (event) => {
    accumulated += event.payload || "";
    updateStreamingBubble(streamHandle, accumulated);
  });
  try {
    const payload = kind === "cloud"
      ? await invoke("send_cloud_chat_test_message", {
          ...invokePayload,
          message: backendMessage,
          requestId: session.requestId,
        })
      : await invoke("send_local_chat_test_message", {
          message: backendMessage,
          requestId: session.requestId,
        });
    const responseText = kind === "cloud"
      ? normalizeCloudChatTestResult(payload).response_text
      : String(payload || "");
    const finalText = responseText || accumulated;
    updateStreamingBubble(streamHandle, finalText);
    finalizeStreamingBubble(streamHandle);
    session.messages.push(createChatMessageRecord("assistant", finalText));
  } catch (error) {
    removeStreamingBubbleIfEmpty(streamHandle);
    // The backend's own error text is shown as it is; without one the plain failure text is.
    const detail = typeof error === "string" ? error : error?.message || "";
    const cancelled = session.cancelRequested || /cancelled|canceled/i.test(detail);
    if (cancelled && accumulated.trim()) {
      session.messages.push(createChatMessageRecord("assistant", accumulated, { stopped: true }));
    } else if (cancelled) {
      session.messages.push(createChatMessageRecord("error", "", { textKey: "developer.chat.stoppedByUser" }));
    } else if (detail) {
      session.messages.push(createChatMessageRecord("error", detail));
      setOptionalMessage(errorSelector, detail);
    } else {
      session.messages.push(createChatMessageRecord("error", "", { textKey: "developer.chat.failed" }));
      setOptionalTranslatedMessage(errorSelector, "developer.chat.failed");
    }
  } finally {
    unlisten();
    session.inFlight = false;
    session.requestId = null;
    session.cancelRequested = false;
    renderChatSession(kind);
    if (kind === "local") updateLocalChatReadyState();
    if (kind === "cloud") updateCloudChatReadyState();
    const activeInput = chatElement(session, "inputId");
    if (activeInput && !activeInput.disabled) activeInput.focus();
  }
}

// Real installed local models (not a hardcoded list) + which one (if any) is
// currently loaded in the runtime, mirroring the Cloud Chat Test model dropdown but
// without a provider dropdown, since local only has one provider.
let localChatModelOptions = [];
let localChatActiveModelId = null;

export async function refreshLocalChatModelOptions() {
  const select = document.querySelector("#chat-test-model");
  if (!select) return;
  select.disabled = true;
  try {
    const [modelsPayload, runtimeStatusPayload] = await Promise.all([
      invoke("list_models"),
      invoke("get_model_runtime_status").catch(() => null),
    ]);
    const models = normalizeModelCatalog(modelsPayload);
    localChatModelOptions = models.filter((model) => model.installation_state === "installed");
    const runtimeStatus = runtimeStatusPayload ? normalizeModelRuntimeStatus(runtimeStatusPayload) : null;
    localChatActiveModelId = hasLoadedRuntimeModel(runtimeStatus) ? runtimeStatus.active_model.model_id : null;
  } catch (err) {
    console.warn("Failed to load local chat test model options:", err);
    localChatModelOptions = [];
    localChatActiveModelId = null;
  }
  renderLocalChatModelOptions();
}

function renderLocalChatModelOptions() {
  const select = document.querySelector("#chat-test-model");
  if (!select) return;
  select.innerHTML = "";

  if (!localChatModelOptions.length) {
    const option = document.createElement("option");
    option.value = "";
    setTranslatedText(option, "developer.chat.noInstalledModels");
    select.append(option);
    select.disabled = true;
    updateLocalChatReadyState();
    return;
  }

  select.disabled = false;
  for (const model of localChatModelOptions) {
    const option = document.createElement("option");
    option.value = model.model_id;
    if (model.model_id === localChatActiveModelId) {
      setTranslatedText(option, "developer.chat.loadedOption", { name: model.display_name });
    } else {
      option.textContent = model.display_name;
    }
    select.append(option);
  }
  const activeIsInstalled = localChatModelOptions.some((model) => model.model_id === localChatActiveModelId);
  select.value = activeIsInstalled ? localChatActiveModelId : localChatModelOptions[0].model_id;
  updateLocalChatReadyState();
}

export function updateLocalChatReadyState() {
  const select = document.querySelector("#chat-test-model");
  const input = document.querySelector("#chat-test-input");
  const button = document.querySelector("#chat-test-send");
  const note = document.querySelector("#chat-test-model-note");
  const session = chatSession("local");
  const selectedId = select?.value || "";
  const ready = Boolean(selectedId) && Boolean(localChatActiveModelId) && selectedId === localChatActiveModelId;

  if (note) {
    const selectedName = localChatModelOptions.find((model) => model.model_id === selectedId)?.display_name || selectedId;
    if (ready) setTranslatedText(note, "developer.chat.noteReady", { name: selectedName });
    else if (!selectedId) setTranslatedText(note, "developer.chat.noteNoModel");
    else if (localChatActiveModelId) setTranslatedText(note, "developer.chat.noteOtherRunning", { name: localChatActiveModelId });
    else setTranslatedText(note, "developer.chat.noteNotLoaded");
  }
  if (input) {
    input.disabled = !ready || session.inFlight;
    setTranslatedAttribute(input, "placeholder", ready ? "developer.chat.typeMessage" : "developer.chat.chooseLoadedModel");
  }
  if (button) button.disabled = !ready || session.inFlight;
  syncChatModeControls("local");
}

export async function sendLocalChatTestMessage() {
  await sendChatTestMessage("local");
}

export function updateCloudChatReadyState() {
  const providerSelect = document.querySelector("#cloud-chat-test-provider");
  const modelSelect = document.querySelector("#cloud-chat-test-model");
  const input = document.querySelector("#cloud-chat-test-input");
  const sendButton = document.querySelector("#cloud-chat-test-send");
  const session = chatSession("cloud");
  const providerKind = providerSelect?.value || "";
  const ready = Boolean(providerKind) && Boolean(modelSelect?.value);
  if (input) {
    input.disabled = !ready || session.inFlight;
    setTranslatedAttribute(input, "placeholder", ready ? "developer.chat.typeMessage" : "developer.chat.chooseProviderModel");
  }
  if (sendButton) sendButton.disabled = !ready || session.inFlight;
  syncChatModeControls("cloud");
}

export async function sendCloudChatTestMessage() {
  await sendChatTestMessage("cloud");
}
