import {
  Fragment, memo, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type Ref,
} from "react";
import type { Segment } from "../api";
import { reconcileHeights, transcriptOffsets, transcriptWindow } from "../lib/transcriptWindow";

interface Row {
  segment: Segment;
  index: number;
}

export interface TranscriptListHandle {
  scrollTo: (index: number, smooth: boolean) => void;
}

const WINDOW_THRESHOLD = 150;
const ALIGN_SETTLE_MS = 250;

function findScrollContainer(list: HTMLElement): HTMLElement | null {
  for (let ancestor = list.parentElement; ancestor; ancestor = ancestor.parentElement) {
    if (["auto", "scroll"].includes(getComputedStyle(ancestor).overflowY)) return ancestor;
  }
  return null;
}

function scrollViewport(list: HTMLElement) {
  const ancestor = findScrollContainer(list);
  if (ancestor) {
    const top = ancestor.getBoundingClientRect().top + ancestor.clientTop;
    return { top, bottom: Math.min(window.innerHeight, top + ancestor.clientHeight) };
  }
  return { top: 0, bottom: window.innerHeight };
}

export const TranscriptList = memo(function TranscriptList({ rows, renderRow, ref }: {
  rows: readonly Row[];
  renderRow: (row: Row, position: number, count: number) => ReactNode;
  ref: Ref<TranscriptListHandle>;
}) {
  const list = useRef<HTMLOListElement>(null);
  const [viewport, setViewport] = useState({ top: 0, height: 0 });
  const [heightState, setHeightState] = useState<{ rows: readonly Row[]; heights: ReadonlyMap<number, number> }>(
    () => ({ rows, heights: new Map() }),
  );
  const [request, setRequest] = useState<{ index: number } | null>(null);
  const [focused, setFocused] = useState<number>();
  const virtual = rows.length > WINDOW_THRESHOLD;
  const heights = useMemo(
    () => (heightState.rows === rows ? heightState.heights : reconcileHeights(heightState.heights, heightState.rows, rows)),
    [heightState, rows],
  );
  useLayoutEffect(() => {
    if (heightState.rows !== rows) setHeightState({ rows, heights });
  }, [heightState.rows, heights, rows]);

  const positions = useMemo(() => new Map(rows.map(({ index }, position) => [index, position])), [rows]);
  const offsets = useMemo(() => virtual ? transcriptOffsets(rows, heights) : [], [rows, heights, virtual]);
  const range = virtual ? transcriptWindow(offsets, viewport.top, viewport.height) : { start: 0, end: rows.length };
  const indices = Array.from({ length: range.end - range.start }, (_, offset) => range.start + offset);
  for (const index of [focused, request?.index]) {
    if (!virtual || index === undefined) continue;
    const position = positions.get(index);
    if (position !== undefined && !indices.includes(position)) indices.push(position);
  }
  indices.sort((a, b) => a - b);

  function measureViewport() {
    const element = list.current;
    if (!element || element.clientWidth === 0) return;
    const bounds = scrollViewport(element);
    const top = bounds.top - element.getBoundingClientRect().top;
    const height = Math.max(0, bounds.bottom - bounds.top);
    setViewport((previous) => {
      const next = Math.round(top);
      return previous.top === next && previous.height === height ? previous : { top: next, height };
    });
  }

  useImperativeHandle(ref, () => ({
    scrollTo(index, smooth) {
      if (!positions.has(index)) return;
      if (smooth) {
        const row = list.current?.querySelector(`[data-segment-index="${index}"]`);
        if (row) {
          setRequest(null);
          const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
          row.scrollIntoView({ block: "nearest", behavior: reduce ? "instant" : "smooth" });
          return;
        }
      }
      setRequest({ index });
    },
  }), [positions]);

  useLayoutEffect(() => {
    if (!request) return;
    const container = list.current;
    const viewport = container?.parentElement;
    const row = container?.querySelector(`[data-segment-index="${request.index}"]`);
    if (!container || !viewport || !row) {
      setRequest(null);
      return;
    }
    const scroller = findScrollContainer(container);
    let expectedTop: number | null = null;
    let settleTimer: ReturnType<typeof setTimeout> | undefined;
    function release() {
      clearTimeout(settleTimer);
      setRequest(null);
    }
    const scheduleSettle = () => {
      clearTimeout(settleTimer);
      settleTimer = setTimeout(release, ALIGN_SETTLE_MS);
    };
    const align = () => {
      if (!viewport.clientWidth) return release();
      row.scrollIntoView({ block: "start", behavior: "instant" });
      expectedTop = scroller ? scroller.scrollTop : window.scrollY;
      if (virtual) measureViewport();
      scheduleSettle();
    };
    const observer = new ResizeObserver(align);
    observer.observe(viewport);
    observer.observe(container);
    align();
    const controller = new AbortController();
    for (const event of ["wheel", "keydown", "pointerdown", "touchstart"]) {
      window.addEventListener(event, release, { capture: true, passive: true, signal: controller.signal });
    }
    const onScroll = (event: Event) => {
      const matchesScroller = scroller
        ? event.target === scroller
        : event.target === document || event.target === window;
      if (!matchesScroller) return;
      const currentTop = scroller ? scroller.scrollTop : window.scrollY;
      if (expectedTop === null || Math.abs(currentTop - expectedTop) > 1) release();
    };
    window.addEventListener("scroll", onScroll, { capture: true, passive: true, signal: controller.signal });
    return () => {
      clearTimeout(settleTimer);
      controller.abort();
      observer.disconnect();
    };
  }, [request, virtual, rows]);


  useLayoutEffect(() => {
    const element = list.current;
    if (!virtual || !element) return;
    let frame = 0;
    let width = element.clientWidth;
    const scheduleMeasure = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        measureViewport();
      });
    };
    const observer = new ResizeObserver(() => {
      if (element.clientWidth && width !== element.clientWidth) {
        width = element.clientWidth;
        setHeightState((previous) => ({ rows: previous.rows, heights: new Map() }));
      }
      scheduleMeasure();
    });
    observer.observe(element);
    if (element.parentElement) observer.observe(element.parentElement);
    window.addEventListener("scroll", scheduleMeasure, { capture: true, passive: true });
    window.addEventListener("resize", scheduleMeasure);
    measureViewport();
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener("scroll", scheduleMeasure, true);
      window.removeEventListener("resize", scheduleMeasure);
    };
  }, [virtual]);

  const first = indices[0];
  const last = indices.at(-1);
  useLayoutEffect(() => {
    const element = list.current;
    if (!virtual || !element) return;
    const observer = new ResizeObserver((entries) => {
      setHeightState((previous) => {
        let next: Map<number, number> | undefined;
        for (const { target, borderBoxSize } of entries) {
          if (!(target instanceof HTMLElement)) continue;
          const index = Number(target.dataset.segmentIndex);
          const height = borderBoxSize[0]?.blockSize ?? target.getBoundingClientRect().height;
          if (height <= 0 || previous.heights.get(index) === height) continue;
          next ??= new Map(previous.heights);
          next.set(index, height);
        }
        return next ? { rows: previous.rows, heights: next } : previous;
      });
    });
    for (const row of element.querySelectorAll(":scope > .segment")) observer.observe(row, { box: "border-box" });
    return () => observer.disconnect();
  }, [virtual, first, last, focused, request, rows]);

  let nextPosition = 0;
  function spacer(from: number, to: number) {
    return virtual && to > from
      ? <li className="transcript-spacer" role="presentation" aria-hidden="true" style={{ height: offsets[to] - offsets[from] }} />
      : null;
  }

  return (
    <ol className="segments" ref={list} data-windowed={virtual || undefined}
      onFocusCapture={(event) => {
        if (!virtual || !(event.target instanceof HTMLElement)) return;
        const index = event.target.closest<HTMLElement>("[data-segment-index]")?.dataset.segmentIndex;
        if (index !== undefined) setFocused(Number(index));
      }}
      onBlurCapture={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) setFocused(undefined);
      }}>
      {indices.map((position) => {
        const row = rows[position];
        const gap = spacer(nextPosition, position);
        nextPosition = position + 1;
        return (
          <Fragment key={row.index}>
            {gap}
            {renderRow(row, position, rows.length)}
          </Fragment>
        );
      })}
      {spacer(nextPosition, rows.length)}
    </ol>
  );
});
