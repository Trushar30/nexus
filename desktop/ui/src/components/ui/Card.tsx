import { motion, type HTMLMotionProps } from 'motion/react';
import styles from './Card.module.css';

const rise = {
  hidden: { opacity: 0, y: 28, rotateX: 9, scale: 0.98 },
  show: (i: number) => ({
    opacity: 1,
    y: 0,
    rotateX: 0,
    scale: 1,
    transition: { type: 'spring' as const, stiffness: 170, damping: 26, delay: 0.08 + i * 0.07 },
  }),
};

type CardProps = HTMLMotionProps<'section'> & { index?: number; tone?: 'default' | 'orange' };

/** Bento card: rises in with a slight 3D tilt on first load, lifts on hover. */
export function Card({ index = 0, tone = 'default', className, children, ...rest }: CardProps) {
  return (
    <motion.section
      className={[styles.card, tone === 'orange' && styles.orange, className].filter(Boolean).join(' ')}
      variants={rise}
      custom={index}
      initial="hidden"
      animate="show"
      whileHover={{ y: -3, transition: { type: 'spring', stiffness: 400, damping: 30 } }}
      {...rest}
    >
      {children}
    </motion.section>
  );
}
