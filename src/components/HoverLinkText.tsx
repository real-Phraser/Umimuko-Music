import type { CSSProperties } from "react";

interface HoverLinkTextProps {
  text: string;
  enabled?: boolean;
  onClick?: () => void;
  className?: string;
  style?: CSSProperties;
}

/**
 * Port of `HoverLinkText.kt`: text link with no rectangular hover/press background,
 * underline on hover/focus, and pointer cursor when enabled.
 */
export function HoverLinkText({
  text,
  enabled = true,
  onClick,
  className = "",
  style,
}: HoverLinkTextProps) {
  if (!enabled || !onClick) {
    return (
      <span className={`truncate ${className}`} style={style}>
        {text}
      </span>
    );
  }

  return (
    <button
      type="button"
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
      className={`truncate text-left bg-transparent border-0 p-0 cursor-pointer hover:underline focus-visible:underline outline-none ${className}`}
      style={style}
    >
      {text}
    </button>
  );
}
