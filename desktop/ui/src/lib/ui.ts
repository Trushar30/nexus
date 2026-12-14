import { createStore } from './store';
import type { NexState } from '../components/nex/faces';

export type ToastTone = 'default' | 'success' | 'nex' | 'warn';

export interface ToastAction {
  label: string;
  onClick: () => void;
  primary?: boolean;
}

export interface Toast {
  id: string;
  title: string;
  body?: string;
  tone: ToastTone;
  progress?: number; // 0..1, renders a bar
  actions?: ToastAction[];
}

export const toastStore = createStore<Toast[]>([]);

const timers = new Map<string, ReturnType<typeof setTimeout>>();

export function dismissToast(id: string) {
  toastStore.set((ts) => ts.filter((t) => t.id !== id));
  clearTimeout(timers.get(id));
  timers.delete(id);
}

/** Show or update a toast. Passing an existing id updates it in place. */
export function toast(t: Omit<Toast, 'id' | 'tone'> & { id?: string; tone?: ToastTone; sticky?: boolean }) {
  const id = t.id ?? Math.random().toString(36).slice(2);
  const next: Toast = { id, title: t.title, body: t.body, tone: t.tone ?? 'default', progress: t.progress, actions: t.actions };
  toastStore.set((ts) => {
    const exists = ts.some((x) => x.id === id);
    return exists ? ts.map((x) => (x.id === id ? next : x)) : [...ts.slice(-3), next];
  });
  clearTimeout(timers.get(id));
  if (!t.sticky) timers.set(id, setTimeout(() => dismissToast(id), 3400));
  return id;
}

export const paletteStore = createStore(false);
export const nexStore = createStore<NexState>('idle');
