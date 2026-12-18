import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useMemo, useRef, useState } from "react";
import { isTauriRuntime, resolveArtworkUrl } from "../api/tauri";
import appIconUrl from "../assets/branding/app-icon.png";
import { FULLPLAYER_TRANSITION, SPRING_PILL } from "../motion/presets";
import { AnimatePresence, motion } from "../motion/react";
import { useLibraryStore } from "../store/useLibraryStore";
import { usePlayerStore } from "../store/usePlayerStore";
import { useSettingsStore } from "../store/useSettingsStore";
import {
  getFixedPresetPalette,
  resolveFullPlayerAmbientColors,
  useThemePresetId,
} from "../theme/ThemeProvider";
import { formatDuration } from "../utils/format";
import { BouncingText } from "./BouncingText";
import { Icon } from "./Icon";
import { SpicyLyricsView } from "./lyrics/SpicyLyricsView";

function hexToRgb(hex: string | null | undefined): [number, number, number] | null {
  if (!hex) return null;
  const cleaned = hex.trim().replace(/^#/, "");
  if (cleaned.length === 3) {
    const r = parseInt(cleaned[0] + cleaned[0], 16);
    const g = parseInt(cleaned[1] + cleaned[1], 16);
    const b = parseInt(cleaned[2] + cleaned[2], 16);
    return Number.isNaN(r) ? null : [r, g, b];
  }
  if (cleaned.length === 6) {
    const r = parseInt(cleaned.slice(0, 2), 16);
    const g = parseInt(cleaned.slice(2, 4), 16);
    const b = parseInt(cleaned.slice(4, 6), 16);
    return Number.isNaN(r) ? null : [r, g, b];
  }
  return null;
}

function rgbToHsv(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const d = max - min;
  let h = 0;
  if (d !== 0) {
    if (max === rn) h = ((gn - bn) / d + (gn < bn ? 6 : 0)) / 6;
    else if (max === gn) h = ((bn - rn) / d + 2) / 6;
    else h = ((rn - gn) / d + 4) / 6;
  }
  return [h, max === 0 ? 0 : d / max, max];
}

function hsvToRgb(h: number, s: number, v: number): [number, number, number] {
  const i = Math.floor(h * 6);
  const f = h * 6 - i;
  const p = v * (1 - s);
  const q = v * (1 - f * s);
  const t = v * (1 - (1 - f) * s);
  let rn = 0;
  let gn = 0;
  let bn = 0;
  switch (i % 6) {
    case 0:
      rn = v; gn = t; bn = p;
      break;
    case 1:
      rn = q; gn = v; bn = p;
      break;
    case 2:
      rn = p; gn = v; bn = t;
      break;
    case 3:
      rn = p; gn = q; bn = v;
      break;
    case 4:
      rn = t; gn = p; bn = v;
      break;
    case 5:
      rn = v; gn = p; bn = q;
      break;
  }
  return [Math.round(rn * 255), Math.round(gn * 255), Math.round(bn * 255)];
}

function lerpRgb(
  a: [number, number, number],
  b: [number, number, number],
  t: number
): [number, number, number] {
  return [
    Math.round(a[0] + (b[0] - a[0]) * t),
    Math.round(a[1] + (b[1] - a[1]) * t),
    Math.round(a[2] + (b[2] - a[2]) * t),
  ];
}

function rgbStr([r, g, b]: [number, number, number], alpha = 1): string {
  return alpha >= 1 ? `rgb(${r}, ${g}, ${b})` : `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function relativeLuminance([r, g, b]: [number, number, number]): number {
  const norm = [r, g, b].map((c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * norm[0] + 0.7152 * norm[1] + 0.0722 * norm[2];
}

function fullPlayerContrastRatio(
  fg: [number, number, number],
  bg: [number, number, number]
): number {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

function contrastingTextRgb(bg: [number, number, number]): [number, number, number] {
  return relativeLuminance(bg) > 0.179 ? [0, 0, 0] : [255, 255, 255];
}

function ensureFullPlayerContrast(
  fg: [number, number, number],
  backgrounds: Array<[number, number, number]>,
  fallback: [number, number, number],
  minRatio = 4.5
): [number, number, number] {
  if (backgrounds.every((bg) => fullPlayerContrastRatio(fg, bg) >= minRatio)) {
    return fg;
  }
  for (let step = 1; step <= 20; step += 1) {
    const candidate = lerpRgb(fg, fallback, step / 20);
    if (backgrounds.every((bg) => fullPlayerContrastRatio(candidate, bg) >= minRatio)) {
      return candidate;
    }
  }
  return fallback;
}

/** AlbumTheme.kt fullPlayerColorScheme + ThemeManager.kt FullPlayerAmbientColors + WCAG contrast resolver */
function computeFullPlayerPalette(
  accentHex: string | null | undefined,
  presetId: string
) {
  const fixed = getFixedPresetPalette(presetId);
  const ambientColors = resolveFullPlayerAmbientColors(accentHex, presetId);

  const seedRgb = hexToRgb(accentHex) ?? [33, 102, 194]; // 0xFF2166C2
  const [h, s] = rgbToHsv(seedRgb[0], seedRgb[1], seedRgb[2]);

  const originalPrimary = hsvToRgb(h, Math.min(s, 0.45), 0.98);
  const originalContainer = hsvToRgb(h, Math.min(s, 0.32), 0.24);
  const neutralSat = Math.min(s, 0.18);
  const originalVariant = hsvToRgb(h, neutralSat, 0.17);

  // fullPlayerColorScheme: quieter muted ice-blue/accent blend (#B6C4DA -> primary 38%)
  const rawPrimary: [number, number, number] = fixed
    ? hexToRgb(fixed.primary)!
    : lerpRgb([182, 196, 218], originalPrimary, 0.38);
  const rawSecondary: [number, number, number] = fixed
    ? hexToRgb(fixed.secondary)!
    : rawPrimary;
  const fpContainer: [number, number, number] = fixed
    ? hexToRgb(fixed.container)!
    : lerpRgb([42, 48, 58], originalContainer, 0.3);
  const rawOnContainer: [number, number, number] = fixed
    ? hexToRgb(fixed.onContainer)!
    : relativeLuminance(fpContainer) > 0.4
      ? [20, 23, 30]
      : [245, 247, 250];

  const deepBg = hexToRgb(ambientColors.deepBackground) ?? [15, 17, 23];
  const glowBase = hexToRgb(ambientColors.glowBase) ?? [20, 23, 30];
  const glowAccent = hexToRgb(ambientColors.glowAccent) ?? seedRgb;
  const variantRgb = fixed ? (hexToRgb(fixed.variant) ?? glowBase) : originalVariant;

  const isDark = relativeLuminance(deepBg) < 0.5;
  const backgrounds: Array<[number, number, number]> = [
    deepBg,
    lerpRgb(glowBase, glowAccent, 0.38),
  ];
  const idealOnBg: [number, number, number] = isDark ? [245, 247, 250] : [26, 28, 30];
  const rawOnBg = fixed ? (hexToRgb(fixed.onSurface) ?? idealOnBg) : idealOnBg;
  const rawOnVariant = fixed
    ? (hexToRgb(fixed.onSurfaceVariant) ?? idealOnBg)
    : lerpRgb(idealOnBg, deepBg, 0.28);

  const safeOnBackground = ensureFullPlayerContrast(rawOnBg, backgrounds, idealOnBg, 4.5);
  const safeOnSurfaceVariant = ensureFullPlayerContrast(
    rawOnVariant,
    backgrounds,
    safeOnBackground,
    4.5
  );
  const safePrimary = ensureFullPlayerContrast(rawPrimary, backgrounds, safeOnBackground, 4.5);
  const safeOnPrimary = contrastingTextRgb(safePrimary);
  const safeOnContainer = ensureFullPlayerContrast(
    rawOnContainer,
    [fpContainer],
    contrastingTextRgb(fpContainer),
    4.5
  );

  const primaryWash = lerpRgb(glowBase, glowAccent, 0.32);
  const secondaryWash = lerpRgb(glowBase, rawSecondary, 0.28);
  const tertiaryWash = lerpRgb(deepBg, variantRgb, 0.26);
  const bridgeWash = lerpRgb(glowBase, glowAccent, 0.24);

  return {
    isDynamic: !fixed,
    isDark,
    fpPrimary: rgbStr(safePrimary),
    fpOnPrimary: rgbStr(safeOnPrimary),
    fpContainer: rgbStr(fpContainer),
    fpContainerAlpha85: rgbStr(fpContainer, 0.85),
    fpOnContainer: rgbStr(safeOnContainer),
    onBackground: rgbStr(safeOnBackground),
    onSurfaceVariant: rgbStr(safeOnSurfaceVariant),
    trackBg: isDark ? "rgba(245, 247, 250, 0.2)" : "rgba(32, 33, 36, 0.18)",
    deepBg: rgbStr(deepBg),
    glowBase: rgbStr(glowBase),
    scrim: `linear-gradient(180deg, ${rgbStr(deepBg, 0.52)} 0%, ${rgbStr(deepBg, 0.36)} 50%, ${rgbStr(deepBg, 0.58)} 100%)`,
    diagStart: rgbStr(lerpRgb(deepBg, glowBase, 0.75)),
    diagEnd: rgbStr(lerpRgb(deepBg, glowAccent, 0.16)),
    primaryWash: rgbStr(primaryWash, isDark ? 0.62 : 0.38),
    primaryWashMid: rgbStr(primaryWash, isDark ? 0.26 : 0.16),
    secondaryWash: rgbStr(secondaryWash, isDark ? 0.54 : 0.34),
    secondaryWashMid: rgbStr(secondaryWash, isDark ? 0.22 : 0.14),
    tertiaryWash: rgbStr(tertiaryWash, isDark ? 0.48 : 0.3),
    tertiaryWashMid: rgbStr(tertiaryWash, isDark ? 0.19 : 0.12),
    bridgeWash: rgbStr(bridgeWash, isDark ? 0.46 : 0.28),
    bridgeWashMid: rgbStr(bridgeWash, isDark ? 0.18 : 0.11),
    variantBg: rgbStr(variantRgb),
    activeArtBg: rgbStr(safePrimary, 0.18),
  };
}

function FullPlayerProgressBar({
  duration,
  hasTrack,
  fpPrimary,
  trackBg,
  onBackground,
  trackId,
}: {
  duration: number;
  hasTrack: boolean;
  fpPrimary: string;
  trackBg: string;
  onBackground: string;
  trackId: string | null;
}) {
  const positionMs = usePlayerStore((s) => s.playback.positionMs);
  const seek = usePlayerStore((s) => s.seek);
  const [previewFraction, setPreviewFraction] = useState<number | null>(null);

  useEffect(() => {
    setPreviewFraction(null);
  }, [trackId]);

  const currentPosMs =
    previewFraction !== null ? Math.round(previewFraction * duration) : positionMs;
  const seekFraction = duration > 0 ? positionMs / duration : 0;

  return (
    <div className="flex items-center gap-2.5">
      <span
        className="w-[44px] text-right text-[11px] font-medium tabular-nums shrink-0"
        style={{ color: onBackground }}
      >
        {formatDuration(currentPosMs)}
      </span>
      <CompactProgress
        value={seekFraction}
        enabled={hasTrack && duration > 0}
        label="Playback position"
        accentColor={fpPrimary}
        trackColor={trackBg}
        formatTooltip={(f) => formatDuration(Math.round(f * duration))}
        onPreview={setPreviewFraction}
        onCommit={(f) => void seek(Math.round(f * duration))}
        className="flex-1"
      />
      <span
        className="w-[44px] text-[11px] font-medium tabular-nums shrink-0"
        style={{ color: onBackground }}
      >
        {formatDuration(duration)}
      </span>
    </div>
  );
}

/** Port of CompactProgress.kt: 3px line at rest, thickens + shows thumb & timestamp preview on hover/drag. */
function CompactProgress({
  value,
  enabled,
  label,
  accentColor,
  trackColor = "rgba(245, 247, 250, 0.2)",
  formatTooltip,
  onPreview,
  onCommit,
  className = "",
}: {
  value: number;
  enabled: boolean;
  label: string;
  accentColor: string;
  trackColor?: string;
  formatTooltip?: (fraction: number) => string;
  onPreview?: (fraction: number | null) => void;
  onCommit: (fraction: number) => void;
  className?: string;
}) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const [pressed, setPressed] = useState(false);
  const [hovered, setHovered] = useState(false);
  const [hoverFraction, setHoverFraction] = useState<number | null>(null);
  const [local, setLocal] = useState(value);

  const calcFraction = (clientX: number) => {
    const el = trackRef.current;
    if (!el) return 0;
    const rect = el.getBoundingClientRect();
    const pad = 8;
    const usable = Math.max(1, rect.width - pad * 2);
    return Math.min(1, Math.max(0, (clientX - rect.left - pad) / usable));
  };

  const displayFraction = Math.min(1, Math.max(0, pressed ? local : value));
  const showThumb = enabled && (pressed || hovered);
  const thickness = pressed ? 8 : hovered && enabled ? 5 : 3;
  const tooltipFraction = pressed ? displayFraction : hoverFraction;
  const tooltipText =
    formatTooltip && enabled && (pressed || hovered) && tooltipFraction !== null
      ? formatTooltip(tooltipFraction)
      : null;

  return (
    <div
      ref={trackRef}
      role="slider"
      tabIndex={enabled ? 0 : -1}
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(displayFraction * 100)}
      aria-disabled={!enabled}
      onPointerEnter={(e) => {
        if (!enabled) return;
        setHovered(true);
        setHoverFraction(calcFraction(e.clientX));
      }}
      onPointerLeave={() => {
        setHovered(false);
        setHoverFraction(null);
      }}
      onMouseEnter={(e) => {
        if (!enabled) return;
        setHovered(true);
        setHoverFraction(calcFraction(e.clientX));
      }}
      onMouseMove={(e) => {
        if (!enabled) return;
        if (!hovered) setHovered(true);
        setHoverFraction(calcFraction(e.clientX));
      }}
      onMouseLeave={() => {
        setHovered(false);
        setHoverFraction(null);
      }}
      onPointerDown={(e) => {
        if (!enabled) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        const f = calcFraction(e.clientX);
        setPressed(true);
        setLocal(f);
        setHoverFraction(f);
        onPreview?.(f);
      }}
      onPointerMove={(e) => {
        if (!enabled) return;
        const f = calcFraction(e.clientX);
        setHoverFraction(f);
        if (!pressed) return;
        setLocal(f);
        onPreview?.(f);
      }}
      onPointerUp={(e) => {
        if (!pressed) return;
        const f = calcFraction(e.clientX);
        setPressed(false);
        onPreview?.(null);
        onCommit(f);
        try {
          e.currentTarget.releasePointerCapture(e.pointerId);
        } catch {
          // ignore
        }
      }}
      onPointerCancel={() => {
        if (!pressed) return;
        setPressed(false);
        onPreview?.(null);
      }}
      onKeyDown={(e) => {
        if (!enabled) return;
        if (e.key === "ArrowLeft") {
          e.preventDefault();
          onCommit(Math.max(0, value - 0.01));
        } else if (e.key === "ArrowRight") {
          e.preventDefault();
          onCommit(Math.min(1, value + 0.01));
        } else if (e.key === "Home") {
          e.preventDefault();
          onCommit(0);
        } else if (e.key === "End") {
          e.preventDefault();
          onCommit(1);
        }
      }}
      className={`relative h-8 px-2 flex items-center select-none outline-none ${
        enabled ? "cursor-pointer" : "cursor-default opacity-35"
      } ${className}`}
    >
      <div
        className="relative w-full rounded-full transition-[height] duration-150"
        style={{
          height: thickness,
          backgroundColor: trackColor,
        }}
      >
        <div
          className="absolute inset-y-0 left-0 rounded-full"
          style={{
            width: `${(displayFraction * 100).toFixed(3)}%`,
            backgroundColor: accentColor,
          }}
        />
        <div
          className="absolute top-1/2 rounded-full transition-transform duration-150 pointer-events-none"
          style={{
            left: `${(displayFraction * 100).toFixed(3)}%`,
            width: pressed ? 14 : 12,
            height: pressed ? 14 : 12,
            backgroundColor: accentColor,
            transform: `translate(-50%, -50%) scale(${showThumb ? 1 : 0})`,
          }}
        />
        {tooltipText && tooltipFraction !== null && (
          <div
            className="absolute bottom-full mb-2.5 px-2 py-0.5 rounded-md text-[11px] font-semibold tabular-nums whitespace-nowrap pointer-events-none shadow-lg"
            style={{
              left: `${(Math.min(0.96, Math.max(0.04, tooltipFraction)) * 100).toFixed(2)}%`,
              transform: "translateX(-50%)",
              backgroundColor: "var(--surface-3)",
              color: "var(--text-primary)",
              border: "1px solid var(--outline)",
            }}
          >
            {tooltipText}
          </div>
        )}
      </div>
    </div>
  );
}

export function FullPlayer() {
  const fullPlayerOpen = usePlayerStore((s) => s.fullPlayerOpen);
  const fullPlayerTab = usePlayerStore((s) => s.fullPlayerTab);
  const track = usePlayerStore((s) => s.playback.currentTrack);
  const currentTrackId = usePlayerStore((s) => s.playback.currentTrackId);
  const status = usePlayerStore((s) => s.playback.status);
  const playbackDurationMs = usePlayerStore((s) => s.playback.durationMs);
  const volume = usePlayerStore((s) => s.playback.volume);
  const muted = usePlayerStore((s) => s.playback.muted);
  const shuffle = usePlayerStore((s) => s.playback.shuffle);
  const repeat = usePlayerStore((s) => s.playback.repeat);
  const sleepTimerRemainingMs = usePlayerStore(
    (s) => s.playback.sleepTimerRemainingMs
  );
  const hasQueue = usePlayerStore((s) => s.queue.items.length > 0);

  const setFullPlayerOpen = usePlayerStore((s) => s.setFullPlayerOpen);
  const setFullPlayerTab = usePlayerStore((s) => s.setFullPlayerTab);
  const setQueueDrawerOpen = usePlayerStore((s) => s.setQueueDrawerOpen);
  const togglePlayPause = usePlayerStore((s) => s.togglePlayPause);
  const nextTrack = usePlayerStore((s) => s.nextTrack);
  const prevTrack = usePlayerStore((s) => s.prevTrack);
  const setVolume = usePlayerStore((s) => s.setVolume);
  const toggleMute = usePlayerStore((s) => s.toggleMute);
  const toggleShuffle = usePlayerStore((s) => s.toggleShuffle);
  const cycleRepeat = usePlayerStore((s) => s.cycleRepeat);

  const playlists = useLibraryStore((s) => s.playlists);
  const toggleLike = useLibraryStore((s) => s.toggleLike);
  const addTrackToPlaylist = useLibraryStore((s) => s.addTrackToPlaylist);
  const createPlaylist = useLibraryStore((s) => s.createPlaylist);
  const openDialog = useLibraryStore((s) => s.openDialog);

  const fullPlayerOsFullscreen = useSettingsStore(
    (s) => Boolean(s.settings.fullPlayerOsFullscreen)
  );
  const [showLyrics, setShowLyrics] = useState(false);
  const [playlistMenuOpen, setPlaylistMenuOpen] = useState(false);
  const [newPlaylistName, setNewPlaylistName] = useState("");
  const [isOsFullscreen, setIsOsFullscreen] = useState(false);
  const enteredOsFullscreenRef = useRef(false);
  const [isWide, setIsWide] = useState(
    typeof window !== "undefined" ? window.innerWidth >= 840 : true
  );

  useEffect(() => {
    const syncFullscreen = () => {
      if (isTauriRuntime()) {
        void getCurrentWindow()
          .isFullscreen()
          .then((fs) => setIsOsFullscreen(fs))
          .catch(() => {});
      } else {
        setIsOsFullscreen(Boolean(document.fullscreenElement));
      }
    };
    const onResize = () => {
      setIsWide(window.innerWidth >= 840);
      syncFullscreen();
    };
    window.addEventListener("resize", onResize);
    document.addEventListener("fullscreenchange", syncFullscreen);
    return () => {
      window.removeEventListener("resize", onResize);
      document.removeEventListener("fullscreenchange", syncFullscreen);
    };
  }, []);

  useEffect(() => {
    if (fullPlayerOpen) {
      if (isTauriRuntime()) {
        const win = getCurrentWindow();
        void win
          .isFullscreen()
          .then((alreadyFs) => {
            if (fullPlayerOsFullscreen && !alreadyFs) {
              enteredOsFullscreenRef.current = true;
              setIsOsFullscreen(true);
              return win.setFullscreen(true);
            }
            setIsOsFullscreen(alreadyFs);
          })
          .catch(() => {});
      } else {
        const alreadyFs = Boolean(document.fullscreenElement);
        if (fullPlayerOsFullscreen && !alreadyFs) {
          enteredOsFullscreenRef.current = true;
          void document.documentElement.requestFullscreen?.().catch(() => {});
        }
        setIsOsFullscreen(alreadyFs || fullPlayerOsFullscreen);
      }
    } else if (enteredOsFullscreenRef.current) {
      enteredOsFullscreenRef.current = false;
      setIsOsFullscreen(false);
      if (isTauriRuntime()) {
        void getCurrentWindow().setFullscreen(false).catch(() => {});
      } else if (document.fullscreenElement) {
        void document.exitFullscreen().catch(() => {});
      }
    }
  }, [fullPlayerOpen, fullPlayerOsFullscreen]);

  const handleToggleOsFullscreen = () => {
    const next = !isOsFullscreen;
    setIsOsFullscreen(next);
    enteredOsFullscreenRef.current = next;
    if (isTauriRuntime()) {
      void getCurrentWindow().setFullscreen(next).catch(() => {});
    } else if (next) {
      void document.documentElement.requestFullscreen?.().catch(() => {});
    } else if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    }
  };

  useEffect(() => {
    if (!fullPlayerOpen) return;
    setShowLyrics(fullPlayerTab === "lyrics");
  }, [fullPlayerOpen, fullPlayerTab]);

  useEffect(() => {
    if (!fullPlayerOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (playlistMenuOpen) {
          setPlaylistMenuOpen(false);
        } else if (
          !usePlayerStore.getState().queueDrawerOpen &&
          !useLibraryStore.getState().activeDialog
        ) {
          setFullPlayerOpen(false);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [fullPlayerOpen, playlistMenuOpen, setFullPlayerOpen]);

  const presetId = useThemePresetId();
  const palette = useMemo(
    () => computeFullPlayerPalette(track?.accentColor, presetId),
    [track?.accentColor, presetId]
  );

  const isPlaying = status === "playing";
  const duration = playbackDurationMs || track?.durationMs || 0;
  const effectiveVolume = muted ? 0 : volume;
  const volumePct = Math.round(effectiveVolume * 100);
  const coverUrl = resolveArtworkUrl(track?.artworkPath);
  const artistDisplay = track ? track.artist || "Unknown artist" : "";

  const handleToggleLyrics = () => {
    const next = !showLyrics;
    setShowLyrics(next);
    setFullPlayerTab(next ? "lyrics" : "artwork");
  };

  const renderArtwork = (sizeClass: string) => (
    <div
      className={`aspect-square shrink-0 overflow-hidden flex items-center justify-center ${sizeClass}`}
      style={{
        borderRadius: "25%",
        backgroundColor: track ? palette.activeArtBg : palette.variantBg,
      }}
    >
      <AnimatePresence mode="wait">
        <motion.div
          key={track?.id ?? "none"}
          initial={{ opacity: 0, scale: 0.94 }}
          animate={{ opacity: 1, scale: 1 }}
          exit={{ opacity: 0, scale: 1.03 }}
          transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
          className="w-full h-full flex items-center justify-center"
        >
          {coverUrl ? (
            <img
              src={coverUrl}
              alt={track?.title ?? "Album artwork"}
              className="w-full h-full object-cover"
              draggable={false}
            />
          ) : (
            <Icon
              name="music"
              size={44}
              style={{ color: track ? palette.fpPrimary : palette.onSurfaceVariant }}
            />
          )}
        </motion.div>
      </AnimatePresence>
    </div>
  );

  const renderMetadata = () => (
    <div className="w-full max-w-[680px] mx-auto flex flex-col items-center gap-1">
      <BouncingText
        text={track?.title ?? "Pick something to play"}
        centered
        className="text-[28px] leading-[36px] font-bold"
        style={{ color: palette.onBackground }}
      />
      <BouncingText
        text={artistDisplay}
        centered
        className="text-base leading-6 font-normal"
        style={{ color: palette.onBackground }}
      />
      {track?.album && (
        <BouncingText
          text={track.album}
          centered
          className="text-sm leading-5 font-normal"
          style={{ color: palette.onSurfaceVariant }}
        />
      )}
    </div>
  );

  const renderScrubberAndControls = () => (
    <div className="w-full flex flex-col">
      <FullPlayerProgressBar
        duration={duration}
        hasTrack={Boolean(track)}
        fpPrimary={palette.fpPrimary}
        trackBg={palette.trackBg}
        onBackground={palette.onBackground}
        trackId={currentTrackId}
      />

      {/* Transport Row: Box { CenterStart, Center, CenterEnd } */}
      <div className="relative h-[72px] w-full flex items-center justify-between">
        {/* Left: Shuffle, Repeat, Like */}
        <div className="flex items-center">
          <button
            type="button"
            disabled={!track}
            onClick={() => void toggleShuffle()}
            className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} disabled:opacity-38 cursor-pointer`}
            style={{
              color: shuffle ? palette.fpPrimary : palette.onBackground,
            }}
            title={shuffle ? "Shuffle on" : "Shuffle off"}
          >
            <span className="relative w-9 h-9 flex items-center justify-center">
              <Icon name="shuffle" size={24} />
              {shuffle && (
                <span
                  className="absolute bottom-[1px] w-1 h-1 rounded-full"
                  style={{ backgroundColor: palette.fpPrimary }}
                />
              )}
            </span>
          </button>

          <button
            type="button"
            disabled={!track}
            onClick={() => void cycleRepeat()}
            className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} disabled:opacity-38 cursor-pointer`}
            style={{
              color:
                repeat !== "off" ? palette.fpPrimary : palette.onBackground,
            }}
            title={`Repeat ${repeat}`}
          >
            <span className="relative w-9 h-9 flex items-center justify-center">
              <Icon
                name={repeat === "one" ? "repeat_one" : "repeat"}
                size={24}
              />
              {repeat !== "off" && (
                <span
                  className="absolute bottom-[1px] w-1 h-1 rounded-full"
                  style={{ backgroundColor: palette.fpPrimary }}
                />
              )}
            </span>
          </button>

          <button
            type="button"
            disabled={!track}
            onClick={() => track && void toggleLike(track.id)}
            className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} disabled:opacity-38 cursor-pointer`}
            style={{
              color: track?.liked ? palette.fpPrimary : palette.onBackground,
            }}
            title={track?.liked ? "Unlike" : "Like"}
          >
            <Icon name={track?.liked ? "heart" : "liked"} size={24} />
          </button>
        </div>

        {/* Dead-Center: Previous, Play/Pause (64dp), Next */}
        <div className="absolute left-1/2 -translate-x-1/2 flex items-center">
          <button
            type="button"
            disabled={!hasQueue}
            onClick={() => void prevTrack()}
            className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} disabled:opacity-38 cursor-pointer`}
            style={{ color: palette.onBackground }}
            title="Previous track"
          >
            <Icon name="previous" size={24} />
          </button>

          <button
            type="button"
            disabled={!track}
            onClick={() => void togglePlayPause()}
            className="mx-4 w-16 h-16 rounded-full flex items-center justify-center disabled:opacity-38 cursor-pointer transition-transform active:scale-95"
            style={{
              backgroundColor: palette.fpPrimary,
              color: palette.fpOnPrimary,
            }}
            title={isPlaying ? "Pause" : "Play"}
          >
            <Icon name={isPlaying ? "pause" : "play"} size={32} />
          </button>

          <button
            type="button"
            disabled={!hasQueue}
            onClick={() => void nextTrack()}
            className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} disabled:opacity-38 cursor-pointer`}
            style={{ color: palette.onBackground }}
            title="Next track"
          >
            <Icon name="next" size={24} />
          </button>
        </div>

        {/* Right: Add to playlist, Sleep timer, Queue */}
        <div className="flex items-center relative">
          <div className="relative">
            <button
              type="button"
              disabled={!track}
              onClick={(e) => {
                e.stopPropagation();
                setPlaylistMenuOpen((v) => !v);
              }}
              className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} disabled:opacity-38 cursor-pointer`}
              style={{ color: palette.onBackground }}
              title="Add to playlist"
            >
              <Icon name="playlist_add" size={24} />
            </button>

            {playlistMenuOpen && track && (
              <div
                onClick={(e) => e.stopPropagation()}
                className="absolute right-0 bottom-14 z-30 w-60 p-2 rounded-2xl shadow-2xl border"
                style={{
                  backgroundColor: "var(--surface-2)",
                  borderColor: "var(--outline-strong)",
                  color: "var(--text-primary)",
                }}
              >
                <div
                  className="px-2.5 py-1.5 text-[11px] font-semibold uppercase tracking-wider"
                  style={{ color: "var(--text-secondary)" }}
                >
                  Add to playlist
                </div>
                <div className="max-h-44 overflow-y-auto space-y-0.5">
                  {playlists.map((pl) => (
                    <button
                      key={pl.id}
                      type="button"
                      onClick={() => {
                        void addTrackToPlaylist(pl.id, track.id);
                        setPlaylistMenuOpen(false);
                      }}
                      className="w-full px-2.5 py-2 rounded-xl text-left text-xs hover:bg-[var(--surface-variant)] truncate cursor-pointer"
                    >
                      {pl.name}
                    </button>
                  ))}
                </div>
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    const trimmed = newPlaylistName.trim();
                    if (!trimmed) return;
                    void createPlaylist(trimmed, [track.id]).then(() => {
                      setNewPlaylistName("");
                      setPlaylistMenuOpen(false);
                    });
                  }}
                  className="mt-1.5 pt-1.5 border-t flex items-center gap-1.5"
                  style={{ borderColor: "var(--outline)" }}
                >
                  <input
                    type="text"
                    value={newPlaylistName}
                    onChange={(e) => setNewPlaylistName(e.target.value)}
                    placeholder="New playlist…"
                    className="flex-1 min-w-0 px-2.5 py-1.5 rounded-lg text-xs outline-none"
                    style={{
                      backgroundColor: "var(--surface-1)",
                      border: "1px solid var(--outline)",
                    }}
                  />
                  <button
                    type="submit"
                    className="px-2.5 py-1.5 rounded-lg text-xs font-medium cursor-pointer"
                    style={{
                      backgroundColor: "var(--accent)",
                      color: "var(--on-accent)",
                    }}
                  >
                    Add
                  </button>
                </form>
              </div>
            )}
          </div>

          {sleepTimerRemainingMs !== null ? (
            <button
              type="button"
              onClick={() => openDialog("sleepTimer")}
              className="mx-1 px-2 py-1.5 rounded-[10px] flex items-center gap-1 text-xs font-bold tabular-nums cursor-pointer"
              style={{
                backgroundColor: palette.fpContainerAlpha85,
                color: palette.fpOnContainer,
              }}
              title="Sleep timer"
            >
              <Icon name="timer" size={16} style={{ color: palette.fpPrimary }} />
              <span>{formatDuration(sleepTimerRemainingMs)}</span>
            </button>
          ) : (
            <button
              type="button"
              onClick={() => openDialog("sleepTimer")}
              className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} cursor-pointer`}
              style={{ color: palette.onBackground }}
              title="Sleep timer"
            >
              <Icon name="timer" size={24} />
            </button>
          )}

          <button
            type="button"
            onClick={() => setQueueDrawerOpen(true)}
            className={`w-12 h-12 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} cursor-pointer`}
            style={{ color: palette.onBackground }}
            title="Playback queue"
          >
            <Icon name="queue" size={24} />
          </button>
        </div>
      </div>

      {/* Centered Volume Row */}
      <div className="pt-1 flex items-center justify-center">
        <button
          type="button"
          onClick={() => void toggleMute()}
          className="w-[44px] flex items-center justify-end cursor-pointer"
          style={{ color: palette.onSurfaceVariant }}
          title={muted ? "Unmute" : "Mute"}
        >
          <Icon name={volumePct === 0 ? "muted" : "volume"} size={18} />
        </button>
        <div className="w-[10px]" />
        <CompactProgress
          value={effectiveVolume}
          enabled={Boolean(track) || true}
          label="Volume"
          accentColor={palette.fpPrimary}
          trackColor={palette.trackBg}
          onCommit={(f) => void setVolume(f)}
          className="w-[140px] shrink-0"
        />
        <div className="w-[10px]" />
        <span
          className="w-[44px] text-[11px] font-medium tabular-nums"
          style={{ color: palette.onBackground }}
        >
          {volumePct}%
        </span>
      </div>
    </div>
  );

  return (
    <AnimatePresence>
      {fullPlayerOpen && (
        <motion.div
          key="full-player-overlay"
          initial={{ opacity: 0, y: 24, scale: 0.985 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={{ opacity: 0, y: 18, scale: 0.985 }}
          transition={FULLPLAYER_TRANSITION}
          className="fixed inset-0 z-40 flex flex-col overflow-hidden select-none"
      style={
        {
          backgroundColor: palette.deepBg,
          color: palette.onBackground,
          "--fp-accent": palette.fpPrimary,
          "--fp-on-accent": palette.fpOnPrimary,
        } as React.CSSProperties
      }
      onClick={() => {
        if (playlistMenuOpen) setPlaylistMenuOpen(false);
      }}
    >
      <style>{`
        @keyframes fp-cover-drift {
          0% {
            transform: translate3d(-4%, -2%, 0) scale(1.68);
          }
          100% {
            transform: translate3d(4%, 2.5%, 0) scale(1.76);
          }
        }
        @keyframes fp-ellipse-1 {
          0% {
            transform: translate3d(-6%, -5%, 0) scale(1);
          }
          100% {
            transform: translate3d(6%, 5%, 0) scale(1.06);
          }
        }
        @keyframes fp-ellipse-2 {
          0% {
            transform: translate3d(6%, 4%, 0) scale(1.04);
          }
          100% {
            transform: translate3d(-6%, -4%, 0) scale(0.98);
          }
        }
        @keyframes fp-ellipse-3 {
          0% {
            transform: translate3d(-5%, 5%, 0) scale(1.02);
          }
          100% {
            transform: translate3d(5%, -5%, 0) scale(1.05);
          }
        }
      `}</style>

      {/* Multi-stop diagonal base wash */}
      <div
        className="absolute inset-0 pointer-events-none"
        style={{
          background: `linear-gradient(135deg, ${palette.diagStart} 0%, ${palette.deepBg} 50%, ${palette.diagEnd} 100%)`,
        }}
      />

      {/* Blurred, zoomed, drifting album cover texture + protective scrim (dynamic preset only) */}
      {palette.isDynamic && coverUrl && (
        <>
          <div
            className="absolute inset-[-15%] pointer-events-none blur-[96px] opacity-[0.28]"
            style={{
              backgroundImage: `url("${coverUrl}")`,
              backgroundSize: "cover",
              backgroundPosition: "center",
              animation: "fp-cover-drift 21s cubic-bezier(0.4, 0, 0.2, 1) infinite alternate",
              willChange: "transform",
            }}
          />
          <div
            className="absolute inset-0 pointer-events-none"
            style={{ background: palette.scrim }}
          />
        </>
      )}

      {/* 4 drifting elliptical ambient color washes (13s / 17s / 21s) matching FullPlayerScreen.kt */}
      <div
        className="absolute inset-[-25%] pointer-events-none"
        style={{
          background: `radial-gradient(ellipse 62% 34% at 32% 34%, ${palette.primaryWash} 0%, ${palette.primaryWashMid} 40%, transparent 72%)`,
          animation: "fp-ellipse-1 13s cubic-bezier(0.4, 0, 0.2, 1) infinite alternate",
          willChange: "transform",
        }}
      />
      <div
        className="absolute inset-[-25%] pointer-events-none"
        style={{
          background: `radial-gradient(ellipse 60% 36% at 68% 66%, ${palette.secondaryWash} 0%, ${palette.secondaryWashMid} 40%, transparent 72%)`,
          animation: "fp-ellipse-2 17s cubic-bezier(0.4, 0, 0.2, 1) infinite alternate",
          willChange: "transform",
        }}
      />
      <div
        className="absolute inset-[-25%] pointer-events-none"
        style={{
          background: `radial-gradient(ellipse 52% 32% at 64% 32%, ${palette.tertiaryWash} 0%, ${palette.tertiaryWashMid} 40%, transparent 72%)`,
          animation: "fp-ellipse-3 21s cubic-bezier(0.4, 0, 0.2, 1) infinite alternate",
          willChange: "transform",
        }}
      />
      <div
        className="absolute inset-[-25%] pointer-events-none"
        style={{
          background: `radial-gradient(ellipse 60% 30% at 36% 68%, ${palette.bridgeWash} 0%, ${palette.bridgeWashMid} 40%, transparent 72%)`,
          animation: "fp-ellipse-2 17s cubic-bezier(0.4, 0, 0.2, 1) infinite alternate-reverse",
          willChange: "transform",
        }}
      />

      {/* Foreground Content (padding = 28dp, spacedBy = 16dp) */}
      <div className="relative z-10 flex-1 min-h-0 flex flex-col p-[28px] gap-4">
        {/* Header Bar */}
        <header className="flex items-center w-full shrink-0">
          <img
            src={appIconUrl}
            alt="Umimuko Music"
            className="w-9 h-9 object-contain shrink-0"
            style={{ filter: palette.isDark ? "none" : "brightness(0)" }}
            draggable={false}
          />
          <div className="w-3" />
          <span
            className="text-sm font-bold tracking-[0.1px]"
            style={{ color: palette.fpPrimary }}
          >
            NOW PLAYING
          </span>
          <div className="flex-1" />

          <button
            type="button"
            onClick={handleToggleLyrics}
            className={`w-10 h-10 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} cursor-pointer`}
            style={{
              color: showLyrics ? palette.fpPrimary : palette.onBackground,
            }}
            title="Toggle lyrics"
            aria-label="Toggle lyrics"
          >
            <Icon name="lyrics" size={24} />
          </button>

          <div className="w-1" />

          <button
            type="button"
            onClick={handleToggleOsFullscreen}
            className={`w-10 h-10 rounded-full flex items-center justify-center ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} cursor-pointer`}
            style={{
              color: isOsFullscreen ? palette.fpPrimary : palette.onBackground,
            }}
            title={isOsFullscreen ? "Exit true fullscreen" : "Enter true fullscreen"}
            aria-label={isOsFullscreen ? "Exit true fullscreen" : "Enter true fullscreen"}
          >
            <Icon name={isOsFullscreen ? "collapse" : "expand"} size={22} />
          </button>

          <div className="w-2" />

          <button
            type="button"
            onClick={() => setFullPlayerOpen(false)}
            className={`px-3 py-2 rounded-full flex items-center gap-2 text-sm font-medium ${palette.isDark ? "hover:bg-white/10" : "hover:bg-black/10"} cursor-pointer`}
            style={{ color: palette.fpPrimary }}
          >
            <Icon name="down" size={22} />
            <span>Back</span>
          </button>
        </header>

        {/* Body */}
        {showLyrics && isWide ? (
          <div className="flex-1 min-h-0 flex items-center gap-9">
            <div
              className="flex-[1.1] min-w-0 h-full flex flex-col items-center justify-center"
            >
              <div className="flex-1 min-h-0 w-full flex items-center justify-center">
                {renderArtwork("w-[min(30vw,38vh,340px)] min-w-[100px]")}
              </div>
              <div className="h-[14px] shrink-0" />
              {renderMetadata()}
              <div className="h-[14px] shrink-0" />
              {renderScrubberAndControls()}
            </div>

            <AnimatePresence>
              <motion.div
                key="fp-lyrics-pane"
                initial={{ opacity: 0, x: 24 }}
                animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0, x: 24 }}
                transition={SPRING_PILL}
                className="flex-[1.3] min-w-0 h-full px-2"
              >
                <SpicyLyricsView
                  onBackgroundColor={palette.onBackground}
                  accentColor={palette.fpPrimary}
                />
              </motion.div>
            </AnimatePresence>
          </div>
        ) : showLyrics && !isWide ? (
          <div className="flex-1 min-h-0 flex flex-col gap-3">
            <div className="flex-1 min-h-0 px-1">
              <SpicyLyricsView
                onBackgroundColor={palette.onBackground}
                accentColor={palette.fpPrimary}
              />
            </div>
            {renderScrubberAndControls()}
          </div>
        ) : (
          <div
            className="flex-1 min-h-0 flex flex-col items-center justify-between gap-4"
          >
            <div className="flex-1 min-h-0 w-full flex items-center justify-center">
              {renderArtwork("w-[min(42vh,44vw,400px)] min-w-[100px]")}
            </div>

            {renderMetadata()}

            <div className="w-full max-w-[720px] mx-auto">
              {renderScrubberAndControls()}
            </div>
          </div>
        )}
      </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
