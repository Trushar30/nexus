import { motion } from 'motion/react';
import type { CSSProperties } from 'react';
import { Icon, type IconName } from '../../components/ui/Icon';
import styles from './QuickPanel.module.css';

export interface TileProps {
  label: string;
  icon: IconName;
  accent: string;
  ink: string;
  on: boolean;
  onToggle: () => void;
}

/** Toggle tile: the accent fill fades in and the icon springs on each change. */
export function Tile({ label, icon, accent, ink, on, onToggle }: TileProps) {
  const style = { '--accent': accent, '--ink': ink } as CSSProperties;
  return (
    <motion.button
      className={styles.tileWrap}
      style={style}
      data-on={on}
      aria-pressed={on}
      onClick={onToggle}
      whileHover="hover"
      whileTap="tap"
    >
      <motion.span
        className={styles.tile}
        variants={{ hover: { y: -2 }, tap: { scale: 0.92 } }}
        transition={{ type: 'spring', stiffness: 400, damping: 30 }}
      >
        <motion.span className={styles.tileFill} initial={false} animate={{ opacity: on ? 1 : 0, scale: on ? 1 : 0.85 }} />
        <motion.span
          key={String(on)}
          className={styles.tileIcon}
          initial={{ scale: 0.55, rotate: on ? -12 : 12 }}
          animate={{ scale: 1, rotate: 0 }}
          transition={{ type: 'spring', stiffness: 520, damping: 13 }}
        >
          <Icon name={icon} size={26} strokeWidth={1.7} />
        </motion.span>
      </motion.span>
      <span className={styles.tileLabel}>{label}</span>
    </motion.button>
  );
}
