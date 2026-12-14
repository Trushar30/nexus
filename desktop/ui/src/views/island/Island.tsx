import { AnimatePresence, motion } from 'motion/react';
import { useRef, useState } from 'react';
import type { PhoneNotification, Transfer } from '../../lib/bridge';
import { IslandContent } from './IslandContent';
import type { IslandState } from './islandTypes';
import styles from './Island.module.css';

const morph = { type: 'spring', stiffness: 380, damping: 30 } as const;

const RADIUS: Record<IslandState, number> = {
  idle: 12,
  notification: 24,
  reply: 26,
  file: 24,
  extending: 24,
  expanded: 30,
};

interface IslandProps {
  state: IslandState;
  onState: (s: IslandState) => void;
  notification: PhoneNotification;
  fps: number;
  devicesLive: number;
  transfer?: Transfer | null;
}

/** The notch island: one black shape that morphs between states with a shared-layout spring. */
export function Island({ state, onState, notification, fps, devicesLive, transfer }: IslandProps) {
  const [hovered, setHovered] = useState(false);
  const leaveTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const shown: IslandState = state === 'idle' && hovered ? 'expanded' : state;
  const r = RADIUS[shown];

  const enter = () => {
    clearTimeout(leaveTimer.current);
    setHovered(true);
  };
  const leave = () => {
    leaveTimer.current = setTimeout(() => setHovered(false), 220);
  };

  return (
    <motion.div
      layout
      className={styles.island}
      data-state={shown}
      style={{ borderBottomLeftRadius: r, borderBottomRightRadius: r }}
      transition={morph}
      onMouseEnter={enter}
      onMouseLeave={leave}
    >
      <motion.span layout="position" className={styles.camera} transition={morph} aria-hidden />
      <AnimatePresence mode="popLayout" initial={false}>
        <motion.div
          key={shown}
          layout
          className={styles.content}
          initial={{ opacity: 0, scale: 0.9, y: -6 }}
          animate={{ opacity: 1, scale: 1, y: 0, transition: { ...morph, delay: 0.05 } }}
          exit={{ opacity: 0, scale: 0.94, transition: { duration: 0.12 } }}
          transition={morph}
        >
          <IslandContent
            state={shown}
            onState={(s) => {
              setHovered(false);
              onState(s);
            }}
            notification={notification}
            fps={fps}
            devicesLive={devicesLive}
            transfer={transfer}
          />
        </motion.div>
      </AnimatePresence>
    </motion.div>
  );
}
