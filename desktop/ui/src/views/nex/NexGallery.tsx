import { useState } from 'react';
import { DotMatrixNumber } from '../../components/dot/DotMatrixNumber';
import { NexPixel } from '../../components/nex/NexPixel';
import { NEX_STATES } from '../../components/nex/faces';
import styles from './NexGallery.module.css';

/** Reference sheet: every Nex state at 16, 48 and 200px, plus the dot numerals. */
export default function NexGallery() {
  const [n, setN] = useState(42);
  return (
    <div className={styles.page}>
      <h1 className={styles.title}>NEX · PIXEL</h1>
      <div className={styles.grid}>
        {NEX_STATES.map((s) => (
          <figure key={s} className={styles.cell}>
            <NexPixel state={s} size={200} amplitude={0.7} />
            <span className={styles.small}>
              <NexPixel state={s} size={48} amplitude={0.7} />
              <NexPixel state={s} size={16} amplitude={0.7} />
            </span>
            <figcaption>{s}</figcaption>
          </figure>
        ))}
      </div>
      <button className={styles.counter} onClick={() => setN((v) => (v + 17) % 1000)}>
        <DotMatrixNumber value={n} pad={3} dot={10} />
        <span>click to flip</span>
      </button>
    </div>
  );
}
