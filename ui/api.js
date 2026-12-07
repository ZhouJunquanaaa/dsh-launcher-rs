// Tauri 2 IPC & Event bridge
const tauriCore = window.__TAURI__?.core;
const tauriEvent = window.__TAURI__?.event;

export async function invoke(cmd, args = {}) {
  if (!tauriCore?.invoke) {
    throw new Error('Tauri runtime not available');
  }
  return await tauriCore.invoke(cmd, args);
}

export async function listen(eventName, handler) {
  if (!tauriEvent?.listen) {
    return () => {};
  }
  return await tauriEvent.listen(eventName, (ev) => handler(ev.payload));
}
