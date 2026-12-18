import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { isAgentationElement } from "./DevAgentation";
import { Icon, type IconName } from "./Icon";

export interface AnchorRectLike {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

export type ContextMenuAnchor =
  | {
      kind: "rect";
      rect: AnchorRectLike;
      align?: "right" | "left";
    }
  | {
      kind: "point";
      x: number;
      y: number;
    };

export type ContextMenuEntry =
  | {
      type?: "item";
      id: string;
      label: string;
      icon?: IconName;
      trailing?: ReactNode;
      selected?: boolean;
      danger?: boolean;
      disabled?: boolean;
      onSelect: () => void;
    }
  | {
      type: "divider";
      id: string;
    }
  | {
      type: "label";
      id: string;
      label: string;
    };

export interface ComputedMenuPosition {
  left: number;
  top: number;
  transformOrigin: string;
}

export function computeContextMenuPosition(
  anchor: ContextMenuAnchor,
  menuSize: { width: number; height: number },
  viewport: { width: number; height: number }
): ComputedMenuPosition {
  const margin = 8;
  const gap = 6;
  const mw = Math.max(120, menuSize.width);
  const mh = Math.max(40, menuSize.height);
  const vw = Math.max(mw + margin * 2, viewport.width);
  const vh = Math.max(mh + margin * 2, viewport.height);

  if (anchor.kind === "point") {
    const flipX = anchor.x + mw > vw - margin && anchor.x - mw >= margin;
    const flipY = anchor.y + mh > vh - margin && anchor.y - mh >= margin;
    const rawLeft = flipX ? anchor.x - mw : anchor.x;
    const rawTop = flipY ? anchor.y - mh : anchor.y;
    const left = Math.max(margin, Math.min(rawLeft, vw - mw - margin));
    const top = Math.max(margin, Math.min(rawTop, vh - mh - margin));
    return {
      left,
      top,
      transformOrigin: `${flipY ? "bottom" : "top"} ${flipX ? "right" : "left"}`,
    };
  }

  const { rect, align = "right" } = anchor;
  const rawLeft = align === "left" ? rect.left : rect.right - mw;
  const left = Math.max(margin, Math.min(rawLeft, vw - mw - margin));
  const originX = align === "left" ? "left" : "right";

  const spaceBelow = vh - margin - (rect.bottom + gap);
  const spaceAbove = rect.top - gap - margin;
  const openUpward = mh > spaceBelow && spaceAbove > spaceBelow;
  const rawTop = openUpward ? rect.top - gap - mh : rect.bottom + gap;
  const top = Math.max(margin, Math.min(rawTop, vh - mh - margin));

  return {
    left,
    top,
    transformOrigin: `${openUpward ? "bottom" : "top"} ${originX}`,
  };
}

// Global single-open-menu coordinator so at most one context/dropdown menu is open at a time.
let activeMenuId: string | null = null;
const activeMenuClosers = new Map<string, () => void>();

export function closeAllContextMenus(): void {
  for (const close of [...activeMenuClosers.values()]) {
    close();
  }
  activeMenuClosers.clear();
  activeMenuId = null;
}

interface ContextMenuProps {
  anchor: ContextMenuAnchor | null;
  entries: ContextMenuEntry[];
  onClose: () => void;
  triggerRef?: RefObject<HTMLElement | null>;
  ariaLabel?: string;
  widthClass?: string;
}

export function ContextMenu({
  anchor,
  entries,
  onClose,
  triggerRef,
  ariaLabel = "Menu",
  widthClass = "min-w-[216px] max-w-[280px]",
}: ContextMenuProps) {
  const menuId = useId();
  const menuRef = useRef<HTMLDivElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  const estimatedHeight = entries.reduce((sum, entry) => {
    if (entry.type === "divider") return sum + 9;
    if (entry.type === "label") return sum + 28;
    return sum + 36;
  }, 14);

  const [position, setPosition] = useState<ComputedMenuPosition | null>(() =>
    anchor && typeof window !== "undefined"
      ? computeContextMenuPosition(
          anchor,
          { width: 228, height: estimatedHeight },
          { width: window.innerWidth, height: window.innerHeight }
        )
      : null
  );

  // Enforce single active menu across the entire app.
  useLayoutEffect(() => {
    if (!anchor) return;
    if (activeMenuId && activeMenuId !== menuId) {
      const prevClose = activeMenuClosers.get(activeMenuId);
      activeMenuClosers.delete(activeMenuId);
      prevClose?.();
    }
    activeMenuId = menuId;
    activeMenuClosers.set(menuId, () => onCloseRef.current());
    return () => {
      activeMenuClosers.delete(menuId);
      if (activeMenuId === menuId) {
        activeMenuId = null;
      }
    };
  }, [anchor, menuId]);

  // Measure actual rendered size before paint and clamp/flip inside viewport.
  useLayoutEffect(() => {
    if (!anchor || typeof window === "undefined") {
      setPosition(null);
      return;
    }
    const el = menuRef.current;
    const width = el && el.offsetWidth > 0 ? el.offsetWidth : 228;
    const height = el && el.offsetHeight > 0 ? el.offsetHeight : estimatedHeight;
    setPosition(
      computeContextMenuPosition(
        anchor,
        { width, height },
        { width: window.innerWidth, height: window.innerHeight }
      )
    );
  }, [anchor, entries.length, estimatedHeight]);

  // Capture-phase dismissal for outside pointer/mouse clicks, right-clicks, Escape, scroll, resize, blur.
  useEffect(() => {
    if (!anchor) return;

    const isInsideMenuOrTrigger = (target: EventTarget | null): boolean => {
      if (!target) return false;
      if (isAgentationElement(target)) return true;
      if (target instanceof Node) {
        if (menuRef.current?.contains(target)) return true;
        if (triggerRef?.current?.contains(target)) return true;
      }
      return false;
    };

    const onOutsidePress = (e: MouseEvent | PointerEvent) => {
      if (isInsideMenuOrTrigger(e.target)) return;
      onCloseRef.current();
    };

    const onOutsideContextMenu = (e: MouseEvent) => {
      if (targetInMenu(e.target)) return;
      onCloseRef.current();
    };

    const targetInMenu = (target: EventTarget | null): boolean => {
      if (isAgentationElement(target)) return true;
      return target instanceof Node && Boolean(menuRef.current?.contains(target));
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onCloseRef.current();
        return;
      }
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        const menuEl = menuRef.current;
        if (!menuEl) return;
        const buttons = Array.from(
          menuEl.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]:not(:disabled)')
        );
        if (buttons.length === 0) return;
        e.preventDefault();
        const activeIdx = buttons.indexOf(document.activeElement as HTMLButtonElement);
        const nextIdx =
          e.key === "ArrowDown"
            ? activeIdx < 0 || activeIdx >= buttons.length - 1
              ? 0
              : activeIdx + 1
            : activeIdx <= 0
              ? buttons.length - 1
              : activeIdx - 1;
        buttons[nextIdx]?.focus();
      }
    };

    const onScroll = (e: Event) => {
      if (targetInMenu(e.target)) return;
      onCloseRef.current();
    };

    const onResizeOrBlur = () => {
      onCloseRef.current();
    };

    document.addEventListener("pointerdown", onOutsidePress, true);
    document.addEventListener("mousedown", onOutsidePress, true);
    document.addEventListener("contextmenu", onOutsideContextMenu, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onResizeOrBlur);
    window.addEventListener("blur", onResizeOrBlur);

    return () => {
      document.removeEventListener("pointerdown", onOutsidePress, true);
      document.removeEventListener("mousedown", onOutsidePress, true);
      document.removeEventListener("contextmenu", onOutsideContextMenu, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onResizeOrBlur);
      window.removeEventListener("blur", onResizeOrBlur);
    };
  }, [anchor, triggerRef]);

  if (!anchor || typeof document === "undefined") return null;

  const resolvedPos =
    position ??
    computeContextMenuPosition(
      anchor,
      { width: 228, height: estimatedHeight },
      {
        width: typeof window !== "undefined" ? window.innerWidth : 1200,
        height: typeof window !== "undefined" ? window.innerHeight : 800,
      }
    );

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      aria-label={ariaLabel}
      onMouseDown={(e) => e.stopPropagation()}
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
      className={`m3-menu-pop fixed z-[110] ${widthClass} max-h-[min(380px,calc(100vh-16px))] overflow-y-auto py-1.5 rounded-[16px] border select-none`}
      style={{
        left: resolvedPos.left,
        top: resolvedPos.top,
        transformOrigin: resolvedPos.transformOrigin,
        backgroundColor: "var(--surface-3)",
        borderColor: "var(--outline-strong)",
        boxShadow: "var(--shadow-elevated)",
        color: "var(--text-primary)",
      }}
    >
      {entries.map((entry) => {
        if (entry.type === "divider") {
          return (
            <div
              key={entry.id}
              role="separator"
              className="my-1 h-px"
              style={{ backgroundColor: "var(--outline)" }}
            />
          );
        }
        if (entry.type === "label") {
          return (
            <div
              key={entry.id}
              className="px-3.5 py-1.5 text-[11px] leading-4 font-semibold uppercase tracking-wider truncate"
              style={{ color: "var(--text-secondary)" }}
            >
              {entry.label}
            </div>
          );
        }
        return (
          <button
            key={entry.id}
            type="button"
            role="menuitem"
            disabled={entry.disabled}
            onClick={(e) => {
              e.stopPropagation();
              if (entry.disabled) return;
              onCloseRef.current();
              entry.onSelect();
            }}
            className="w-full min-h-[36px] px-3.5 py-2 text-left text-[13px] leading-[18px] flex items-center gap-3 hover:bg-[var(--surface-variant)] active:bg-[var(--surface-4)] disabled:opacity-38 disabled:pointer-events-none cursor-pointer transition-colors outline-none focus-visible:bg-[var(--surface-variant)]"
            style={{
              color: entry.danger
                ? "var(--danger)"
                : entry.selected
                  ? "var(--accent)"
                  : "var(--text-primary)",
              fontWeight: entry.selected ? 600 : 500,
            }}
          >
            {entry.icon && (
              <Icon
                name={entry.icon}
                size={18}
                className="shrink-0"
                style={{
                  color: entry.danger
                    ? "var(--danger)"
                    : entry.selected
                      ? "var(--accent)"
                      : "var(--text-secondary)",
                }}
              />
            )}
            <span className="flex-1 min-w-0 truncate">{entry.label}</span>
            {entry.trailing && (
              <span className="shrink-0 ml-1 text-xs">{entry.trailing}</span>
            )}
          </button>
        );
      })}
    </div>,
    document.body
  );
}
