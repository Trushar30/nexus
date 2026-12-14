/**
 * Nex Pixel face frames. Pure functions: given a state and time, write a
 * brightness (0..1) per dot into an N×N buffer. The renderer morphs between
 * buffers, so every face is just data.
 */

export type NexState = 'idle' | 'listening' | 'thinking' | 'happy' | 'alert' | 'sleep';

export const NEX_STATES: NexState[] = ['idle', 'listening', 'thinking', 'happy', 'alert', 'sleep'];

export interface FaceInput {
  n: number;
  /** Seconds since this state began. */
  t: number;
  /** True while the eyes are shut mid-blink. */
  blink: boolean;
  /** 0..1 voice level for the listening mouth. */
  amplitude: number;
  /** Freeze decorative motion (prefers-reduced-motion). */
  still: boolean;
}

/** Fewer, larger dots at small sizes keep the face legible and crisp. */
export function gridFor(size: number): number {
  if (size < 22) return 5;
  if (size < 40) return 9;
  return 15;
}

/** States whose frame changes over time and so need a running animation loop. */
export function isLive(state: NexState, still: boolean): boolean {
  if (state === 'listening') return true;
  if (still) return false;
  return state === 'thinking' || state === 'happy' || state === 'alert';
}

export function tintFor(state: NexState): string {
  return state === 'alert' ? '#FF6A2B' : '#F5F5F5';
}

interface Geo {
  n: number;
  c: number;
  ex: [number, number];
  ey: number;
  my: number;
  w: number;
  big: boolean;
}

function geometry(n: number): Geo {
  const ex1 = Math.floor(n * 0.27);
  return {
    n,
    c: (n - 1) / 2,
    ex: [ex1, n - 1 - ex1],
    ey: Math.floor(n * 0.36),
    my: n >= 15 ? 10 : Math.round(n * 0.62),
    w: n >= 15 ? 3 : n >= 9 ? 2 : 1,
    big: n >= 15,
  };
}

type Put = (x: number, y: number, v?: number) => void;

function painter(out: Float32Array, n: number): Put {
  return (x, y, v = 1) => {
    const xi = Math.round(x);
    const yi = Math.round(y);
    if (xi < 0 || yi < 0 || xi >= n || yi >= n) return;
    const i = yi * n + xi;
    out[i] = Math.max(out[i] ?? 0, Math.min(1, v));
  };
}

function eyeOpen(put: Put, g: Geo, x: number, half = false) {
  if (!g.big) {
    put(x, g.ey, half ? 0.5 : 1);
    return;
  }
  for (let dy = -1; dy <= 1; dy++) {
    if (half && dy === 1) continue;
    for (let dx = -1; dx <= 1; dx++) {
      const corner = dx !== 0 && dy !== 0;
      put(x + dx, g.ey + dy, corner ? 0.8 : 1);
    }
  }
}

function eyeShut(put: Put, g: Geo, x: number, v = 1) {
  const r = g.big ? 1 : 0;
  for (let dx = -r; dx <= r; dx++) put(x + dx, g.ey + (g.big ? 1 : 0), v);
}

function eyeArch(put: Put, g: Geo, x: number) {
  if (g.n <= 5) return put(x, g.ey);
  const r = g.big ? 2 : 1;
  for (let dx = -r; dx <= r; dx++) put(x + dx, g.ey - (r - Math.abs(dx)) + (g.big ? 1 : 0));
}

function mouthLine(put: Put, g: Geo, from: number, to: number, v = 1) {
  for (let x = from; x <= to; x++) put(x, g.my, v);
}

function wave(put: Put, g: Geo, t: number, amp: number) {
  const maxH = g.big ? 2.6 : 1;
  const level = 0.15 + 0.85 * Math.min(1, Math.max(0, amp));
  const x0 = g.big ? 1 : 0;
  const x1 = g.n - 1 - x0;
  for (let x = x0; x <= x1; x++) {
    const u = (x - x0) / (x1 - x0);
    // Two soft lobes, like a voice waveform, tapering to the edges.
    const env = Math.sin(Math.PI * u) ** 0.8 * (0.45 + 0.55 * Math.abs(Math.sin(Math.PI * u * 2)));
    const osc = 0.55 + 0.45 * Math.sin(t * 9 + x * 1.3) * Math.cos(t * 5.3 - x * 0.7);
    const h = maxH * level * env * osc;
    put(x, g.my, 1);
    for (let k = 1; k <= maxH; k++) {
      const v = Math.min(1, Math.max(0, h - k + 1));
      if (v <= 0.05) break;
      put(x, g.my - k, v);
      put(x, g.my + k, v);
    }
  }
}

function sparkles(put: Put, g: Geo, t: number) {
  const pts: [number, number, number][] = g.big
    ? [[1, 2, 0], [13, 1, 0.15], [12, 3, 0.3], [0, 12, 0.45], [2, 13, 0.2], [14, 11, 0.6], [11, 0, 0.75]]
    : [[0, 0, 0], [g.n - 1, 0, 0.3], [g.n - 1, g.n - 1, 0.6]];
  for (const [x, y, phase] of pts) {
    const burst = Math.max(0, 1 - Math.abs(t - 0.25 - phase * 0.6) / 0.35);
    const twinkle = t > 1.6 ? Math.max(0, Math.sin(t * 2.4 + phase * 9) - 0.6) * 2.5 : 0;
    put(x, y, Math.max(burst, twinkle));
  }
}

export function renderFace(state: NexState, input: FaceInput, out: Float32Array): void {
  out.fill(0);
  const g = geometry(input.n);
  const put = painter(out, input.n);
  const c = Math.round(g.c);
  const t = input.still ? 0.4 : input.t;

  switch (state) {
    case 'idle': {
      for (const x of g.ex) (input.blink ? eyeShut : eyeOpen)(put, g, x);
      mouthLine(put, g, c - g.w, c + g.w);
      break;
    }
    case 'listening': {
      for (const x of g.ex) eyeOpen(put, g, x);
      wave(put, g, input.t, input.amplitude);
      break;
    }
    case 'thinking': {
      eyeOpen(put, g, g.ex[0]);
      eyeOpen(put, g, g.ex[1], true);
      mouthLine(put, g, c - g.w, c);
      for (let i = 0, x = c + 2; x < g.n; i++, x += 2) {
        const scan = input.still ? 0.6 : 0.2 + 0.8 * Math.max(0, Math.sin(t * 5 - i * 1.1));
        put(x, g.my, scan);
      }
      break;
    }
    case 'happy': {
      for (const x of g.ex) eyeArch(put, g, x);
      const w = g.w + 1;
      for (let x = c - w; x <= c + w; x++) {
        const k = (x - c) / w;
        put(x, g.my - (g.big ? 2 : 1) + Math.round((g.big ? 2 : 1) * (1 - k * k)));
      }
      if (!input.still) sparkles(put, g, t);
      break;
    }
    case 'alert': {
      const pulse = 0.78 + 0.22 * Math.sin(t * 7);
      for (const x of g.ex) eyeOpen(put, g, x);
      if (g.big) {
        put(c - 1, g.my, pulse);
        put(c + 1, g.my, pulse);
        put(c, g.my - 1, pulse);
        put(c, g.my + 1, pulse);
      } else put(c, g.my, pulse);
      break;
    }
    case 'sleep': {
      for (const x of g.ex) eyeShut(put, g, x);
      mouthLine(put, g, c - Math.max(1, g.w - 2), c + Math.max(1, g.w - 2));
      for (let i = 0; i < out.length; i++) out[i] = (out[i] ?? 0) * 0.2;
      break;
    }
  }
}
