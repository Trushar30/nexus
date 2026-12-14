import type { Transition } from 'motion/react';

export const ease = [0.2, 0.8, 0.2, 1] as const;

export const spring = {
  snappy: { type: 'spring', stiffness: 400, damping: 30 },
  gentle: { type: 'spring', stiffness: 170, damping: 26 },
} as const satisfies Record<string, Transition>;

export const fade: Transition = { duration: 0.28, ease };
