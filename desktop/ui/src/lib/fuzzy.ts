/**
 * Subsequence fuzzy match. Rewards consecutive runs and word starts.
 * Returns null when `query` is not a subsequence of `text`.
 */
export function fuzzyScore(query: string, text: string): { score: number; hits: number[] } | null {
  const q = query.trim().toLowerCase();
  if (!q) return { score: 0, hits: [] };
  const t = text.toLowerCase();
  const hits: number[] = [];
  let score = 0;
  let run = 0;
  let ti = 0;
  for (const ch of q) {
    if (ch === ' ') continue;
    const found = t.indexOf(ch, ti);
    if (found === -1) return null;
    const wordStart = found === 0 || t[found - 1] === ' ';
    run = hits.length > 0 && found === (hits.at(-1) ?? -2) + 1 ? run + 1 : 0;
    score += 1 + run * 2 + (wordStart ? 3 : 0) - Math.min(found - ti, 5) * 0.2;
    hits.push(found);
    ti = found + 1;
  }
  return { score: score - t.length * 0.01, hits };
}
