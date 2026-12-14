import type { CSSProperties } from 'react';
import { DotMatrixNumber } from '../../components/dot/DotMatrixNumber';
import { Card } from '../../components/ui/Card';
import styles from './GaugeCard.module.css';

const TICKS = 44;
const START = 135; // degrees, clockwise from +x
const SWEEP = 270;
const R_OUT = 78;
const SIZE = 180;

/** Stream quality as a tick gauge. Ticks re-light with a stagger when fps moves. */
export function GaugeCard({ fps }: { fps: number }) {
  const lit = Math.round((Math.min(60, fps) / 60) * TICKS);
  const c = SIZE / 2;
  return (
    <Card index={4} className={styles.card}>
      <svg className={styles.gauge} viewBox={`0 0 ${SIZE} ${SIZE}`} aria-hidden>
        {Array.from({ length: TICKS }, (_, i) => {
          const a = ((START + (SWEEP * i) / (TICKS - 1)) * Math.PI) / 180;
          const long = i % 5 === 0;
          const r1 = R_OUT - (long ? 11 : 7);
          const on = i < lit;
          const style = { '--d': `${i * 12}ms` } as CSSProperties;
          return (
            <line
              key={i}
              x1={c + Math.cos(a) * r1}
              y1={c + Math.sin(a) * r1}
              x2={c + Math.cos(a) * R_OUT}
              y2={c + Math.sin(a) * R_OUT}
              className={on ? styles.on : styles.off}
              style={style}
            />
          );
        })}
      </svg>
      <div className={styles.readout}>
        <span className={styles.label}>Stream quality</span>
        <DotMatrixNumber value={fps} pad={2} dot={6} label={`${fps} frames per second`} />
        <span className={styles.unit}>fps</span>
      </div>
    </Card>
  );
}
