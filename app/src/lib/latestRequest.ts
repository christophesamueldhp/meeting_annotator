export function createLatestRequest() {
  let current = 0;
  return {
    start() {
      const request = ++current;
      return () => request === current;
    },
    invalidate() {
      current += 1;
    },
  };
}
