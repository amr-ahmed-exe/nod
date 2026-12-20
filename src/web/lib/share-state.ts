const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b);

export function shareState<T extends object>(previous: T | null | undefined, next: T): T {
  if (!previous) return next;
  const before = previous as Record<string, unknown>;
  const result = { ...next } as Record<string, unknown>;
  for (const [key, value] of Object.entries(next)) {
    const old = before[key];
    if (Array.isArray(value) && Array.isArray(old)) {
      const items = value.map((item: unknown, index) =>
        same(item, old[index]) ? old[index] : item,
      );
      result[key] =
        items.length === old.length && items.every((item, i) => item === old[i]) ? old : items;
    } else if (same(old, value)) result[key] = old;
  }
  return result as T;
}
