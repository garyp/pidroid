export interface CompactionRegistration {
  customType: string;
  keyFn: (details: unknown) => string;
}

interface EntryLike {
  customType?: string;
  display?: boolean;
  details?: unknown;
}

export function compactHistory(
  history: unknown[],
  registrations: CompactionRegistration[],
): unknown[] {
  if (registrations.length === 0) return history;

  const drop = new Set<number>();

  for (const { customType, keyFn } of registrations) {
    const hiddenByKey = new Map<string, number[]>();
    for (let i = 0; i < history.length; i++) {
      const e = history[i] as EntryLike;
      if (e?.customType !== customType || e.display !== false) continue;
      if (e.details === undefined || e.details === null) continue;
      let key: string;
      try {
        key = keyFn(e.details);
      } catch {
        continue;
      }
      const bucket = hiddenByKey.get(key) ?? [];
      bucket.push(i);
      hiddenByKey.set(key, bucket);
    }
    for (const indices of hiddenByKey.values()) {
      for (let j = 0; j < indices.length - 1; j++) {
        drop.add(indices[j]);
      }
    }
  }

  return history.filter((_, i) => !drop.has(i));
}
