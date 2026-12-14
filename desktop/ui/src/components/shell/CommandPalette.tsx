import { AnimatePresence, motion } from 'motion/react';
import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { COMMANDS, runCommand, type Command } from '../../lib/actions';
import { fuzzyScore } from '../../lib/fuzzy';
import { spring } from '../../lib/motion';
import { isTauri } from '../../lib/bridge';
import { paletteStore } from '../../lib/ui';
import { Icon } from '../ui/Icon';
import styles from './CommandPalette.module.css';

function Highlight({ text, hits }: { text: string; hits: number[] }) {
  const set = new Set(hits);
  return (
    <>
      {text.split('').map((ch, i) => (set.has(i) ? <mark key={i}>{ch}</mark> : ch))}
    </>
  );
}

function useResults(query: string) {
  return useMemo(() => {
    return COMMANDS.map((c) => {
      const onLabel = fuzzyScore(query, c.label);
      const onKeys = onLabel ? null : fuzzyScore(query, c.keywords);
      const match = onLabel ?? (onKeys ? { score: onKeys.score - 4, hits: [] } : null);
      return match ? { c, ...match } : null;
    })
      .filter((r): r is { c: Command; score: number; hits: number[] } => r !== null)
      .sort((a, b) => b.score - a.score);
  }, [query]);
}

interface TauriEvents {
  event: { listen<T>(event: string, cb: (e: { payload: T }) => void): Promise<() => void> };
}

/** Global ⌘K / Ctrl+K launcher. */
export function CommandPalette() {
  const open = paletteStore.use((s) => s);

  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        paletteStore.set((o) => !o);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // Desktop app: the global shortcut (Cmd+K on macOS, Ctrl+Space on Windows) arrives from
  // Rust as `nexus://palette` ("open" | "toggle"), or as ?palette=1 on a fresh window.
  useEffect(() => {
    if (!isTauri) return;
    if (new URLSearchParams(window.location.search).has('palette')) paletteStore.set(true);
    const t = (window as unknown as { __TAURI__?: TauriEvents }).__TAURI__;
    if (!t) return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void t.event
      .listen<string>('nexus://palette', (e) => paletteStore.set((o) => (e.payload === 'open' ? true : !o)))
      .then((fn) => (cancelled ? fn() : (off = fn)));
    return () => {
      cancelled = true;
      off?.();
    };
  }, []);

  return (
    <AnimatePresence>
      {open && <Palette onClose={() => paletteStore.set(false)} />}
    </AnimatePresence>
  );
}

function Palette({ onClose }: { onClose: () => void }) {
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const results = useResults(query);
  const inputRef = useRef<HTMLInputElement>(null);
  const current = Math.min(active, Math.max(0, results.length - 1));

  useEffect(() => inputRef.current?.focus(), []);

  const run = (c: Command | undefined) => {
    if (!c) return;
    onClose();
    void runCommand(c.id);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setActive((current + 1) % Math.max(1, results.length));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setActive((current - 1 + results.length) % Math.max(1, results.length));
    } else if (e.key === 'Enter') {
      run(results[current]?.c);
    } else if (e.key === 'Escape') {
      onClose();
    }
  };

  return (
    <motion.div
      className={styles.backdrop}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.18 }}
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <motion.div
        className={styles.panel}
        role="dialog"
        aria-modal
        aria-label="Command palette"
        initial={{ opacity: 0, scale: 0.96, y: -12 }}
        animate={{ opacity: 1, scale: 1, y: 0 }}
        exit={{ opacity: 0, scale: 0.97, y: -6, transition: { duration: 0.14 } }}
        transition={spring.snappy}
      >
        <div className={styles.field}>
          <Icon name="search" size={18} />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActive(0);
            }}
            onKeyDown={onKeyDown}
            placeholder="Search actions…"
            aria-controls="palette-list"
            aria-activedescendant={results[current] ? `cmd-${results[current].c.id}` : undefined}
          />
          <kbd>esc</kbd>
        </div>
        <ul className={styles.list} id="palette-list" role="listbox">
          {results.map(({ c, hits }, i) => (
            <li
              key={c.id}
              id={`cmd-${c.id}`}
              role="option"
              aria-selected={i === current}
              className={styles.item}
              onMouseMove={() => i !== current && setActive(i)}
              onClick={() => run(c)}
            >
              {i === current && (
                <motion.span layoutId="palette-active" className={styles.activeBg} transition={spring.snappy} />
              )}
              <span className={styles.icon}>
                <Icon name={c.icon} size={16} />
              </span>
              <span className={styles.label}>
                <Highlight text={c.label} hits={hits} />
              </span>
              <span className={styles.hint}>{c.hint}</span>
              <Icon name="arrowRight" size={14} className={styles.go} />
            </li>
          ))}
          {results.length === 0 && <li className={styles.empty}>No actions match “{query}”. Ask Nex instead.</li>}
        </ul>
        <footer className={styles.footer}>
          <span><kbd>↑</kbd><kbd>↓</kbd> navigate</span>
          <span><kbd>↵</kbd> run</span>
          <span><kbd>⌘K</kbd> toggle</span>
        </footer>
      </motion.div>
    </motion.div>
  );
}
