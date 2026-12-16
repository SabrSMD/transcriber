import type { Utterance } from "../types";

function normalize(v: number[]): number[] {
  const n = Math.sqrt(v.reduce((s, x) => s + x * x, 0)) || 1;
  return v.map((x) => x / n);
}

function dot(a: number[], b: number[]): number {
  let s = 0;
  const len = Math.min(a.length, b.length);
  for (let i = 0; i < len; i++) s += a[i] * b[i];
  return s;
}

function meanVector(vectors: number[][]): number[] {
  const sum = new Array<number>(vectors[0].length).fill(0);
  for (const v of vectors) for (let i = 0; i < sum.length; i++) sum[i] += v[i];
  return normalize(sum);
}

export function relabelFromCorrections(
  utterances: Utterance[]
): { next: Utterance[]; changed: number } | null {
  if (!utterances.some((u) => u.locked && u.emb?.length)) return null;

  const speakers = Array.from(new Set(utterances.map((u) => u.speaker)));
  let labels = utterances.map((u) => u.speaker);

  for (let round = 0; round < 3; round++) {
    const centroids = new Map<string, number[]>();
    for (const speaker of speakers) {
      const mine = utterances.filter((u, i) => labels[i] === speaker && u.emb?.length);
      const corrected = mine.filter((u) => u.locked);
      const pool = corrected.length > 0 ? corrected : mine;
      if (pool.length > 0) centroids.set(speaker, meanVector(pool.map((u) => u.emb as number[])));
    }
    labels = utterances.map((u, i) => {
      if (u.locked || !u.emb?.length) return labels[i];
      let best = labels[i];
      let bestScore = -Infinity;
      for (const [speaker, centroid] of centroids) {
        const score = dot(u.emb, centroid);
        if (score > bestScore) {
          bestScore = score;
          best = speaker;
        }
      }
      return best;
    });
  }

  let changed = 0;
  const next = utterances.map((u, i) => {
    if (labels[i] === u.speaker) return u;
    changed++;
    return { ...u, speaker: labels[i] };
  });
  return { next, changed };
}
