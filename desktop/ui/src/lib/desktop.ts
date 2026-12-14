import { useEffect } from 'react';

/** Helpers only the desktop (Tauri) windows use. Safe no-ops in the browser. */

interface TauriCore {
  core: { invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> };
}

function tauri(): TauriCore | undefined {
  return (window as unknown as { __TAURI__?: TauriCore }).__TAURI__;
}

/** Hide one of the app's windows (`main`, `island`, `panel`). */
export function hideWindow(label: 'main' | 'island' | 'panel') {
  void tauri()?.core.invoke('hide_window', { label });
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
