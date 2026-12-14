import { useEffect } from 'react';

/** Helpers only the desktop (Tauri) windows use. Safe no-ops in the browser. */

interface TauriCore {
  core: { invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> };
  event: { listen<T>(event: string, cb: (e: { payload: T }) => void): Promise<() => void> };
}

function tauri(): TauriCore | undefined {
  return (window as unknown as { __TAURI__?: TauriCore }).__TAURI__;
}

/** Hide one of the app's windows (`main`, `island`, `panel`, `toast`). */
export function hideWindow(label: 'main' | 'island' | 'panel' | 'toast') {
  void tauri()?.core.invoke('hide_window', { label });
}

/** Subscribe to a raw Tauri event (e.g. `tauri://drag-drop`). No-op in the browser. */
export function listenTauri<T>(event: string, cb: (payload: T) => void): () => void {
  const t = tauri();
  if (!t) return () => {};
  let off: (() => void) | null = null;
  let cancelled = false;
  void t.event.listen<T>(event, (e) => cb(e.payload)).then((fn) => {
    if (cancelled) fn();
    else off = fn;
  });
  return () => {
    cancelled = true;
    off?.();
  };
}

/** Payload of Tauri's window drag-drop events (position in physical px). */
export interface TauriDragPayload {
  paths?: string[];
  position: { x: number; y: number };
}

/** Borderless transparent windows (island, panel) need a transparent page background. */
export function useTransparentWindow(on: boolean) {
  useEffect(() => {
    if (!on) return;
    const els = [document.documentElement, document.body];
    const prev = els.map((el) => el.style.background);
    els.forEach((el) => (el.style.background = 'transparent'));
    return () => els.forEach((el, i) => (el.style.background = prev[i] ?? ''));
  }, [on]);
}
