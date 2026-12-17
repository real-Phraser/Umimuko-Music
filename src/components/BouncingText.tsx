import { useEffect, useRef, type CSSProperties } from "react";

const START_PAUSE_MS = 1400;
const END_PAUSE_MS = 1100;

/**
 * Pure closed-form bounce offset matching `BouncingText.kt`:
 * - Pauses 1400ms at 0
 * - Slides linearly to `overflowPx` at 24px/s (clamped to 1000..30000ms)
 * - Pauses 1100ms at `overflowPx`
 * - Slides linearly back to 0
 */
export function computeBounceOffset(elapsedMs: number, overflowPx: number): number {
  if (overflowPx <= 1 || !Number.isFinite(elapsedMs) || elapsedMs <= 0) {
    return 0;
  }
  const slideMs = Math.min(30_000, Math.max(1000, Math.round((overflowPx / 24) * 1000)));
  const period = START_PAUSE_MS + slideMs + END_PAUSE_MS + slideMs;
  const t = elapsedMs % period;

  if (t < START_PAUSE_MS) {
    return 0;
  }
  const afterStart = t - START_PAUSE_MS;
  if (afterStart < slideMs) {
    return overflowPx * (afterStart / slideMs);
  }
  const afterForward = afterStart - slideMs;
  if (afterForward < END_PAUSE_MS) {
    return overflowPx;
  }
  const afterEnd = afterForward - END_PAUSE_MS;
  return overflowPx * (1 - afterEnd / slideMs);
}

interface BouncingTextProps {
  text: string;
  centered?: boolean;
  onClick?: () => void;
  enabled?: boolean;
  className?: string;
  style?: CSSProperties;
  title?: string;
}

/**
 * Port of `BouncingText.kt`: mutates `transform: translate3d(...)` directly on the DOM node
 * inside `requestAnimationFrame` with zero React state ticks.
 */
export function BouncingText({
  text,
  centered = false,
  onClick,
  enabled = true,
  className = "",
  style,
  title,
}: BouncingTextProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const innerRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const container = containerRef.current;
    const inner = innerRef.current;
    if (!container || !inner) return;

    let rafId = 0;
    let startTs = 0;
    let currentOverflow = 0;

    const stopAnimation = () => {
      if (rafId !== 0) {
        cancelAnimationFrame(rafId);
        rafId = 0;
      }
      inner.style.transform = "";
      inner.style.willChange = "auto";
    };

    const tick = (now: number) => {
      if (currentOverflow <= 1) {
        stopAnimation();
        return;
      }
      if (startTs === 0) {
        startTs = now;
      }
      const offset = computeBounceOffset(now - startTs, currentOverflow);
      inner.style.transform = `translate3d(${-offset}px, 0, 0)`;
      rafId = requestAnimationFrame(tick);
    };

    const measure = () => {
      const overflow = Math.max(0, inner.scrollWidth - container.clientWidth);
      currentOverflow = overflow;
      container.style.justifyContent = centered && overflow <= 1 ? "center" : "flex-start";
      stopAnimation();
      if (overflow > 1) {
        startTs = 0;
        inner.style.willChange = "transform";
        rafId = requestAnimationFrame(tick);
      }
    };

    measure();

    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(measure);
      ro.observe(container);
    } else {
      window.addEventListener("resize", measure);
    }

    return () => {
      stopAnimation();
      if (ro) {
        ro.disconnect();
      } else {
        window.removeEventListener("resize", measure);
      }
    };
  }, [text, centered]);

  const interactive = Boolean(onClick && enabled);

  return (
    <div
      ref={containerRef}
      className={`w-full overflow-hidden flex ${centered ? "justify-center" : "justify-start"}`}
      title={title}
    >
      {interactive ? (
        <button
          ref={(el) => {
            innerRef.current = el;
          }}
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onClick?.();
          }}
          className={`inline-block whitespace-nowrap bg-transparent border-0 p-0 text-left cursor-pointer hover:underline focus-visible:underline outline-none ${className}`}
          style={style}
        >
          {text}
        </button>
      ) : (
        <span
          ref={(el) => {
            innerRef.current = el;
          }}
          className={`inline-block whitespace-nowrap ${className}`}
          style={style}
        >
          {text}
        </span>
      )}
    </div>
  );
}
