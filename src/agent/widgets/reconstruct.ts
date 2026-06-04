interface CustomLike {
  customType?: string;
  display?: boolean;
  details?: unknown;
}

function isCustomEntry(entry: unknown, customType: string): entry is CustomLike {
  if (!entry || typeof entry !== "object") return false;
  const e = entry as Record<string, unknown>;
  const matchesType = e.customType === customType;
  return matchesType && ("role" in e || "type" in e || true); // role/type variants accepted
}

export function reconstructFromHistory<T>(
  history: unknown[],
  customType: string,
  keyFn: (details: T) => string,
): Map<string, T> {
  const firstVisible = new Map<string, T>();
  const latestHidden = new Map<string, T>();

  for (const raw of history) {
    if (!isCustomEntry(raw, customType)) continue;
    if (raw.details === undefined || raw.details === null) continue;
    const details = raw.details as T;
    let key: string;
    try {
      key = keyFn(details);
    } catch {
      continue; // malformed details — skip
    }
    if (raw.display === false) {
      latestHidden.set(key, details); // later entries overwrite earlier ones
    } else if (!firstVisible.has(key)) {
      firstVisible.set(key, details); // keep only first visible per key
    }
  }

  // Merge: hidden snapshots take precedence over the initial visible entry.
  const result = new Map<string, T>(firstVisible);
  for (const [key, details] of latestHidden) {
    result.set(key, details);
  }
  return result;
}
