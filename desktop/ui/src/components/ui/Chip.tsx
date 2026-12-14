import type { ReactNode } from 'react';
import styles from './Chip.module.css';

export type ChipTone = 'live' | 'healthy' | 'idle' | 'orange' | 'ghost';

export function Chip({ tone = 'ghost', dot, children }: { tone?: ChipTone; dot?: boolean; children: ReactNode }) {
  return (
    <span className={styles.chip} data-tone={tone}>
      {dot && <span className={styles.dot} />}
      {children}
    </span>
  );
}
