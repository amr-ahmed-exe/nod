export const sameValue = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

export function keptEdits<D>(now: D, sent: D, saved: D): D {
  if (sameValue(now, sent)) return saved;
  if (Array.isArray(now)) return now;
  const [before, after] = [sent, saved] as Array<Record<string, unknown>>;
  return Object.fromEntries(
    Object.entries(now as Record<string, unknown>).map(([key, value]) => [
      key,
      sameValue(value, before![key]) ? after![key] : value,
    ]),
  ) as D;
}
