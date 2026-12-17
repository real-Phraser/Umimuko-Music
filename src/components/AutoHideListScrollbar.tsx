import { useCallback, useEffect, useRef, useState } from "react";

interface AutoHideListScrollbarProps {
  scrollRef: React.RefObject<HTMLDivElement | null>;
  className?: string;
}

/**
 * Port of `ScrollIndicators.kt`'s `AutoHideListScrollbar`:
 * Appears while scrolling, hovered, or dragged; fades out 900ms after activity stops
 * (fadeIn 100ms, fadeOut 220ms). 6px thumb in an 8px track, minHeight 28px, 4px radius.
 */
export function AutoHideListScrollbar({
  scrollRef,
  className = "",
}: AutoHideListScrollbarProps) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const hideTimerRef = useRef<number | null>(null);
  const dragStartRef = useRef<{ y: number; scrollTop: number } | null>(null);

  const [metrics, setMetrics] = useState({
    scrollTop: 0,
    scrollHeight: 0,
    clientHeight: 0,
  });
  const [scrolling, setScrolling] = useState(false);
  const [hovered, setHovered] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [visible, setVisible] = useState(false);

  const updateMetrics = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    setMetrics({
      scrollTop: el.scrollTop,
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    });
  }, [scrollRef]);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    updateMetrics();

    const onScroll = () => {
      updateMetrics();
      setScrolling(true);
      if (hideTimerRef.current !== null) {
        window.clearTimeout(hideTimerRef.current);
      }
      hideTimerRef.current = window.setTimeout(() => {
        setScrolling(false);
      }, 900);
    };

    el.addEventListener("scroll", onScroll, { passive: true });
    const ro = new ResizeObserver(updateMetrics);
    ro.observe(el);
    if (el.firstElementChild) {
      ro.observe(el.firstElementChild);
    }

    return () => {
      el.removeEventListener("scroll", onScroll);
      ro.disconnect();
      if (hideTimerRef.current !== null) {
        window.clearTimeout(hideTimerRef.current);
      }
    };
  }, [scrollRef, updateMetrics]);

  const active = scrolling || hovered || dragging;
  useEffect(() => {
    if (active) {
      setVisible(true);
      return;
    }
    const t = window.setTimeout(() => setVisible(false), 900);
    return () => window.clearTimeout(t);
  }, [active]);

  const { scrollTop, scrollHeight, clientHeight } = metrics;
  const scrollable = scrollHeight > clientHeight + 2;
  if (!scrollable) return null;

  const trackHeight = clientHeight;
  const thumbHeight = Math.max(
    28,
    Math.round((clientHeight / Math.max(1, scrollHeight)) * trackHeight)
  );
  const maxScroll = Math.max(1, scrollHeight - clientHeight);
  const maxThumbTop = Math.max(1, trackHeight - thumbHeight);
  const thumbTop = Math.min(
    maxThumbTop,
    Math.max(0, (scrollTop / maxScroll) * maxThumbTop)
  );

  return (
    <div
      ref={trackRef}
      onPointerEnter={() => setHovered(true)}
      onPointerLeave={() => setHovered(false)}
      onPointerDown={(e) => {
        const el = scrollRef.current;
        if (!el) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        setDragging(true);
        dragStartRef.current = { y: e.clientY, scrollTop: el.scrollTop };
      }}
      onPointerMove={(e) => {
        if (!dragging || !dragStartRef.current) return;
        const el = scrollRef.current;
        if (!el) return;
        const deltaY = e.clientY - dragStartRef.current.y;
        const scrollRatio = maxScroll / maxThumbTop;
        el.scrollTop = dragStartRef.current.scrollTop + deltaY * scrollRatio;
      }}
      onPointerUp={(e) => {
        setDragging(false);
        dragStartRef.current = null;
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          e.currentTarget.releasePointerCapture(e.pointerId);
        }
      }}
      onPointerCancel={() => {
        setDragging(false);
        dragStartRef.current = null;
      }}
      className={`absolute right-0.5 top-0 bottom-0 w-2 z-10 select-none ${className}`}
      style={{
        opacity: visible ? 1 : 0,
        transition: visible ? "opacity 100ms ease" : "opacity 220ms ease",
        pointerEvents: visible ? "auto" : "none",
      }}
      aria-hidden="true"
    >
      <div
        className="mx-auto w-[6px] rounded-[4px] transition-colors duration-100"
        style={{
          height: thumbHeight,
          transform: `translateY(${thumbTop}px)`,
          backgroundColor:
            hovered || dragging
              ? "var(--accent)"
              : "color-mix(in srgb, var(--accent) 78%, transparent)",
        }}
      />
    </div>
  );
}
