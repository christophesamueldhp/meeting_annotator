import { useEffect, useRef } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";

export function useEvent<T>(
  subscribe: (cb: (value: T) => void) => Promise<UnlistenFn>,
  handler: (value: T) => void,
) {
  const latest = useRef(handler);
  useEffect(() => {
    latest.current = handler;
  });
  useEffect(() => {
    let active = true;
    const unlisten = subscribe((value) => { if (active) latest.current(value); }).catch(() => undefined);
    return () => {
      active = false;
      void unlisten.then((stop) => stop?.()).catch(() => {});
    };
  }, [subscribe]);
}
