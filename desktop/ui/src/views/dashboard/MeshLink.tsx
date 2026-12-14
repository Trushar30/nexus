import { animate, motion, useMotionValue, useReducedMotion, useTransform, type MotionValue } from 'motion/react';
import { useEffect } from 'react';
import { NODE_H, NODE_W } from './MeshNode';

interface XY {
  x: MotionValue<number>;
  y: MotionValue<number>;
}

const toCx = (v: number) => v + NODE_W / 2;
const toCy = (v: number) => v + NODE_H / 2;

function Pulse({ a, b, delay }: { a: [MotionValue<number>, MotionValue<number>]; b: [MotionValue<number>, MotionValue<number>]; delay: number }) {
  const t = useMotionValue(0.5);
  const reduced = useReducedMotion();
  useEffect(() => {
    if (reduced) return;
    const c = animate(t, [0, 1], { duration: 1.8, ease: 'linear', repeat: Infinity, delay });
    return () => c.stop();
  }, [t, delay, reduced]);
  const x = useTransform([a[0], b[0], t], ([x1, x2, p]: number[]) => (x1 ?? 0) + ((x2 ?? 0) - (x1 ?? 0)) * (p ?? 0));
  const y = useTransform([a[1], b[1], t], ([y1, y2, p]: number[]) => (y1 ?? 0) + ((y2 ?? 0) - (y1 ?? 0)) * (p ?? 0));
  const opacity = useTransform(t, (p) => Math.sin(Math.PI * p));
  return (
    <motion.g style={{ x, y, opacity }}>
      <circle r={12} fill="url(#pulse-glow)" />
      <circle r={2.2} fill="#e6f2ff" />
    </motion.g>
  );
}

/** A link between two draggable nodes. Light pulses travel along it only while a route is active. */
export function MeshLink({ from, to, active }: { from: XY; to: XY; active: boolean }) {
  const x1 = useTransform(from.x, toCx);
  const y1 = useTransform(from.y, toCy);
  const x2 = useTransform(to.x, toCx);
  const y2 = useTransform(to.y, toCy);
  return (
    <g>
      <motion.line
        x1={x1}
        y1={y1}
        x2={x2}
        y2={y2}
        stroke="#ffffff"
        strokeWidth={1.2}
        initial={false}
        animate={{ opacity: active ? 0.55 : 0.24 }}
      />
      {active && (
        <>
          <Pulse a={[x1, y1]} b={[x2, y2]} delay={0} />
          <Pulse a={[x1, y1]} b={[x2, y2]} delay={0.9} />
        </>
      )}
    </g>
  );
}
