/** Puts `item` in a cached list by id, so the screen shows the saved value before the refetch. */
export function upsert<T extends { id: string }>(list: readonly T[] | undefined, item: T): T[] {
  const all = list ?? [];
  return all.some((x) => x.id === item.id) ? all.map((x) => (x.id === item.id ? item : x)) : [...all, item];
}
