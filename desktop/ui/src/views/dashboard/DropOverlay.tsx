import { AnimatePresence, motion, useMotionValue, useSpring, type MotionValue } from 'motion/react';
import { useEffect, useRef, useState } from 'react';
import { Icon, type IconName } from '../../components/ui/Icon';
import { sendFiles } from '../../lib/actions';
import { getBridge, isTauri, type Device, type DeviceId } from '../../lib/bridge';
import { listenTauri, type TauriDragPayload } from '../../lib/desktop';
import { spring } from '../../lib/motion';
import { toast } from '../../lib/ui';
import styles from './DropOverlay.module.css';

const MAGNET_RADIUS = 200;
const PULL = 0.32;
const ICON: Record<Device['kind'], IconName> = { laptop: 'laptop', phone: 'phone', tv: 'tv' };

const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes('Files');

interface TargetProps {
  device: Device;
  px: MotionValue<number>;
  py: MotionValue<number>;
  snapped: boolean;
  register: (id: DeviceId, el: HTMLElement | null) => void;
}

/** A drop target that leans toward the pointer and snaps when it is close. */
function Target({ device, px, py, snapped, register }: TargetProps) {
  const ref = useRef<HTMLDivElement>(null);
  const rawX = useMotionValue(0);
  const rawY = useMotionValue(0);
  const x = useSpring(rawX, spring.snappy);
  const y = useSpring(rawY, spring.snappy);

  useEffect(() => {
    register(device.id, ref.current);
    const update = () => {
      const el = ref.current;
      if (!el) return;
      const r = el.getBoundingClientRect();
      // Use the un-pulled centre so the magnet does not feed back on itself.
      const cx = r.left + r.width / 2 - x.get();
      const cy = r.top + r.height / 2 - y.get();
      const dx = px.get() - cx;
      const dy = py.get() - cy;
      const pull = Math.max(0, 1 - Math.hypot(dx, dy) / MAGNET_RADIUS);
      rawX.set(dx * PULL * pull);
      rawY.set(dy * PULL * pull);
    };
    const offX = px.on('change', update);
    const offY = py.on('change', update);
    return () => {
      offX();
      offY();
      register(device.id, null);
    };
  }, [device.id, px, py, rawX, rawY, x, y, register]);

  return (
    <motion.div
      ref={ref}
      className={styles.target}
      data-snapped={snapped}
      style={{ x, y }}
      animate={{ scale: snapped ? 1.08 : 1 }}
      transition={spring.snappy}
    >
      <motion.span className={styles.icon} animate={{ y: snapped ? -3 : 0 }} transition={spring.snappy}>
        <Icon name={ICON[device.kind]} size={30} />
      </motion.span>
      <span className={styles.name}>{device.name}</span>
      <span className={styles.meta}>{device.status === 'offline' ? 'Offline' : `${device.latencyMs} ms away`}</span>
      <span className={styles.ring} />
    </motion.div>
  );
}

/** Full-window file drop: shows a target per device; the nearest within reach snaps. */
export function DropOverlay({ devices, self }: { devices: Device[]; self: DeviceId }) {
  const [open, setOpen] = useState(false);
  const [snapped, setSnapped] = useState<DeviceId | null>(null);
  const px = useMotionValue(-9999);
  const py = useMotionValue(-9999);
  const els = useRef(new Map<DeviceId, HTMLElement>());
  const depth = useRef(0);
  const snappedRef = useRef<DeviceId | null>(null);
  const targets = devices.filter((d) => d.id !== self);
  const targetsRef = useRef(targets);
  targetsRef.current = targets;

  const register = useRef((id: DeviceId, el: HTMLElement | null) => {
    if (el) els.current.set(id, el);
    else els.current.delete(id);
  }).current;

  useEffect(() => {
    const nearest = (x: number, y: number) => {
      let best: DeviceId | null = null;
      let bestD = MAGNET_RADIUS * 0.75;
      els.current.forEach((el, id) => {
        const r = el.getBoundingClientRect();
        const d = Math.hypot(x - (r.left + r.width / 2), y - (r.top + r.height / 2));
        if (d < bestD) {
          bestD = d;
          best = id;
        }
      });
      return best;
    };
    const close = () => {
      depth.current = 0;
      setOpen(false);
      setSnapped(null);
      snappedRef.current = null;
    };
    const onEnter = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth.current += 1;
      setOpen(true);
    };
    const onOver = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
      px.set(e.clientX);
      py.set(e.clientY);
      const n = nearest(e.clientX, e.clientY);
      if (n !== snappedRef.current) {
        snappedRef.current = n;
        setSnapped(n);
      }
    };
    const onLeave = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      depth.current = Math.max(0, depth.current - 1);
      if (depth.current === 0) close();
    };
    const onDrop = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      const to = snappedRef.current;
      const files = Array.from(e.dataTransfer?.files ?? []).map((f) => ({ name: f.name, size: f.size }));
      const device = targetsRef.current.find((d) => d.id === to);
      close();
      if (device) void sendFiles(device.id, files, device.name);
      else toast({ title: 'Drop onto a device to send' });
    };
    // Desktop: the OS drop goes to Tauri (which knows the real paths), not to the DOM.
    if (isTauri) {
      const at = (p: TauriDragPayload) => {
        const x = p.position.x / window.devicePixelRatio;
        const y = p.position.y / window.devicePixelRatio;
        px.set(x);
        py.set(y);
        const n = nearest(x, y);
        if (n !== snappedRef.current) {
          snappedRef.current = n;
          setSnapped(n);
        }
      };
      const offs = [
        listenTauri<TauriDragPayload>('tauri://drag-enter', (p) => {
          setOpen(true);
          at(p);
        }),
        listenTauri<TauriDragPayload>('tauri://drag-over', at),
        listenTauri('tauri://drag-leave', close),
        listenTauri<TauriDragPayload>('tauri://drag-drop', (p) => {
          at(p);
          const to = snappedRef.current;
          const device = targetsRef.current.find((d) => d.id === to);
          close();
          if (!device) return toast({ title: 'Drop onto a device to send' });
          void getBridge()
            .then((b) => b.statPaths(p.paths ?? []))
            .then((files) => sendFiles(device.id, files, device.name));
        }),
      ];
      return () => offs.forEach((off) => off());
    }
    window.addEventListener('dragenter', onEnter);
    window.addEventListener('dragover', onOver);
    window.addEventListener('dragleave', onLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragenter', onEnter);
      window.removeEventListener('dragover', onOver);
      window.removeEventListener('dragleave', onLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, [px, py]);

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          className={styles.overlay}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.2 }}
        >
          <motion.p
            className={styles.hint}
            initial={{ y: 10, opacity: 0 }}
            animate={{ y: 0, opacity: 1 }}
            transition={spring.gentle}
          >
            {snapped ? `Release to send to ${targets.find((d) => d.id === snapped)?.name}` : 'Drop on a device to send'}
          </motion.p>
          <motion.div
            className={styles.row}
            initial="hidden"
            animate="show"
            variants={{ show: { transition: { staggerChildren: 0.05 } } }}
          >
            {targets.map((d) => (
              <motion.div
                key={d.id}
                variants={{ hidden: { opacity: 0, y: 30, scale: 0.9 }, show: { opacity: 1, y: 0, scale: 1 } }}
                transition={spring.snappy}
              >
                <Target device={d} px={px} py={py} snapped={snapped === d.id} register={register} />
              </motion.div>
            ))}
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
