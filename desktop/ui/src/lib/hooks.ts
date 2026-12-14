import { useEffect, useRef, useState } from 'react';
import { getBridge, type BridgeEvents, type EventName, type NexusBridge } from './bridge';

/** The resolved bridge, or null on the first paint. */
export function useBridge(): NexusBridge | null {
  const [bridge, setBridge] = useState<NexusBridge | null>(null);
  useEffect(() => {
    let alive = true;
    void getBridge().then((b) => alive && setBridge(b));
    return () => {
      alive = false;
    };
  }, []);
  return bridge;
}

/** Load a snapshot, then keep it fresh from a bridge event that carries the whole value. */
export function useLive<E extends EventName>(
  event: E,
  load: (b: NexusBridge) => Promise<BridgeEvents[E]>,
  fallback: BridgeEvents[E],
): BridgeEvents[E] {
  const [value, setValue] = useState(fallback);
  useEffect(() => {
    let alive = true;
    let off: (() => void) | undefined;
    void getBridge().then((b) => {
      if (!alive) return;
      void load(b).then((v) => alive && setValue(v));
      off = b.listen(event, (v) => setValue(v));
    });
    return () => {
      alive = false;
      off?.();
    };
    // `load` is a stable module-level function at every call site.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [event]);
  return value;
}

/** Subscribe to a bridge event for side effects. */
export function useBridgeEvent<E extends EventName>(event: E, cb: (payload: BridgeEvents[E]) => void) {
  const handler = useRef(cb);
  useEffect(() => {
    handler.current = cb;
  });
  useEffect(() => {
    let off: (() => void) | undefined;
    let alive = true;
    void getBridge().then((b) => {
      if (alive) off = b.listen(event, (p) => handler.current(p));
    });
    return () => {
      alive = false;
      off?.();
    };
  }, [event]);
}

export function useDocumentVisible(): boolean {
  const [visible, setVisible] = useState(() => document.visibilityState === 'visible');
  useEffect(() => {
    const on = () => setVisible(document.visibilityState === 'visible');
    document.addEventListener('visibilitychange', on);
    return () => document.removeEventListener('visibilitychange', on);
  }, []);
  return visible;
}

export function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() => window.matchMedia('(prefers-reduced-motion: reduce)').matches);
  useEffect(() => {
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    const on = () => setReduced(mq.matches);
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  }, []);
  return reduced;
}
