import { AnimatePresence, motion } from 'motion/react';
import { useBridgeEvent } from '../../lib/hooks';
import { spring } from '../../lib/motion';
import { showTransferToast } from '../../lib/transfers';
import { dismissToast, toastStore } from '../../lib/ui';
import { Icon } from '../ui/Icon';
import { NexPixel } from '../nex/NexPixel';
import styles from './Toaster.module.css';

/** `transfers`: track file transfers as toasts (off in the island / toast windows, which
 * show transfers themselves). */
export function Toaster({ transfers = true }: { transfers?: boolean }) {
  const toasts = toastStore.use((s) => s);

  // Each file transfer is one toast updated in place from real byte counts.
  useBridgeEvent('transfer', (t) => {
    if (transfers) showTransferToast(t);
  });

  return (
    <div className={styles.stack} aria-live="polite">
      <AnimatePresence initial={false}>
        {toasts.map((t) => (
          <motion.div
            key={t.id}
            layout
            className={styles.toast}
            data-tone={t.tone}
            initial={{ opacity: 0, y: 24, scale: 0.94 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 12, scale: 0.96, transition: { duration: 0.18 } }}
            transition={spring.snappy}
          >
            <span className={styles.badge}>
              {t.tone === 'nex' ? (
                <NexPixel size={22} state="happy" />
              ) : (
                <Icon name={t.tone === 'success' ? 'check' : t.progress !== undefined || t.actions ? 'file' : 'sparkle'} size={14} />
              )}
            </span>
            <span className={styles.text}>
              <strong>{t.title}</strong>
              {t.body && <span>{t.body}</span>}
              {t.progress !== undefined && (
                <span className={styles.track}>
                  <motion.span
                    className={styles.fill}
                    initial={false}
                    animate={{ scaleX: t.progress }}
                    transition={spring.gentle}
                  />
                </span>
              )}
              {t.actions && (
                <span className={styles.actions}>
                  {t.actions.map((a) => (
                    <motion.button
                      key={a.label}
                      className={styles.action}
                      data-primary={a.primary ?? false}
                      onClick={a.onClick}
                      whileTap={{ scale: 0.92 }}
                    >
                      {a.label}
                    </motion.button>
                  ))}
                </span>
              )}
            </span>
            <button className={styles.close} onClick={() => dismissToast(t.id)} aria-label="Dismiss">
              <Icon name="x" size={14} />
            </button>
          </motion.div>
        ))}
      </AnimatePresence>
    </div>
  );
}
