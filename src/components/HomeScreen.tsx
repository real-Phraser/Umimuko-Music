import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { createPortal } from "react-dom";
import { useLibraryStore } from "../store/useLibraryStore";
import { usePlayerStore } from "../store/usePlayerStore";
import { useSettingsStore } from "../store/useSettingsStore";
import type { Track } from "../types/ipc";
import { introState } from "../utils/introState";
import { ArtistNames, LibraryIndex } from "../utils/libraryIndex";
import { Artwork } from "./Artwork";
import { AutoHideListScrollbar } from "./AutoHideListScrollbar";
import { Icon } from "./Icon";

/** Cubic-bezier solver for exact Compose easing curves in rAF animations. */
function evalCubicBezier(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  t: number
): number {
  if (t <= 0) return 0;
  if (t >= 1) return 1;
  // Newton-Raphson to solve B_x(u) = t
  let u = t;
  for (let i = 0; i < 6; i++) {
    const inv = 1 - u;
    const x = 3 * inv * inv * u * x1 + 3 * inv * u * u * x2 + u * u * u;
    const dx =
      3 * inv * inv * x1 +
      6 * inv * u * (x2 - x1) +
      3 * u * u * (1 - x2);
    if (Math.abs(dx) < 1e-6) break;
    u = Math.max(0, Math.min(1, u - (x - t) / dx));
  }
  const inv = 1 - u;
  return 3 * inv * inv * u * y1 + 3 * inv * u * u * y2 + u * u * u;
}

const emphasizedDecelerate = (t: number) =>
  evalCubicBezier(0.05, 0.7, 0.1, 1.0, t);
const fastOutSlowIn = (t: number) => evalCubicBezier(0.4, 0.0, 0.2, 1.0, t);

function useIntroReady(): boolean {
  return useSyncExternalStore(
    introState.subscribe,
    () => !introState.active && !introState.heroPending
  );
}

function useEntranceProps(
  key: string,
  delayMs: number,
  animate: boolean
): { className: string; style?: React.CSSProperties; onAnimationEnd?: () => void } {
  const ready = useIntroReady();
  const alreadyPlayed = useMemo(() => {
    if (!animate) {
      introState.markEntrancePlayed(key);
      return true;
    }
    return introState.hasPlayedEntrance(key);
  }, [key, animate]);

  if (alreadyPlayed) {
    return { className: "" };
  }
  if (!ready) {
    return {
      className: "",
      style: { opacity: 0, transform: "translateY(18px)" },
    };
  }
  const clampedDelay = Math.min(700, Math.max(0, delayMs));
  return {
    className: "umimuko-entrance",
    style: { animationDelay: `${clampedDelay}ms` },
    onAnimationEnd: () => introState.markEntrancePlayed(key),
  };
}

/** Placeholder shelves shown while folders are still being restored (HomeScreen.kt HomeSkeleton). */
function HomeSkeleton() {
  return (
    <div
      className="umimuko-skeleton-pulse flex flex-col gap-7 shrink-0"
      aria-hidden="true"
    >
      {[0, 1].map((shelf) => (
        <div key={shelf} className="flex flex-col gap-3">
          <div
            className="w-[160px] h-[22px] rounded-[8px]"
            style={{ backgroundColor: "var(--surface-1)" }}
          />
          <div
            className="w-[240px] h-[14px] rounded-[8px]"
            style={{ backgroundColor: "var(--surface-1)" }}
          />
          <div className="flex items-stretch gap-3 overflow-hidden">
            {[0, 1, 2, 3, 4].map((card) => (
              <div
                key={card}
                className="w-[176px] h-[210px] rounded-[20px] shrink-0"
                style={{ backgroundColor: "var(--surface-1)" }}
              />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

/** Large "now playing" moment: fades in, holds, then folds up toward the compact card and fades out. */
function HomeHero({
  song,
  playing,
  shown,
  go,
  onSkip,
}: {
  song: Track;
  playing: boolean;
  shown: number;
  go: number;
  onSkip: () => void;
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState({ height: 600 });

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const update = () => setSize({ height: el.clientHeight || 600 });
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const shift = 70 - size.height / 2;
  const artSize = Math.max(120, Math.min(size.height * 0.5, 260));
  const scale = (0.94 + 0.06 * shown) * (1 - 0.6 * go);
  const opacity = shown * (1 - go);
  const translateY = shift * go;

  return (
    <div
      ref={containerRef}
      onClick={onSkip}
      className="absolute inset-0 z-20 flex items-center justify-center cursor-pointer select-none"
    >
      <div
        className="w-full max-w-[520px] px-6 flex flex-col items-center gap-[10px]"
        style={{
          opacity,
          transform: `translateY(${translateY}px) scale(${scale})`,
          willChange: "transform, opacity",
        }}
      >
        <div
          className="text-[12px] leading-[16px] font-medium uppercase tracking-[0.5px]"
          style={{ color: "var(--accent)" }}
        >
          {playing ? "PLAYING NOW" : "CONTINUE LISTENING"}
        </div>
        <Artwork
          artworkPath={song.artworkPath}
          accentColor={song.accentColor}
          alt={song.title}
          size="lg"
          rounded="rounded-[24px]"
          className="shrink-0"
          style={{ width: artSize, height: artSize }}
        />
        <div className="h-[6px]" />
        <div className="w-full text-[28px] leading-[36px] font-bold text-center truncate">
          {song.title}
        </div>
        <div
          className="w-full text-[16px] leading-[24px] text-center truncate"
          style={{ color: "var(--text-secondary)" }}
        >
          {ArtistNames.format(song.artist, "Unknown artist")}
        </div>
        {song.album && (
          <div
            className="w-full text-[14px] leading-[20px] text-center truncate opacity-70"
            style={{ color: "var(--text-secondary)" }}
          >
            {song.album}
          </div>
        )}
      </div>
    </div>
  );
}

interface ShelfCollection {
  id: string;
  rawId: string;
  type: "album" | "playlist";
  title: string;
  subtitle: string;
  artworkPath: string | null;
  accentColor: string | null;
  trackIds: string[];
  pinIndex: number;
  pinCount: number;
}

function ShelfCard({
  item,
  onOpen,
  entranceKey,
  entranceDelayMs,
  animateEntrance,
}: {
  item: ShelfCollection;
  onOpen: () => void;
  entranceKey: string;
  entranceDelayMs: number;
  animateEntrance: boolean;
}) {
  const [menuPos, setMenuPos] = useState<{ left: number; top: number } | null>(null);
  const moreBtnRef = useRef<HTMLButtonElement | null>(null);
  const playTrack = usePlayerStore((s) => s.playTrack);
  const enqueueTracks = usePlayerStore((s) => s.enqueueTracks);
  const toggleHomePin = useLibraryStore((s) => s.toggleHomePin);
  const moveHomePin = useLibraryStore((s) => s.moveHomePin);
  const entrance = useEntranceProps(entranceKey, entranceDelayMs, animateEntrance);
  const isPinned = item.pinIndex >= 0;

  const openMenuAt = useCallback((anchorX: number, anchorY: number) => {
    const menuWidth = 192;
    const menuHeight = isPinned ? 260 : 185;
    const left = Math.max(8, Math.min(anchorX - menuWidth, window.innerWidth - menuWidth - 8));
    const top =
      anchorY + menuHeight > window.innerHeight - 12
        ? Math.max(8, anchorY - menuHeight)
        : Math.max(8, anchorY);
    setMenuPos({ left, top });
  }, [isPinned]);

  useEffect(() => {
    if (!menuPos) return;
    const close = () => setMenuPos(null);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [menuPos]);

  return (
    <div
      onClick={onOpen}
      onContextMenu={(e) => {
        e.preventDefault();
        openMenuAt(e.clientX + 192, e.clientY);
      }}
      onAnimationEnd={entrance.onAnimationEnd}
      className={`m3-card group relative w-[176px] shrink-0 rounded-[20px] p-3 flex flex-col items-center gap-[7px] cursor-pointer ${entrance.className}`}
      style={{ backgroundColor: "var(--surface-1)", ...entrance.style }}
    >
      <div className="relative w-full h-[124px] flex items-center justify-center">
        <div className="overflow-hidden rounded-[31px]">
          <Artwork
            artworkPath={item.artworkPath}
            accentColor={item.accentColor}
            alt={item.title}
            size="lg"
            rounded="rounded-[31px]"
            className="m3-card-art !w-[124px] !h-[124px]"
          />
        </div>

        {/* Top-right more menu (HomeScreen.kt line 282: 28dp) */}
        <button
          ref={moreBtnRef}
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            if (menuPos) {
              setMenuPos(null);
            } else {
              const rect = e.currentTarget.getBoundingClientRect();
              openMenuAt(rect.right, rect.bottom + 4);
            }
          }}
          className="m3-icon-btn absolute right-0 top-0 w-7 h-7 rounded-full flex items-center justify-center cursor-pointer"
          style={{ color: "var(--text-primary)" }}
          aria-label="Options"
          title="Options"
        >
          <Icon name="more" size={20} className="relative z-10" />
        </button>

        {/* Bottom-right circular accent Play button (HomeScreen.kt line 285: 32dp) */}
        <button
          type="button"
          disabled={item.trackIds.length === 0}
          onClick={(e) => {
            e.stopPropagation();
            if (item.trackIds.length > 0) {
              void playTrack(item.trackIds[0], item.trackIds);
            }
          }}
          className="absolute right-0 bottom-0 w-8 h-8 rounded-full flex items-center justify-center shadow-md transition-transform hover:scale-105 active:scale-95 disabled:opacity-40 cursor-pointer"
          style={{
            backgroundColor: "var(--accent)",
            color: "var(--on-accent)",
          }}
          aria-label={`Play ${item.title}`}
          title="Play"
        >
          <Icon name="play" size={20} />
        </button>

        {menuPos &&
          typeof document !== "undefined" &&
          createPortal(
            <>
              <div
                className="fixed inset-0 z-50"
                onClick={(e) => {
                  e.stopPropagation();
                  setMenuPos(null);
                }}
              />
              <div
                onClick={(e) => e.stopPropagation()}
                className="m3-menu-pop fixed z-[60] w-48 py-1.5 rounded-xl shadow-2xl border"
                style={{
                  left: menuPos.left,
                  top: menuPos.top,
                  backgroundColor: "var(--surface-3)",
                  borderColor: "var(--outline)",
                  boxShadow: "var(--shadow-elevated)",
                }}
              >
                <button
                  type="button"
                  onClick={() => {
                    setMenuPos(null);
                    onOpen();
                  }}
                  className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                >
                  Open {item.type}
                </button>
                <button
                  type="button"
                  disabled={item.trackIds.length === 0}
                  onClick={() => {
                    void enqueueTracks(item.trackIds, true);
                    setMenuPos(null);
                  }}
                  className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium hover:bg-[var(--surface-variant)] disabled:opacity-38 cursor-pointer transition-colors"
                >
                  Play next
                </button>
                <button
                  type="button"
                  disabled={item.trackIds.length === 0}
                  onClick={() => {
                    void enqueueTracks(item.trackIds, false);
                    setMenuPos(null);
                  }}
                  className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium hover:bg-[var(--surface-variant)] disabled:opacity-38 cursor-pointer transition-colors"
                >
                  Add to queue
                </button>
                <button
                  type="button"
                  onClick={() => {
                    void toggleHomePin(item.type, item.rawId);
                    setMenuPos(null);
                  }}
                  className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                >
                  <Icon name={isPinned ? "unpin" : "pin"} size={18} />
                  <span>{isPinned ? "Unpin from Home" : "Pin to Home"}</span>
                </button>
                {isPinned && (
                  <>
                    <button
                      type="button"
                      disabled={item.pinIndex <= 0}
                      onClick={() => {
                        void moveHomePin(item.type, item.rawId, -1);
                        setMenuPos(null);
                      }}
                      className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium hover:bg-[var(--surface-variant)] disabled:opacity-38 cursor-pointer transition-colors"
                    >
                      Move pin left
                    </button>
                    <button
                      type="button"
                      disabled={item.pinIndex >= item.pinCount - 1}
                      onClick={() => {
                        void moveHomePin(item.type, item.rawId, 1);
                        setMenuPos(null);
                      }}
                      className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium hover:bg-[var(--surface-variant)] disabled:opacity-38 cursor-pointer transition-colors"
                    >
                      Move pin right
                    </button>
                  </>
                )}
              </div>
            </>,
            document.body
          )}
      </div>

      <div className="w-full text-[14px] leading-[20px] font-semibold text-center truncate">
        {item.title}
      </div>
      <div
        className="w-full text-[12px] leading-[16px] text-center truncate"
        style={{ color: "var(--text-secondary)" }}
      >
        {item.subtitle}
      </div>
      {isPinned && (
        <div
          className="text-[11px] leading-[16px] font-medium uppercase tracking-[0.5px] text-center"
          style={{ color: "var(--accent)" }}
        >
          PINNED
        </div>
      )}
    </div>
  );
}

function HomeShelf({
  title,
  subtitle,
  items,
  onOpenCollection,
  shelfIndex,
  entranceOver,
  onDismissEntrance,
}: {
  title: string;
  subtitle: string;
  items: ShelfCollection[];
  onOpenCollection: (item: ShelfCollection) => void;
  shelfIndex: number;
  entranceOver: boolean;
  onDismissEntrance: () => void;
}) {
  const rowRef = useRef<HTMLDivElement>(null);
  const [canScrollLeft, setCanScrollLeft] = useState(false);
  const [canScrollRight, setCanScrollRight] = useState(false);
  const headerEntrance = useEntranceProps(
    `shelf:${title}`,
    shelfIndex * 90,
    !entranceOver
  );

  const updateScrollState = useCallback(() => {
    const el = rowRef.current;
    if (!el) return;
    setCanScrollLeft(el.scrollLeft > 2);
    setCanScrollRight(el.scrollLeft + el.clientWidth < el.scrollWidth - 2);
  }, []);

  useEffect(() => {
    updateScrollState();
    const el = rowRef.current;
    if (!el) return;
    const ro = new ResizeObserver(updateScrollState);
    ro.observe(el);
    return () => ro.disconnect();
  }, [items.length, updateScrollState]);

  const scrollRow = (dir: -1 | 1) => {
    onDismissEntrance();
    const el = rowRef.current;
    if (!el) return;
    el.scrollBy({
      left: dir * Math.max(360, el.clientWidth * 0.85),
      behavior: "smooth",
    });
  };

  if (items.length === 0) return null;

  return (
    <section className="flex flex-col gap-3">
      <div
        onAnimationEnd={headerEntrance.onAnimationEnd}
        className={`flex items-center gap-[6px] ${headerEntrance.className}`}
        style={headerEntrance.style}
      >
        <div className="flex-1 min-w-0 flex flex-col gap-[3px]">
          <h2 className="text-[22px] leading-[28px] font-semibold">{title}</h2>
          <p
            className="text-[12px] leading-[16px]"
            style={{ color: "var(--text-secondary)" }}
          >
            {subtitle}
          </p>
        </div>

        {(canScrollLeft || canScrollRight) && (
          <div className="flex items-center gap-[6px] shrink-0">
            <button
              type="button"
              disabled={!canScrollLeft}
              onClick={() => scrollRow(-1)}
              aria-label={`Scroll ${title} left`}
              className="w-9 h-9 rounded-full flex items-center justify-center transition-opacity hover:opacity-90 disabled:opacity-38 cursor-pointer disabled:cursor-default"
              style={{
                backgroundColor: "var(--accent-container)",
                color: "var(--on-accent-container)",
              }}
            >
              <Icon name="back" size={20} />
            </button>
            <button
              type="button"
              disabled={!canScrollRight}
              onClick={() => scrollRow(1)}
              aria-label={`Scroll ${title} right`}
              className="w-9 h-9 rounded-full flex items-center justify-center transition-opacity hover:opacity-90 disabled:opacity-38 cursor-pointer disabled:cursor-default"
              style={{
                backgroundColor: "var(--accent-container)",
                color: "var(--on-accent-container)",
              }}
            >
              <Icon name="back" size={20} className="rotate-180" />
            </button>
          </div>
        )}
      </div>

      <div
        ref={rowRef}
        onScroll={() => {
          onDismissEntrance();
          updateScrollState();
        }}
        className="flex items-stretch gap-3 overflow-x-auto no-scrollbar pb-1"
      >
        {items.map((item, index) => (
          <ShelfCard
            key={item.id}
            item={item}
            onOpen={() => onOpenCollection(item)}
            entranceKey={`card:${title}:${item.id}`}
            entranceDelayMs={shelfIndex * 90 + 120 + index * 45}
            animateEntrance={index < 10 && !entranceOver}
          />
        ))}
      </div>
    </section>
  );
}

interface HomeScreenProps {
  canGoBack?: boolean;
  onBack?: () => void;
}

export function HomeScreen({ onBack }: HomeScreenProps) {
  const tracks = useLibraryStore((s) => s.tracks);
  const playlists = useLibraryStore((s) => s.playlists);
  const homePins = useLibraryStore((s) => s.homePins);
  const scanProgress = useLibraryStore((s) => s.scanProgress);
  const loading = useLibraryStore((s) => s.loading);

  const drillInto = useLibraryStore((s) => s.drillInto);
  const navHistory = useLibraryStore((s) => s.navHistory);
  const goBack = useLibraryStore((s) => s.goBack);
  const scanFolders = useLibraryStore((s) => s.scanFolders);
  const addFolder = useSettingsStore((s) => s.addFolder);

  const currentTrack = usePlayerStore((s) => s.playback.currentTrack);
  const status = usePlayerStore((s) => s.playback.status);
  const savedSession = usePlayerStore((s) => s.savedSession);
  const togglePlayPause = usePlayerStore((s) => s.togglePlayPause);
  const playTrack = usePlayerStore((s) => s.playTrack);
  const resumeSavedSession = usePlayerStore((s) => s.resumeSavedSession);

  const [searchOpen, setSearchOpen] = useState(false);
  const [localQuery, setLocalQuery] = useState("");
  const [entranceOver, setEntranceOver] = useState(false);
  const homeScrollRef = useRef<HTMLDivElement | null>(null);

  const isPlaying = status === "playing";
  const introReady = useIntroReady();
  const heroPending = useSyncExternalStore(
    introState.subscribe,
    () => introState.heroPending
  );
  const introActive = useSyncExternalStore(
    introState.subscribe,
    () => introState.active
  );

  const continuationTrack = useMemo(() => {
    if (currentTrack) return currentTrack;
    if (savedSession && savedSession.queueTrackIds.length > 0) {
      const idx = Math.max(
        0,
        Math.min(savedSession.currentIndex, savedSession.queueTrackIds.length - 1)
      );
      const sessionTrackId = savedSession.queueTrackIds[idx];
      const found = tracks.find((t) => t.id === sessionTrackId);
      if (found) return found;
    }
    const recent = [...tracks]
      .filter((t) => t.lastPlayedAt !== null)
      .sort((a, b) => (b.lastPlayedAt ?? 0) - (a.lastPlayedAt ?? 0));
    return recent[0] ?? tracks[0] ?? null;
  }, [currentTrack, savedSession, tracks]);

  const latestContinuationRef = useRef<Track | null>(continuationTrack);
  latestContinuationRef.current = continuationTrack;
  const latestLoadingRef = useRef(loading || scanProgress.scanning);
  latestLoadingRef.current = loading || scanProgress.scanning;

  const [heroSong, setHeroSong] = useState<Track | null>(null);
  const [heroShown, setHeroShown] = useState(0);
  const [heroGo, setHeroGo] = useState(0);
  const heroSkipRef = useRef(false);

  // Dismiss entrance animations 1600ms after content + intro are ready
  const hasContent = tracks.length > 0;
  useEffect(() => {
    if (!hasContent || !introReady) return;
    const timer = window.setTimeout(() => setEntranceOver(true), 1600);
    return () => window.clearTimeout(timer);
  }, [hasContent, introReady]);

  // Once per launch, after StartupIntro: show HomeHero, hold 2400ms (or skip on click), then fold up
  useEffect(() => {
    if (!introState.heroPending) return;
    if (introActive) return;

    let cancelled = false;
    let rafId = 0;

    const animateValue = (
      durationMs: number,
      easing: (t: number) => number,
      setter: (v: number) => void
    ) =>
      new Promise<void>((resolve) => {
        const start = performance.now();
        const tick = (now: number) => {
          if (cancelled) {
            resolve();
            return;
          }
          const t = Math.min(1, (now - start) / durationMs);
          setter(easing(t));
          if (t < 1) {
            rafId = requestAnimationFrame(tick);
          } else {
            resolve();
          }
        };
        rafId = requestAnimationFrame(tick);
      });

    const run = async () => {
      try {
        // Wait up to 4000ms for continuation track or library load completion
        const deadline = performance.now() + 4000;
        while (
          !cancelled &&
          !latestContinuationRef.current &&
          latestLoadingRef.current &&
          performance.now() < deadline
        ) {
          await new Promise((r) => setTimeout(r, 40));
        }
        if (cancelled) return;
        const song = latestContinuationRef.current;
        if (song) {
          setHeroSong(song);
          await animateValue(450, emphasizedDecelerate, setHeroShown);
          // Hold up to 2400ms or until skipped
          const holdDeadline = performance.now() + 2400;
          while (!cancelled && !heroSkipRef.current && performance.now() < holdDeadline) {
            await new Promise((r) => setTimeout(r, 30));
          }
          if (cancelled) return;
          const revealTimer = window.setTimeout(() => {
            if (!cancelled) introState.setHeroPending(false);
          }, 200);
          await animateValue(480, fastOutSlowIn, setHeroGo);
          window.clearTimeout(revealTimer);
          if (!cancelled) {
            setHeroSong(null);
          }
        }
      } finally {
        if (!cancelled) {
          introState.setHeroPending(false);
        }
      }
    };

    void run();

    return () => {
      cancelled = true;
      cancelAnimationFrame(rafId);
    };
  }, [introActive]);

  const continueEntrance = useEntranceProps("continue", 0, !entranceOver);

  // Group tracks into albums and playlists for shelves (HomeScreen.kt lines 46-59)
  const sections = useMemo(() => {
    const allAlbumsRaw = LibraryIndex.albums(tracks);
    const pinIndexMap = new Map<string, number>();
    homePins.forEach((p, idx) => {
      pinIndexMap.set(`${p.type}:${p.id}`, idx);
    });
    const pinCount = homePins.length;

    const q = localQuery.trim().toLowerCase();
    const matchesQuery = (
      title: string,
      subtitle: string,
      groupTracks: Track[]
    ) => {
      if (!q) return true;
      return (
        title.toLowerCase().includes(q) ||
        subtitle.toLowerCase().includes(q) ||
        groupTracks.some(
          (t) =>
            t.title.toLowerCase().includes(q) ||
            t.artist.toLowerCase().includes(q)
        )
      );
    };

    const allAlbums = allAlbumsRaw.filter((g) =>
      matchesQuery(g.title, g.subtitle, g.tracks)
    );

    const toAlbumShelfItem = (
      g: (typeof allAlbums)[number]
    ): ShelfCollection => ({
      id: `album:${g.id}`,
      rawId: g.id,
      type: "album",
      title: g.title,
      subtitle: g.subtitle,
      artworkPath: g.artworkPath,
      accentColor: g.accentColor,
      trackIds: g.tracks.map((t) => t.id),
      pinIndex: pinIndexMap.get(`album:${g.id}`) ?? -1,
      pinCount,
    });

    const albumById = new Map(allAlbums.map((g) => [g.id, g]));
    const playlistById = new Map(playlists.map((p) => [p.id, p]));
    const trackById = new Map(tracks.map((t) => [t.id, t]));

    const toPlaylistShelfItem = (
      pl: (typeof playlists)[number]
    ): ShelfCollection | null => {
      const plTracks = pl.trackIds
        .map((id) => trackById.get(id))
        .filter((t): t is Track => Boolean(t));
      const subtitle = `${plTracks.length} ${plTracks.length === 1 ? "track" : "tracks"}`;
      if (!matchesQuery(pl.name, subtitle, plTracks)) return null;
      return {
        id: `playlist:${pl.id}`,
        rawId: pl.id,
        type: "playlist",
        title: pl.name,
        subtitle,
        artworkPath: plTracks.find((t) => t.artworkPath)?.artworkPath ?? null,
        accentColor: plTracks.find((t) => t.accentColor)?.accentColor ?? null,
        trackIds: pl.trackIds,
        pinIndex: pinIndexMap.get(`playlist:${pl.id}`) ?? -1,
        pinCount,
      };
    };

    const pinned: ShelfCollection[] = [];
    for (const pin of homePins) {
      if (pin.type === "album") {
        const album = albumById.get(pin.id);
        if (album) pinned.push(toAlbumShelfItem(album));
      } else if (pin.type === "playlist") {
        const pl = playlistById.get(pin.id);
        if (pl) {
          const item = toPlaylistShelfItem(pl);
          if (item) pinned.push(item);
        }
      }
    }

    return {
      totalAlbums: allAlbumsRaw.length,
      pinned,
      recent: allAlbums
        .filter((g) => g.lastPlayedAt > 0)
        .sort((a, b) => b.lastPlayedAt - a.lastPlayedAt)
        .slice(0, 40)
        .map(toAlbumShelfItem),
      added: [...allAlbums]
        .sort(
          (a, b) =>
            b.latestAddedAt - a.latestAddedAt ||
            a.title.localeCompare(b.title)
        )
        .slice(0, 40)
        .map(toAlbumShelfItem),
    };
  }, [tracks, playlists, homePins, localQuery]);

  const handleAddFolder = async () => {
    try {
      const selected = await openFileDialog({
        directory: true,
        multiple: false,
      });
      if (typeof selected === "string" && selected.trim()) {
        await addFolder(selected);
        await scanFolders([selected]);
      }
    } catch {
      // ignore cancelled dialog
    }
  };

  const handleOpenCollection = (item: ShelfCollection) => {
    if (item.type === "playlist") {
      drillInto({
        activeNav: "library",
        libraryTab: "playlists",
        selectedPlaylistId: item.rawId,
        selectedAlbumId: null,
        selectedFilter: null,
        fromLabel: "Home",
      });
      return;
    }
    drillInto({
      activeNav: "library",
      libraryTab: "albums",
      selectedPlaylistId: null,
      selectedAlbumId: item.rawId,
      selectedFilter: { kind: "album", value: item.rawId },
      fromLabel: "Home",
    });
  };

  return (
    <div className="flex-1 min-h-0 flex flex-col gap-[10px]">
      {/* Content Header (LibraryPanel.kt lines 431-491) */}
      <div className="flex items-center shrink-0">
        <div className="flex items-center min-w-0 flex-1">
          {navHistory.length > 0 && (
            <button
              type="button"
              onClick={() => (onBack ? onBack() : goBack())}
              aria-label={`Back to ${navHistory[navHistory.length - 1].label}`}
              title={`Back to ${navHistory[navHistory.length - 1].label}`}
              className="m3-icon-btn w-10 h-10 rounded-full flex items-center justify-center cursor-pointer"
              style={{ color: "var(--text-primary)" }}
            >
              <Icon name="back" size={24} className="relative z-10" />
            </button>
          )}
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={() => {
              if (searchOpen) setLocalQuery("");
              setSearchOpen((v) => !v);
            }}
            aria-label={searchOpen ? "Close search" : "Open search"}
            className="m3-pill-btn w-[56px] h-[40px] rounded-full flex items-center justify-center cursor-pointer"
            style={{
              backgroundColor: "var(--accent-container)",
              color: "var(--on-accent-container)",
            }}
          >
            <Icon name="search" size={20} className="relative z-10" />
          </button>

          <button
            type="button"
            disabled={scanProgress.scanning}
            onClick={() => void handleAddFolder()}
            className="m3-pill-btn h-10 pl-[14px] pr-[18px] rounded-full text-[14px] leading-[20px] font-medium flex items-center gap-2 disabled:opacity-40 cursor-pointer"
            style={{
              backgroundColor: "var(--accent)",
              color: "var(--on-accent)",
            }}
          >
            <Icon name="folder" size={20} className="relative z-10" />
            <span className="relative z-10">Add folder</span>
          </button>
        </div>
      </div>

      {/* Expandable Search Bar (LibraryPanel.kt lines 505-523) */}
      {searchOpen && (
        <div
          className="shrink-0 flex items-center gap-3 px-4 py-3 rounded-[24px] border border-[var(--outline-strong)] focus-within:border-[var(--accent)] transition-colors"
          style={{
            backgroundColor: "var(--surface-0)",
          }}
        >
          <Icon name="search" size={20} style={{ color: "var(--text-secondary)" }} />
          <input
            type="text"
            autoFocus
            value={localQuery}
            onChange={(e) => setLocalQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setLocalQuery("");
                setSearchOpen(false);
              }
            }}
            placeholder="Search your library"
            className="bg-transparent text-sm outline-none flex-1 placeholder:text-[var(--text-muted)]"
          />
          <button
            type="button"
            onClick={() => {
              setLocalQuery("");
              setSearchOpen(false);
            }}
            aria-label="Close search"
            className="w-7 h-7 rounded-full flex items-center justify-center hover:bg-[var(--surface-variant)] cursor-pointer"
            style={{ color: "var(--text-primary)" }}
          >
            <Icon name="back" size={20} />
          </button>
        </div>
      )}

      {/* Scrollable Home Content + HomeHero launch overlay (HomeScreen.kt lines 111-175) */}
      <div className="relative flex-1 min-h-0 flex flex-col">
        <div
          ref={homeScrollRef}
          onScroll={() => setEntranceOver(true)}
          className="flex-1 min-h-0 overflow-y-auto no-scrollbar pr-3 pb-6 flex flex-col gap-6 transition-opacity duration-200"
          style={{
            opacity: heroPending ? 0 : 1,
            pointerEvents: heroPending ? "none" : "auto",
          }}
        >
          {/* PLAYING NOW / CONTINUE LISTENING hero card (HomeScreen.kt lines 116-137) */}
          {!localQuery.trim() && continuationTrack && (
            <section
              onAnimationEnd={continueEntrance.onAnimationEnd}
              className={`m3-card w-full rounded-[24px] p-5 flex items-center gap-[18px] adaptive-transition shrink-0 ${continueEntrance.className}`}
              style={{
                background:
                  "linear-gradient(90deg, color-mix(in srgb, var(--accent) 11%, var(--surface-1)) 0%, var(--surface-1) 100%)",
                ...continueEntrance.style,
              }}
            >
            <div className="overflow-hidden rounded-[20px] shrink-0">
              <Artwork
                artworkPath={continuationTrack.artworkPath}
                accentColor={continuationTrack.accentColor}
                alt={continuationTrack.title}
                size="lg"
                rounded="rounded-[20px]"
                className="m3-card-art !w-20 !h-20"
              />
            </div>

            <div className="min-w-0 flex-1 flex flex-col gap-[5px]">
              <div
                className="text-[11px] leading-[16px] font-medium uppercase tracking-[0.5px]"
                style={{ color: "var(--accent)" }}
              >
                {currentTrack && isPlaying ? "PLAYING NOW" : "CONTINUE LISTENING"}
              </div>
              <div className="text-[22px] leading-[28px] font-bold truncate">
                {continuationTrack.title}
              </div>
              <div
                className="text-[14px] leading-[20px] truncate"
                style={{ color: "var(--text-secondary)" }}
              >
                {ArtistNames.format(continuationTrack.artist, "Unknown artist")}
              </div>
              {continuationTrack.album && (
                <div
                  className="text-[12px] leading-[16px] truncate opacity-70"
                  style={{ color: "var(--text-secondary)" }}
                >
                  {continuationTrack.album}
                </div>
              )}
            </div>

            <button
              type="button"
              onClick={() => {
                if (currentTrack) {
                  void togglePlayPause();
                } else if (
                  savedSession &&
                  savedSession.queueTrackIds.includes(continuationTrack.id)
                ) {
                  void resumeSavedSession();
                } else {
                  void playTrack(continuationTrack.id);
                }
              }}
              aria-label={currentTrack && isPlaying ? "Pause" : "Play"}
              className="w-[52px] h-[52px] rounded-full flex items-center justify-center shrink-0 shadow-md transition-transform hover:scale-105 active:scale-95 cursor-pointer"
              style={{
                backgroundColor: "var(--accent)",
                color: "var(--on-accent)",
              }}
            >
              <Icon name={currentTrack && isPlaying ? "pause" : "play"} size={28} />
            </button>
          </section>
        )}

        {/* Skeleton or Empty Library Card (HomeScreen.kt lines 139-149) */}
        {(loading || scanProgress.scanning) && tracks.length === 0 ? (
          <HomeSkeleton />
        ) : (
          tracks.length === 0 && (
            <section
              className="w-full rounded-[24px] p-8 flex flex-col gap-[10px]"
              style={{ backgroundColor: "var(--surface-1)" }}
            >
              <Icon name="music" size={36} style={{ color: "var(--accent)" }} />
              <h2 className="text-[24px] leading-[32px] font-normal">
                Make yourself at home
              </h2>
              <p
                className="text-[14px] leading-[20px]"
                style={{ color: "var(--text-secondary)" }}
              >
                Add a music folder above. Your albums, recent listening and pinned
                collections will appear here.
              </p>
            </section>
          )
        )}

        {/* Shelves */}
        <HomeShelf
          title="Pinned"
          subtitle="Your favorites, within reach"
          items={sections.pinned}
          onOpenCollection={handleOpenCollection}
          shelfIndex={1}
          entranceOver={entranceOver}
          onDismissEntrance={() => setEntranceOver(true)}
        />

        <HomeShelf
          title="Recently played"
          subtitle="Pick up an album again"
          items={sections.recent}
          onOpenCollection={handleOpenCollection}
          shelfIndex={2}
          entranceOver={entranceOver}
          onDismissEntrance={() => setEntranceOver(true)}
        />

        <HomeShelf
          title="Recently added"
          subtitle="The latest albums in your library"
          items={sections.added}
          onOpenCollection={handleOpenCollection}
          shelfIndex={3}
          entranceOver={entranceOver}
          onDismissEntrance={() => setEntranceOver(true)}
        />

        {/* Pin hint (HomeScreen.kt lines 159-165) */}
        {sections.totalAlbums > 0 &&
          sections.pinned.length === 0 &&
          !localQuery.trim() && (
            <div className="w-full py-1 flex items-center gap-[10px]">
              <Icon name="pin" size={24} style={{ color: "var(--accent)" }} />
              <span
                className="text-[12px] leading-[16px]"
                style={{ color: "var(--text-secondary)" }}
              >
                Open an album or playlist and choose Pin to Home.
              </span>
            </div>
          )}

        {/* Search no results (HomeScreen.kt lines 166-168) */}
        {sections.totalAlbums > 0 &&
          sections.added.length === 0 &&
          sections.pinned.length === 0 &&
          sections.recent.length === 0 && (
            <p className="text-[14px] leading-[20px]">
              No collections match your search.
            </p>
          )}
        </div>

        <AutoHideListScrollbar scrollRef={homeScrollRef} />

        {heroSong && (
          <HomeHero
            song={heroSong}
            playing={Boolean(currentTrack && isPlaying)}
            shown={heroShown}
            go={heroGo}
            onSkip={() => {
              heroSkipRef.current = true;
            }}
          />
        )}
      </div>
    </div>
  );
}
