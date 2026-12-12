export function createSaveQueue() {
  const pending = new Map<string, Promise<void>>();
  return {
    enqueue<T>(id: string, save: () => Promise<T>): Promise<T> {
      const result = (pending.get(id) ?? Promise.resolve()).then(save);
      const tail = result.then(() => {}, () => {});
      pending.set(id, tail);
      void tail.then(() => {
        if (pending.get(id) === tail) pending.delete(id);
      });
      return result;
    },
    settled: (id: string) => pending.get(id) ?? Promise.resolve(),
  };
}

export const notesSaves = createSaveQueue();
