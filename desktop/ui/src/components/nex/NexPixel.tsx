import { useEffect, useRef, type CSSProperties } from 'react';
import { useDocumentVisible, usePrefersReducedMotion } from '../../lib/hooks';
import { gridFor, isLive, renderFace, tintFor, type NexState } from './faces';
import styles from './NexPixel.module.css';

export interface NexPixelProps {
  state?: NexState;
  /** Tile edge in CSS pixels. Designed for 16, 48 and 200. */
  size?: number;
  /** 0..1 voice level, drives the listening mouth. */
  amplitude?: number;
  /** Hide the glass tile and draw only the dots. */
  bare?: boolean;
  className?: string;
  onClick?: () => void;
  label?: string;
}

const MORPH_MS = 240;
const STAGGER_MS = 260;
const BLINK_MS = 140;

const easeOut = (p: number) => 1 - (1 - p) ** 3;

/** Per-dot delay: a diagonal sweep with a little grain so the morph feels organic. */
function staggerFor(n: number): Float32Array {
  const d = new Float32Array(n * n);
  for (let y = 0; y < n; y++)
    for (let x = 0; x < n; x++) d[y * n + x] = ((x + y) / (2 * (n - 1))) * STAGGER_MS * 0.75 + Math.random() * STAGGER_MS * 0.25;
  return d;
}

export function NexPixel({ state = 'idle', size = 48, amplitude = 0, bare, className, onClick, label }: NexPixelProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const visible = useDocumentVisible();
  const still = usePrefersReducedMotion();
  const n = gridFor(size);

  // Mutable render state lives in a ref so the RAF loop never re-renders React.
  const r = useRef({
    n,
    cur: new Float32Array(n * n),
    from: new Float32Array(n * n),
    target: new Float32Array(n * n),
    delay: staggerFor(n),
    morphAt: -Infinity,
    stateAt: performance.now(),
    blinkAt: -Infinity,
    amplitude,
    raf: 0,
    draw: (_now: number): boolean => false,
  });
  r.current.amplitude = amplitude;

  // Rebuild buffers if the grid resolution changes with size.
  if (r.current.n !== n) {
    Object.assign(r.current, {
      n,
      cur: new Float32Array(n * n),
      from: new Float32Array(n * n),
      target: new Float32Array(n * n),
      delay: staggerFor(n),
    });
  }

  // Drawing + loop control.
  useEffect(() => {
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext('2d');
    if (!canvas || !ctx) return;
    const s = r.current;
    const dpr = Math.min(3, Math.max(1, window.devicePixelRatio || 1));
    const px = Math.round(size * dpr);
    canvas.width = px;
    canvas.height = px;

    // Integer pitch in device pixels keeps dots on the pixel grid (crisp at 16px).
    const inner = px * (bare ? 0.96 : n <= 5 ? 0.8 : 0.74);
    const pitch = Math.max(2, Math.floor(inner / n));
    const offset = Math.round((px - pitch * n) / 2);
    const rLit = Math.max(0.9, pitch * (n <= 5 ? 0.42 : 0.4));
    const rOff = Math.max(0.6, pitch * 0.26);
    const glow = size >= 96;
    const tint = tintFor(state);
    const live = isLive(state, still);
    const morphSpan = MORPH_MS + STAGGER_MS;

    s.draw = (now: number) => {
      const t = (now - s.stateAt) / 1000;
      const blink = now - s.blinkAt < BLINK_MS;
      renderFace(state, { n, t, blink, amplitude: s.amplitude, still }, s.target);
      const morphing = now - s.morphAt < morphSpan;

      ctx.clearRect(0, 0, px, px);
      for (let y = 0; y < n; y++) {
        for (let x = 0; x < n; x++) {
          const i = y * n + x;
          const to = s.target[i] ?? 0;
          let v = to;
          if (morphing) {
            const p = Math.min(1, Math.max(0, (now - s.morphAt - (s.delay[i] ?? 0)) / MORPH_MS));
            const from = s.from[i] ?? 0;
            v = from + (to - from) * easeOut(p);
          }
          s.cur[i] = v;
          const cx = offset + pitch * (x + 0.5);
          const cy = offset + pitch * (y + 0.5);
          if (n > 5 && v < 0.6) {
            ctx.globalAlpha = state === 'sleep' ? 0.04 : 0.09;
            ctx.fillStyle = '#F5F5F5';
            ctx.beginPath();
            ctx.arc(cx, cy, rOff, 0, Math.PI * 2);
            ctx.fill();
          }
          if (v < 0.02) continue;
          ctx.fillStyle = tint;
          if (glow && v > 0.5) {
            ctx.globalAlpha = 0.1 * v;
            ctx.beginPath();
            ctx.arc(cx, cy, pitch * 0.95, 0, Math.PI * 2);
            ctx.fill();
          }
          ctx.globalAlpha = Math.min(1, v);
          ctx.beginPath();
          ctx.arc(cx, cy, rLit * (0.55 + 0.45 * v), 0, Math.PI * 2);
          ctx.fill();
        }
      }
      ctx.globalAlpha = 1;
      return live || morphing || blink;
    };

    if (!visible) return; // Hidden tab: no RAF, no timers.

    const loop = (now: number) => {
      s.raf = s.draw(now) ? requestAnimationFrame(loop) : 0;
    };
    s.raf = requestAnimationFrame(loop);

    // Idle blinks on a random 4–7s timer; the loop only runs for the blink itself.
    let blinkTimer: ReturnType<typeof setTimeout> | undefined;
    if (state === 'idle' && !still) {
      const schedule = () => {
        blinkTimer = setTimeout(() => {
          s.blinkAt = performance.now();
          if (!s.raf) s.raf = requestAnimationFrame(loop);
          schedule();
        }, 4000 + Math.random() * 3000);
      };
      schedule();
    }
    return () => {
      cancelAnimationFrame(s.raf);
      s.raf = 0;
      clearTimeout(blinkTimer);
    };
  }, [state, size, n, bare, still, visible]);

  // Start a morph whenever the state changes (snapshot what is on screen now).
  const prevState = useRef(state);
  useEffect(() => {
    if (prevState.current === state) return;
    prevState.current = state;
    const s = r.current;
    s.from.set(s.cur);
    s.delay = staggerFor(n);
    s.morphAt = still ? -Infinity : performance.now();
    s.stateAt = performance.now();
  }, [state, n, still]);

  const style = { '--size': `${size}px` } as CSSProperties;
  const name = label ?? `Nex is ${state}`;
  const Tag = onClick ? 'button' : 'div';
  return (
    <Tag
      className={[styles.tile, bare && styles.bare, size < 28 && styles.small, className].filter(Boolean).join(' ')}
      style={style}
      onClick={onClick}
      aria-label={name}
      role={onClick ? undefined : 'img'}
      data-state={state}
      type={onClick ? 'button' : undefined}
    >
      <canvas ref={canvasRef} className={styles.canvas} aria-hidden />
      {!bare && <span className={styles.led} aria-hidden />}
    </Tag>
  );
}
