import { useCallback, useEffect, useMemo, useState, type RefObject } from "react";

export interface VirtualRangeParams {
  count: number;
  getItemHeight: (index: number) => number;
  scrollTop: number;
  viewportHeight: number;
  overscan?: number;
  defaultViewportHeight?: number;
  pinnedIndices?: number[];
}

export interface VirtualRangeResult {
  indices: number[];
  startIndex: number;
  endIndex: number;
  offsets: number[];
  heights: number[];
  totalHeight: number;
}

/**
 * Pure prefix-sum + binary-search virtual range calculation.
 * Guarantees pinned indices (e.g. active drag item or open row menu) remain mounted.
 */
export function computeVirtualRange({
  count,
  getItemHeight,
  scrollTop,
  viewportHeight,
  overscan = 8,
  defaultViewportHeight = 640,
  pinnedIndices,
}: VirtualRangeParams): VirtualRangeResult {
  if (count <= 0) {
    return {
      indices: [],
      startIndex: 0,
      endIndex: -1,
      offsets: [],
      heights: [],
      totalHeight: 0,
    };
  }

  const offsets = new Array<number>(count);
  const heights = new Array<number>(count);
  let totalHeight = 0;
  for (let i = 0; i < count; i += 1) {
    const h = Math.max(1, getItemHeight(i));
    offsets[i] = totalHeight;
    heights[i] = h;
    totalHeight += h;
  }

  const effectiveHeight = viewportHeight > 0 ? viewportHeight : defaultViewportHeight;
  const clampedTop = Math.max(0, scrollTop);
  const viewEnd = clampedTop + effectiveHeight;

  // Binary search for first index whose bottom (offsets[i] + heights[i]) > clampedTop
  let lo = 0;
  let hi = count - 1;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (offsets[mid] + heights[mid] <= clampedTop) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  const firstVisible = lo;

  // Binary search for last index whose top (offsets[i]) < viewEnd
  lo = firstVisible;
  hi = count - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >>> 1;
    if (offsets[mid] < viewEnd) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }
  const lastVisible = lo;

  const startIndex = Math.max(0, firstVisible - overscan);
  const endIndex = Math.min(count - 1, lastVisible + overscan);

  const indexSet = new Set<number>();
  for (let i = startIndex; i <= endIndex; i += 1) {
    indexSet.add(i);
  }
  if (pinnedIndices) {
    for (const pinned of pinnedIndices) {
      if (Number.isInteger(pinned) && pinned >= 0 && pinned < count) {
        indexSet.add(pinned);
      }
    }
  }

  const indices = Array.from(indexSet).sort((a, b) => a - b);
  return {
    indices,
    startIndex,
    endIndex,
    offsets,
    heights,
    totalHeight,
  };
}

export interface UseVirtualListOptions {
  scrollRef: RefObject<HTMLDivElement | null>;
  count: number;
  getItemHeight: (index: number) => number;
  overscan?: number;
  defaultViewportHeight?: number;
  pinnedIndices?: number[];
}

export interface VirtualListItem {
  index: number;
  top: number;
  height: number;
}

export function useVirtualList({
  scrollRef,
  count,
  getItemHeight,
  overscan = 8,
  defaultViewportHeight = 640,
  pinnedIndices,
}: UseVirtualListOptions) {
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(defaultViewportHeight);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;

    let rafId = 0;
    const syncScroll = () => {
      rafId = 0;
      setScrollTop(el.scrollTop);
    };
    const onScroll = () => {
      if (rafId === 0) {
        rafId = requestAnimationFrame(syncScroll);
      }
    };
    const updateSize = () => {
      if (el.clientHeight > 0) {
        setViewportHeight(el.clientHeight);
      }
    };

    setScrollTop(el.scrollTop);
    updateSize();
    el.addEventListener("scroll", onScroll, { passive: true });

    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(updateSize);
      ro.observe(el);
    } else {
      window.addEventListener("resize", updateSize);
    }

    return () => {
      el.removeEventListener("scroll", onScroll);
      if (rafId !== 0) cancelAnimationFrame(rafId);
      if (ro) {
        ro.disconnect();
      } else {
        window.removeEventListener("resize", updateSize);
      }
    };
  }, [scrollRef]);

  const pinnedKey = pinnedIndices ? pinnedIndices.join(",") : "";

  const range = useMemo(
    () =>
      computeVirtualRange({
        count,
        getItemHeight,
        scrollTop,
        viewportHeight,
        overscan,
        defaultViewportHeight,
        pinnedIndices,
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [count, getItemHeight, scrollTop, viewportHeight, overscan, defaultViewportHeight, pinnedKey]
  );

  const virtualItems: VirtualListItem[] = useMemo(
    () =>
      range.indices.map((index) => ({
        index,
        top: range.offsets[index],
        height: range.heights[index],
      })),
    [range]
  );

  const scrollToIndex = useCallback(
    (index: number) => {
      const el = scrollRef.current;
      if (!el || index < 0 || index >= range.offsets.length) return;
      el.scrollTop = range.offsets[index];
    },
    [scrollRef, range.offsets]
  );

  return {
    virtualItems,
    totalHeight: range.totalHeight,
    offsets: range.offsets,
    scrollToIndex,
  };
}
