import { useEffect, useRef } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";

/** Listens to a Tauri event while the component is mounted; `handler` may change between renders. */
export function useEvent<T>(
  subscribe: (cb: (value: T) => void) => Promise<UnlistenFn>,
  handler: (value: T) => void,
) {
  const latest = useRef(handler);
  useEffect(() => {
    latest.current = handler;
  });
  useEffect(() => {
    const unlisten = subscribe((value) => latest.current(value));
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [subscribe]);
}
