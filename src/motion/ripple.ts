/**
 * Global Material 3 Expressive ripple engine using event delegation.
 * Attaches a single pointerdown listener on `document` to avoid per-button React state/re-renders.
 */
export function installGlobalRipple(): () => void {
  const onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0) return;
    if (document.documentElement.dataset.reduceMotion === "true") return;

    const origin = e.target as Element | null;
    const target = origin?.closest(
      'button:not(:disabled), [data-ripple="true"]'
    ) as HTMLElement | null;

    if (!target) return;
    if (
      target.hasAttribute("data-no-ripple") ||
      target.closest(
        "[data-no-ripple], [data-agentation-root], [data-agentation-portal], [data-feedback-toolbar], [data-annotation-popup]"
      )
    ) {
      return;
    }

    const computed = getComputedStyle(target);
    if (computed.position === "static") {
      target.style.position = "relative";
    }
    if (computed.overflow === "visible") {
      target.style.overflow = "hidden";
    }

    const rect = target.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    const radius = Math.hypot(
      Math.max(x, rect.width - x),
      Math.max(y, rect.height - y)
    );
    const diameter = Math.max(radius * 2, 24);

    const wave = document.createElement("span");
    wave.className = "m3-ripple-wave";
    wave.setAttribute("aria-hidden", "true");
    wave.style.width = `${diameter}px`;
    wave.style.height = `${diameter}px`;
    wave.style.left = `${x - diameter / 2}px`;
    wave.style.top = `${y - diameter / 2}px`;

    target.appendChild(wave);

    const cleanup = () => {
      wave.remove();
    };
    wave.addEventListener("animationend", cleanup, { once: true });
    window.setTimeout(cleanup, 550);
  };

  document.addEventListener("pointerdown", onPointerDown, { passive: true });
  return () => {
    document.removeEventListener("pointerdown", onPointerDown);
  };
}
