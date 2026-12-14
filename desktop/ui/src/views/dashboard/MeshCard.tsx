import { useMotionValue, type MotionValue } from 'motion/react';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Card } from '../../components/ui/Card';
import { Chip } from '../../components/ui/Chip';
import type { Device, DeviceId, Route } from '../../lib/bridge';
import { MeshLink } from './MeshLink';
import { MeshNode, NODE_H, NODE_W } from './MeshNode';
import styles from './MeshCard.module.css';

const LAYOUT: Record<DeviceId, [number, number]> = {
  mac: [0.22, 0.26],
  hp: [0.76, 0.26],
  phone: [0.22, 0.76],
  tv: [0.76, 0.76],
};

const LINKS: [DeviceId, DeviceId][] = [
  ['mac', 'hp'],
  ['mac', 'tv'],
  ['hp', 'tv'],
  ['phone', 'tv'],
];

type Pos = Record<DeviceId, { x: MotionValue<number>; y: MotionValue<number> }>;

function usePositions(): Pos {
  // Hooks in a fixed order, one pair per device.
  const mx = useMotionValue(0), my = useMotionValue(0);
  const hx = useMotionValue(0), hy = useMotionValue(0);
  const px = useMotionValue(0), py = useMotionValue(0);
  const tx = useMotionValue(0), ty = useMotionValue(0);
  return useMemo(
    () => ({ mac: { x: mx, y: my }, hp: { x: hx, y: hy }, phone: { x: px, y: py }, tv: { x: tx, y: ty } }),
    [mx, my, hx, hy, px, py, tx, ty],
  );
}

const KIND_LABEL: Record<Route['kind'], string> = { extend: 'Extend', cast: 'Cast', control: 'Control', file: 'File' };

export function MeshCard({ devices, routes }: { devices: Device[]; routes: Route[] }) {
  const areaRef = useRef<HTMLDivElement>(null);
  const pos = usePositions();
  const [ready, setReady] = useState(false);

  // Place nodes from the layout fractions once the canvas has a size.
  useLayoutEffect(() => {
    const el = areaRef.current;
    if (!el) return;
    const place = () => {
      const width = el.clientWidth;
      const height = el.clientHeight;
      (Object.keys(LAYOUT) as DeviceId[]).forEach((id) => {
        const [fx, fy] = LAYOUT[id];
        pos[id].x.set(Math.round(fx * width - NODE_W / 2));
        pos[id].y.set(Math.round(fy * height - NODE_H / 2));
      });
      setReady(true);
    };
    place();
    const ro = new ResizeObserver(place);
    ro.observe(el);
    return () => ro.disconnect();
  }, [pos]);

  const byId = (id: DeviceId) => devices.find((d) => d.id === id);
  const activeFor = (a: DeviceId, b: DeviceId) =>
    routes.some((r) => r.active && ((r.from === a && r.to === b) || (r.from === b && r.to === a)));
  const headline = routes.find((r) => r.active && r.kind === 'extend');

  return (
    <Card index={1} className={styles.card}>
      <header className={styles.head}>
        <h2>Mesh</h2>
        {headline && (
          <Chip tone="ghost" dot>
            {byId(headline.from)?.short} → {byId(headline.to)?.short} · {KIND_LABEL[headline.kind]} · {headline.fps ?? 60}fps
          </Chip>
        )}
      </header>
      <div ref={areaRef} className={styles.area} data-ready={ready}>
        <svg className={styles.links} aria-hidden>
          <defs>
            <radialGradient id="pulse-glow">
              <stop offset="0%" stopColor="#bfe0ff" stopOpacity="1" />
              <stop offset="35%" stopColor="#2f8cff" stopOpacity="0.55" />
              <stop offset="100%" stopColor="#2f8cff" stopOpacity="0" />
            </radialGradient>
          </defs>
          {LINKS.map(([a, b]) => (
            <MeshLink key={`${a}-${b}`} from={pos[a]} to={pos[b]} active={activeFor(a, b)} />
          ))}
        </svg>
        {devices.map((d) => (
          <MeshNode key={d.id} device={d} x={pos[d.id].x} y={pos[d.id].y} bounds={areaRef} />
        ))}
      </div>
    </Card>
  );
}
