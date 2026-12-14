import { useSyncExternalStore } from 'react';

/** A tiny observable store: enough for cross-view UI state without a library. */
export function createStore<T>(initial: T) {
  let state = initial;
  const subs = new Set<() => void>();
  const get = () => state;
  const set = (next: T | ((prev: T) => T)) => {
    state = typeof next === 'function' ? (next as (p: T) => T)(state) : next;
    subs.forEach((s) => s());
  };
  const subscribe = (fn: () => void) => {
    subs.add(fn);
    return () => subs.delete(fn);
  };
  const use = <S>(select: (s: T) => S): S => useSyncExternalStore(subscribe, () => select(state));
  return { get, set, use };
}
