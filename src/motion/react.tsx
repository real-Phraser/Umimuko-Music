import React, {
  Children,
  createContext,
  forwardRef,
  isValidElement,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type HTMLAttributes,
  type ButtonHTMLAttributes,
  type ReactElement,
  type ReactNode,
} from "react";

export type ReducedMotionMode = "always" | "never";

export interface MotionValues {
  opacity?: number;
  x?: number;
  y?: number;
  scale?: number;
}

export interface SpringTransition {
  type: "spring";
  stiffness?: number;
  damping?: number;
  mass?: number;
}

export interface TweenTransition {
  type?: "tween";
  duration?: number;
  ease?: readonly [number, number, number, number] | string;
}

export type MotionTransition = SpringTransition | TweenTransition;

export interface MotionProps {
  initial?: MotionValues | false;
  animate?: MotionValues;
  exit?: MotionValues;
  transition?: MotionTransition;
  layoutId?: string;
  layout?: boolean;
  whileTap?: MotionValues;
}

const MotionConfigContext = createContext<{ reducedMotion: ReducedMotionMode }>({
  reducedMotion: "never",
});

export function MotionConfig({
  reducedMotion = "never",
  children,
}: {
  reducedMotion?: ReducedMotionMode;
  children: ReactNode;
}) {
  const value = useMemo(() => ({ reducedMotion }), [reducedMotion]);
  return (
    <MotionConfigContext.Provider value={value}>
      {children}
    </MotionConfigContext.Provider>
  );
}

interface PresenceContextValue {
  isPresent: boolean;
  onExitComplete?: () => void;
}

const PresenceContext = createContext<PresenceContextValue>({
  isPresent: true,
});

// Shared layoutId rect snapshots for FLIP gliding pills
const layoutSnapshots = new Map<string, { rect: DOMRect; ts: number }>();

function sampleSpringKeyframes(
  stiffness = 460,
  damping = 32,
  mass = 0.85
): { progress: number[]; durationMs: number } {
  const dt = 1 / 120;
  const maxTime = 0.42;
  let x = 0;
  let v = 0;
  const samples: number[] = [0];
  let t = 0;

  while (t < maxTime) {
    const accel = (-stiffness * (x - 1) - damping * v) / Math.max(0.1, mass);
    v += accel * dt;
    x += v * dt;
    t += dt;
    samples.push(x);
    if (t > 0.14 && Math.abs(1 - x) < 0.002 && Math.abs(v) < 0.01) {
      break;
    }
  }
  samples[samples.length - 1] = 1;

  const targetCount = 28;
  const progress: number[] = [];
  for (let i = 0; i < targetCount; i++) {
    const idx = Math.round((i / (targetCount - 1)) * (samples.length - 1));
    progress.push(samples[idx]);
  }
  progress[0] = 0;
  progress[progress.length - 1] = 1;

  const durationMs = Math.min(420, Math.max(160, Math.round(t * 1000)));
  return { progress, durationMs };
}

function interpolateValue(from: number, to: number, p: number): number {
  return from + (to - from) * p;
}

function buildKeyframe(
  from: MotionValues,
  to: MotionValues,
  p: number
): Keyframe {
  const kf: Keyframe = {};
  if (from.opacity !== undefined || to.opacity !== undefined) {
    const f = from.opacity ?? 1;
    const t = to.opacity ?? 1;
    kf.opacity = Math.min(1, Math.max(0, interpolateValue(f, t, p)));
  }

  const hasTransform =
    from.x !== undefined ||
    to.x !== undefined ||
    from.y !== undefined ||
    to.y !== undefined ||
    from.scale !== undefined ||
    to.scale !== undefined;

  if (hasTransform) {
    const x = interpolateValue(from.x ?? 0, to.x ?? 0, p);
    const y = interpolateValue(from.y ?? 0, to.y ?? 0, p);
    const scale = interpolateValue(from.scale ?? 1, to.scale ?? 1, p);
    kf.transform = `translate3d(${x.toFixed(2)}px, ${y.toFixed(2)}px, 0) scale(${scale.toFixed(4)})`;
  }

  return kf;
}

function getTransitionTiming(transition?: MotionTransition): {
  isSpring: boolean;
  durationMs: number;
  easing: string;
  springProgress?: number[];
} {
  if (transition && "type" in transition && transition.type === "spring") {
    const { progress, durationMs } = sampleSpringKeyframes(
      transition.stiffness,
      transition.damping,
      transition.mass
    );
    return {
      isSpring: true,
      durationMs,
      easing: "linear",
      springProgress: progress,
    };
  }

  const tween = transition as TweenTransition | undefined;
  const durationMs = Math.max(
    40,
    Math.round((tween?.duration ?? 0.2) * 1000)
  );
  const easing = Array.isArray(tween?.ease)
    ? `cubic-bezier(${tween.ease.join(", ")})`
    : typeof tween?.ease === "string"
      ? tween.ease
      : "cubic-bezier(0.22, 1, 0.36, 1)";

  return { isSpring: false, durationMs, easing };
}

function animateValues(
  el: HTMLElement,
  from: MotionValues,
  to: MotionValues,
  transition?: MotionTransition,
  onDone?: () => void,
  fill: FillMode = "none"
): Animation | null {
  if (typeof el.animate !== "function") {
    onDone?.();
    return null;
  }

  const timing = getTransitionTiming(transition);
  const keyframes: Keyframe[] =
    timing.isSpring && timing.springProgress
      ? timing.springProgress.map((p) => buildKeyframe(from, to, p))
      : [buildKeyframe(from, to, 0), buildKeyframe(from, to, 1)];

  try {
    const anim = el.animate(keyframes, {
      duration: timing.durationMs,
      easing: timing.easing,
      fill,
    });
    if (onDone) {
      let called = false;
      const finish = () => {
        if (!called) {
          called = true;
          onDone();
        }
      };
      anim.onfinish = finish;
      anim.oncancel = finish;
    }
    return anim;
  } catch {
    onDone?.();
    return null;
  }
}

function createMotionComponent<
  Tag extends "div" | "span" | "button",
  Props extends HTMLAttributes<HTMLElement> = HTMLAttributes<HTMLElement>,
>(tag: Tag) {
  const Component = forwardRef<HTMLElement, Props & MotionProps>(
    function MotionElement(props, forwardedRef) {
      const {
        initial,
        animate,
        exit,
        transition,
        layoutId,
        layout,
        whileTap: _whileTap,
        style,
        children,
        ...rest
      } = props;

      const { reducedMotion } = useContext(MotionConfigContext);
      const presence = useContext(PresenceContext);
      const localRef = useRef<HTMLElement | null>(null);
      const prevAnimateRef = useRef<MotionValues | undefined>(animate);
      const prevRectRef = useRef<DOMRect | null>(null);
      const mountedRef = useRef(false);
      const exitStartedRef = useRef(false);

      const setRef = useCallback(
        (node: HTMLElement | null) => {
          localRef.current = node;
          if (typeof forwardedRef === "function") {
            forwardedRef(node);
          } else if (forwardedRef) {
            forwardedRef.current = node;
          }
        },
        [forwardedRef]
      );

      // Mount animation + shared layoutId FLIP
      useLayoutEffect(() => {
        const el = localRef.current;
        if (!el) return;

        if (reducedMotion !== "always") {
          if (layoutId) {
            const prev = layoutSnapshots.get(layoutId);
            if (prev && performance.now() - prev.ts < 400) {
              layoutSnapshots.delete(layoutId);
              const nextRect = el.getBoundingClientRect();
              const dx = prev.rect.left - nextRect.left;
              const dy = prev.rect.top - nextRect.top;
              const sx =
                nextRect.width > 0 ? prev.rect.width / nextRect.width : 1;
              const sy =
                nextRect.height > 0 ? prev.rect.height / nextRect.height : 1;

              if (
                (Math.abs(dx) > 0.5 ||
                  Math.abs(dy) > 0.5 ||
                  Math.abs(1 - sx) > 0.01 ||
                  Math.abs(1 - sy) > 0.01) &&
                typeof el.animate === "function"
              ) {
                const timing = getTransitionTiming(transition);
                const progress = timing.springProgress ?? [0, 1];
                const keyframes: Keyframe[] = progress.map((p) => ({
                  transformOrigin: "top left",
                  transform: `translate3d(${(dx * (1 - p)).toFixed(2)}px, ${(dy * (1 - p)).toFixed(2)}px, 0) scale(${(sx + (1 - sx) * p).toFixed(4)}, ${(sy + (1 - sy) * p).toFixed(4)})`,
                }));
                try {
                  el.animate(keyframes, {
                    duration: timing.durationMs,
                    easing: timing.easing,
                  });
                } catch {
                  // Ignore WAAPI errors in non-browser environments
                }
              }
            }
          } else if (initial && animate) {
            animateValues(el, initial, animate, transition);
          }
        }

        if (layout) {
          prevRectRef.current = el.getBoundingClientRect();
        }
        mountedRef.current = true;

        return () => {
          if (layoutId && localRef.current) {
            layoutSnapshots.set(layoutId, {
              rect: localRef.current.getBoundingClientRect(),
              ts: performance.now(),
            });
          }
        };
        // Run on mount/unmount only; layout changes handled below
        // eslint-disable-next-line react-hooks/exhaustive-deps
      }, [layoutId]);

      // Self layout FLIP when `layout` is enabled
      useLayoutEffect(() => {
        const el = localRef.current;
        if (!layout || !el || !mountedRef.current) return;
        const nextRect = el.getBoundingClientRect();
        const prevRect = prevRectRef.current;
        prevRectRef.current = nextRect;

        if (!prevRect || reducedMotion === "always") return;
        const dx = prevRect.left - nextRect.left;
        const dy = prevRect.top - nextRect.top;
        if (
          (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) &&
          typeof el.animate === "function"
        ) {
          const timing = getTransitionTiming(transition);
          const progress = timing.springProgress ?? [0, 1];
          const keyframes: Keyframe[] = progress.map((p) => ({
            transform: `translate3d(${(dx * (1 - p)).toFixed(2)}px, ${(dy * (1 - p)).toFixed(2)}px, 0)`,
          }));
          try {
            el.animate(keyframes, {
              duration: timing.durationMs,
              easing: timing.easing,
            });
          } catch {
            // Ignore
          }
        }
      });

      // Animate prop updates after mount
      useEffect(() => {
        const el = localRef.current;
        const prev = prevAnimateRef.current;
        prevAnimateRef.current = animate;
        if (!el || !mountedRef.current || !animate || reducedMotion === "always") {
          return;
        }
        if (
          prev &&
          prev.opacity === animate.opacity &&
          prev.x === animate.x &&
          prev.y === animate.y &&
          prev.scale === animate.scale
        ) {
          return;
        }
        animateValues(el, prev ?? {}, animate, transition);
      }, [animate, reducedMotion, transition]);

      // Exit animation when PresenceContext flips to isPresent === false
      useEffect(() => {
        if (presence.isPresent || exitStartedRef.current) return;
        exitStartedRef.current = true;
        const el = localRef.current;
        if (!el || !exit || reducedMotion === "always") {
          presence.onExitComplete?.();
          return;
        }
        animateValues(
          el,
          animate ?? { opacity: 1, x: 0, y: 0, scale: 1 },
          exit,
          transition,
          presence.onExitComplete,
          "forwards"
        );
      }, [animate, exit, presence, reducedMotion, transition]);

      const TagName = tag as "div";
      return (
        <TagName
          ref={setRef as React.Ref<HTMLDivElement>}
          style={style}
          {...(rest as HTMLAttributes<HTMLDivElement>)}
        >
          {children}
        </TagName>
      );
    }
  );
  Component.displayName = `motion.${tag}`;
  return Component;
}

export const motion = {
  div: createMotionComponent<"div", HTMLAttributes<HTMLDivElement>>("div"),
  span: createMotionComponent<"span", HTMLAttributes<HTMLSpanElement>>("span"),
  button: createMotionComponent<"button", ButtonHTMLAttributes<HTMLButtonElement>>(
    "button"
  ),
};

interface RenderedItem {
  key: string;
  element: ReactElement;
  isPresent: boolean;
}

function getKeyedChildren(children: ReactNode): ReactElement[] {
  const result: ReactElement[] = [];
  Children.forEach(children, (child) => {
    if (isValidElement(child) && child.key != null) {
      result.push(child);
    }
  });
  return result;
}

export function AnimatePresence({
  children,
  mode = "sync",
}: {
  children: ReactNode;
  mode?: "sync" | "wait";
}) {
  const { reducedMotion } = useContext(MotionConfigContext);
  const incoming = getKeyedChildren(children);
  const [items, setItems] = useState<RenderedItem[]>(() =>
    incoming.map((el) => ({ key: String(el.key), element: el, isPresent: true }))
  );
  const pendingRef = useRef<ReactElement[] | null>(null);

  useEffect(() => {
    const incomingMap = new Map(incoming.map((el) => [String(el.key), el]));

    setItems((prev) => {
      if (reducedMotion === "always") {
        pendingRef.current = null;
        return incoming.map((el) => ({
          key: String(el.key),
          element: el,
          isPresent: true,
        }));
      }

      if (mode === "wait") {
        const currentPresent = prev.filter((item) => item.isPresent);
        const exiting = prev.filter((item) => !item.isPresent);
        const hasRemoved = currentPresent.some(
          (item) => !incomingMap.has(item.key)
        );
        if (hasRemoved || exiting.length > 0) {
          pendingRef.current = incoming;
          return prev.map((item) =>
            incomingMap.has(item.key)
              ? {
                  ...item,
                  element: incomingMap.get(item.key)!,
                  isPresent: !hasRemoved,
                }
              : { ...item, isPresent: false }
          );
        }
        pendingRef.current = null;
        return incoming.map((el) => ({
          key: String(el.key),
          element: el,
          isPresent: true,
        }));
      }

      const next: RenderedItem[] = [];
      const seen = new Set<string>();

      for (const item of prev) {
        if (incomingMap.has(item.key)) {
          next.push({
            key: item.key,
            element: incomingMap.get(item.key)!,
            isPresent: true,
          });
          seen.add(item.key);
        } else {
          next.push({ ...item, isPresent: false });
          seen.add(item.key);
        }
      }

      for (const el of incoming) {
        const k = String(el.key);
        if (!seen.has(k)) {
          next.push({ key: k, element: el, isPresent: true });
        }
      }

      return next;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [children, mode, reducedMotion]);

  const handleExitComplete = useCallback(
    (key: string) => {
      setItems((prev) => {
        const remaining = prev.filter((item) => item.key !== key);
        if (mode === "wait" && remaining.length === 0 && pendingRef.current) {
          const nextPending = pendingRef.current;
          pendingRef.current = null;
          return nextPending.map((el) => ({
            key: String(el.key),
            element: el,
            isPresent: true,
          }));
        }
        return remaining;
      });
    },
    [mode]
  );

  // Safety fallback timer so exiting nodes never get stuck if they lack motion children
  useEffect(() => {
    const exitingItems = items.filter((item) => !item.isPresent);
    if (exitingItems.length === 0) return;
    const timers = exitingItems.map((item) =>
      window.setTimeout(() => handleExitComplete(item.key), 440)
    );
    return () => {
      timers.forEach((id) => window.clearTimeout(id));
    };
  }, [items, handleExitComplete]);

  return (
    <>
      {items.map((item) =>
        item.isPresent ? (
          <PresenceContext.Provider key={item.key} value={{ isPresent: true }}>
            {item.element}
          </PresenceContext.Provider>
        ) : (
          <PresenceContext.Provider
            key={item.key}
            value={{
              isPresent: false,
              onExitComplete: () => handleExitComplete(item.key),
            }}
          >
            {item.element}
          </PresenceContext.Provider>
        )
      )}
    </>
  );
}
