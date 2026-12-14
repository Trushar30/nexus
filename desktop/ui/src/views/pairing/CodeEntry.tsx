import { motion, useAnimationControls } from 'motion/react';
import { useEffect, useRef, useState } from 'react';
import { DotMatrixNumber } from '../../components/dot/DotMatrixNumber';
import { spring } from '../../lib/motion';
import styles from './Pairing.module.css';

interface Props {
  /** Called with the 6 digits once complete. Reject to show the error shake. */
  onSubmit: (code: string) => Promise<void>;
  busy: boolean;
  error: string | null;
}

/** Six dot-matrix cells over one hidden numeric input (paste, mobile keypads and IME work). */
export function CodeEntry({ onSubmit, busy, error }: Props) {
  const [code, setCode] = useState('');
  const input = useRef<HTMLInputElement>(null);
  const shake = useAnimationControls();
  const submitted = useRef('');

  useEffect(() => input.current?.focus(), []);

  useEffect(() => {
    if (!error) return;
    void shake.start({ x: [0, -10, 9, -6, 4, 0], transition: { duration: 0.42 } });
    setCode('');
    submitted.current = '';
    input.current?.focus();
  }, [error, shake]);

  const change = (v: string) => {
    const digits = v.replace(/\D/g, '').slice(0, 6);
    setCode(digits);
    if (digits.length === 6 && submitted.current !== digits) {
      submitted.current = digits;
      void onSubmit(digits).catch(() => {});
    }
  };

  return (
    <motion.label className={styles.entry} animate={shake} data-error={!!error} data-busy={busy}>
      <input
        ref={input}
        className={styles.hiddenInput}
        value={code}
        onChange={(e) => change(e.target.value)}
        inputMode="numeric"
        autoComplete="one-time-code"
        maxLength={6}
        disabled={busy}
        aria-label="6-digit pairing code"
      />
      {Array.from({ length: 6 }, (_, i) => {
        const ch = code[i];
        const caret = i === code.length && !busy;
        return (
          <motion.span
            key={i}
            className={styles.cell}
            data-filled={ch !== undefined}
            data-caret={caret}
            animate={{ y: ch !== undefined ? 0 : 2, scale: caret ? 1.04 : 1 }}
            transition={spring.snappy}
          >
            <DotMatrixNumber value={ch ?? ' '} dot={5} label={ch ?? 'empty'} />
            {caret && <motion.i layoutId="code-caret" className={styles.caret} transition={spring.snappy} />}
          </motion.span>
        );
      })}
    </motion.label>
  );
}
