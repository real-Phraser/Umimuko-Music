import type { CSSProperties } from "react";
import { resolveArtworkUrl } from "../api/tauri";
import { Icon } from "./Icon";

interface ArtworkProps {
  artworkPath: string | null | undefined;
  accentColor?: string | null;
  alt: string;
  size?: "xs" | "sm" | "md" | "lg" | "xl" | "full";
  active?: boolean;
  rounded?: string;
  className?: string;
  style?: CSSProperties;
}

const SIZE_CLASSES: Record<NonNullable<ArtworkProps["size"]>, string> = {
  xs: "w-9 h-9",
  sm: "w-11 h-11",
  md: "w-14 h-14",
  lg: "w-36 h-36",
  xl: "w-56 h-56",
  full: "w-full h-full",
};

/** Default corner radius matching `Artwork.kt`'s `size / 4`. */
const DEFAULT_RADIUS: Record<NonNullable<ArtworkProps["size"]>, string> = {
  xs: "9px",
  sm: "11px",
  md: "14px",
  lg: "36px",
  xl: "56px",
  full: "16px",
};

export function Artwork({
  artworkPath,
  accentColor,
  alt,
  size = "md",
  active = false,
  rounded,
  className = "",
  style,
}: ArtworkProps) {
  const url = resolveArtworkUrl(artworkPath);
  const placeholderBg = active
    ? "rgba(var(--accent-rgb), 0.18)"
    : accentColor
      ? `radial-gradient(circle at 25% 25%, ${accentColor}44, transparent 70%), linear-gradient(135deg, ${accentColor}26, var(--surface-2))`
      : "var(--surface-2)";

  return (
    <div
      className={`relative overflow-hidden shrink-0 flex items-center justify-center ${SIZE_CLASSES[size]} ${rounded ?? ""} ${className}`}
      style={{
        borderRadius: rounded ? undefined : DEFAULT_RADIUS[size],
        background: url ? "var(--surface-3)" : placeholderBg,
        border: "1px solid var(--outline)",
        ...style,
      }}
    >
      {url ? (
        <img
          src={url}
          alt={alt}
          loading="lazy"
          className="w-full h-full object-cover"
          draggable={false}
        />
      ) : (
        <Icon
          name="music"
          size={size === "xs" ? 16 : size === "sm" ? 20 : size === "md" ? 24 : 44}
          style={{
            color: active ? "var(--accent)" : accentColor || "var(--text-secondary)",
          }}
        />
      )}
    </div>
  );
}
