import { AnimatePresence, motion, type MotionValue } from 'motion/react';
import { useState, type RefObject } from 'react';
import { Chip, type ChipTone } from '../../components/ui/Chip';
import type { Device } from '../../lib/bridge';
import { spring } from '../../lib/motion';
import styles from './MeshCard.module.css';

export const NODE_W = 128;
export const NODE_H = 52;

const TONE: Record<Device['status'], ChipTone> = {
  live: 'live',
  streaming: 'healthy',
  idle: 'idle',
  ready: 'idle',
  offline: 'idle',
};

const LABEL: Record<Device['status'], string> = {
  live: 'Live',
  streaming: 'Streaming',
  idle: 'Idle',
  ready: 'Ready',
  offline: 'Offline',
};

interface Props {
  device: Device;
  x: MotionValue<number>;
  y: MotionValue<number>;
  bounds: RefObject<HTMLDivElement | null>;
}

/** Draggable device node with a spring settle and a hover tooltip. */
export function MeshNode({ device, x, y, bounds }: Props) {
  const [hover, setHover] = useState(false);
  const [dragging, setDragging] = useState(false);
  const name = device.role === 'master' ? `${device.name} · Master` : device.name;

  return (
    <motion.div
      className={styles.node}
      style={{ x, y, width: NODE_W, height: NODE_H }}
      drag
      dragConstraints={bounds}
      dragElastic={0.18}
      dragTransition={{ bounceStiffness: 400, bounceDamping: 30, power: 0.2, timeConstant: 180 }}
      whileHover={{ scale: 1.03 }}
      whileDrag={{ scale: 1.07, zIndex: 5 }}
      transition={spring.snappy}
      onHoverStart={() => setHover(true)}
      onHoverEnd={() => setHover(false)}
      onDragStart={() => setDragging(true)}
      onDragEnd={() => setDragging(false)}
      tabIndex={0}
      onFocus={() => setHover(true)}
      onBlur={() => setHover(false)}
      aria-label={`${name}, ${LABEL[device.status]}, ${device.latencyMs} ms`}
    >
      <span className={styles.nodeName}>{name}</span>
      <Chip tone={TONE[device.status]}>{LABEL[device.status]}</Chip>
      <AnimatePresence>
        {hover && !dragging && (
          <motion.div
            className={styles.tip}
            initial={{ opacity: 0, y: 6, scale: 0.96 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 4, scale: 0.98, transition: { duration: 0.12 } }}
            transition={spring.snappy}
          >
            <span>
              <b>{device.latencyMs}</b> ms
            </span>
            <span className={styles.tipSep} />
            <span>{device.battery === null ? 'Mains' : <><b>{device.battery}</b>% battery</>}</span>
          </motion.div>
        )}
      </AnimatePresence>
    </motion.div>
  );
}
