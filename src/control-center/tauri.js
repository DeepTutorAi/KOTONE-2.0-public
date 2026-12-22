// Tauri command and event bridge used by the Control Center modules.

export const { invoke, convertFileSrc } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;

export async function invokeProfileCommand(command, args, normalize) {
  const result = await invoke(command, args);
  return normalize(result);
}
