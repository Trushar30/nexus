import type { CSSProperties } from 'react';
import { GLYPH_H, GLYPH_W, glyphs } from './glyphs';
import styles from './DotMatrixNumber.module.css';

export interface DotMatrixNumberProps {
  value: number | string;
  /** Left-pad with zeros to this many digits. */
  pad?: number;
  /** Dot pitch in px. Glyph height is 7× this. */
  dot?: number;
  className?: string;
  label?: string;
}

function Digit({ ch, dot }: { ch: string; dot: number }) {
  const cells = glyphs[ch] ?? glyphs[' '] ?? [];
  return (
    <svg
      className={styles.digit}
      width={GLYPH_W * dot}
      height={GLYPH_H * dot}
      viewBox={`0 0 ${GLYPH_W} ${GLYPH_H}`}
      aria-hidden
    >
      {cells.map((on, i) => {
        const x = i % GLYPH_W;
        const y = Math.floor(i / GLYPH_W);
        // Cascade top to bottom, with a slight left-to-right lean.
        const style = { '--d': `${y * 34 + x * 9}ms` } as CSSProperties;
        return <circle key={i} cx={x + 0.5} cy={y + 0.5} r={0.4} className={on ? styles.on : styles.off} style={style} />;
      })}
    </svg>
  );
}

/** Dot-matrix numerals. Each digit re-lights dot by dot when the value changes. */
export function DotMatrixNumber({ value, pad = 0, dot = 6, className, label }: DotMatrixNumberProps) {
  const text = String(value).padStart(pad, '0');
  return (
    <span
      className={[styles.root, className].filter(Boolean).join(' ')}
      style={{ gap: dot * 0.9 }}
      role="img"
      aria-label={label ?? text}
    >
      {text.split('').map((ch, i) => (
        // Keyed by position so a changed digit morphs in place instead of remounting.
        <Digit key={i} ch={ch} dot={dot} />
      ))}
    </span>
  );
}
