import { motion } from "../motion/react";
import { memo, useMemo, useRef, useState } from "react";
import { SPRING_ICON } from "../motion/presets";
import { useLibraryStore } from "../store/useLibraryStore";
import { usePlayerStore } from "../store/usePlayerStore";
import type { Track } from "../types/ipc";
import { formatDuration } from "../utils/format";
import { ArtistNames } from "../utils/libraryIndex";
import { Artwork } from "./Artwork";
import {
  ContextMenu,
  type ContextMenuAnchor,
  type ContextMenuEntry,
} from "./ContextMenu";
import { Icon } from "./Icon";

interface TrackRowProps {
  track: Track;
  index: number;
  queueIds?: string[];
  showAlbum?: boolean;
  openUpward?: boolean;
  onMenuOpenChange?: (open: boolean) => void;
  onOpenAlbum?: (album: string) => void;
  onOpenArtist?: (artist: string) => void;
  onRemoveFromPlaylist?: () => void;
}

export const TrackRow = memo(function TrackRow({
  track,
  queueIds,
  showAlbum = true,
  onMenuOpenChange,
  onOpenAlbum,
  onOpenArtist,
  onRemoveFromPlaylist,
}: TrackRowProps) {
  const [menuAnchor, setMenuAnchorState] = useState<ContextMenuAnchor | null>(null);
  const moreBtnRef = useRef<HTMLButtonElement | null>(null);

  const setMenuAnchor = (next: ContextMenuAnchor | null) => {
    setMenuAnchorState((prev) => {
      if (Boolean(prev) !== Boolean(next)) {
        onMenuOpenChange?.(Boolean(next));
      }
      return next;
    });
  };

  const isActive = usePlayerStore((s) => s.playback.currentTrackId === track.id);
  const isPlaying = usePlayerStore(
    (s) => s.playback.currentTrackId === track.id && s.playback.status === "playing"
  );
  const playTrack = usePlayerStore((s) => s.playTrack);
  const togglePlayPause = usePlayerStore((s) => s.togglePlayPause);
  const enqueueTracks = usePlayerStore((s) => s.enqueueTracks);

  const isPinned = useLibraryStore((s) => s.pinnedTrackIds.includes(track.id));
  const toggleLike = useLibraryStore((s) => s.toggleLike);
  const togglePin = useLibraryStore((s) => s.togglePin);
  const openTagEditor = useLibraryStore((s) => s.openTagEditor);
  const openPlaylistPicker = useLibraryStore((s) => s.openPlaylistPicker);

  const handlePlay = () => {
    if (isActive) {
      void togglePlayPause();
    } else {
      void playTrack(track.id, queueIds);
    }
  };

  const splitArtists = useMemo(
    () => ArtistNames.split(track.artist),
    [track.artist]
  );

  const menuEntries = useMemo<ContextMenuEntry[]>(() => {
    const list: ContextMenuEntry[] = [
      {
        id: "play-next",
        label: "Play next",
        icon: "next",
        onSelect: () => void enqueueTracks([track.id], true),
      },
      {
        id: "add-queue",
        label: "Add to queue",
        icon: "queue",
        onSelect: () => void enqueueTracks([track.id], false),
      },
      {
        id: "add-playlist",
        label: "Add to playlist",
        icon: "playlist_add",
        onSelect: () => openPlaylistPicker([track.id]),
      },
      {
        id: "pin",
        label: isPinned ? "Unpin from Home" : "Pin to Home",
        icon: isPinned ? "unpin" : "pin",
        onSelect: () => void togglePin(track.id),
      },
      { type: "divider", id: "div-meta" },
      {
        id: "edit-tags",
        label: "Edit tags",
        icon: "info",
        onSelect: () => openTagEditor(track),
      },
    ];

    if (onOpenAlbum) {
      const albumTitle = track.album || "Unknown album";
      list.push({
        id: "open-album",
        label: `Go to album: ${albumTitle}`,
        icon: "album",
        onSelect: () => onOpenAlbum(albumTitle),
      });
    }

    if (onOpenArtist) {
      const artistTargets =
        splitArtists.length > 0 ? splitArtists : ["Unknown artist"];
      for (const artistName of artistTargets) {
        list.push({
          id: `open-artist:${artistName}`,
          label: `Go to artist: ${artistName}`,
          icon: "artist",
          onSelect: () => onOpenArtist(artistName),
        });
      }
    }

    if (onRemoveFromPlaylist) {
      list.push(
        { type: "divider", id: "div-remove" },
        {
          id: "remove-playlist",
          label: "Remove from playlist",
          icon: "remove",
          danger: true,
          onSelect: onRemoveFromPlaylist,
        }
      );
    }

    return list;
  }, [
    enqueueTracks,
    track,
    openPlaylistPicker,
    isPinned,
    togglePin,
    openTagEditor,
    onOpenAlbum,
    onOpenArtist,
    splitArtists,
    onRemoveFromPlaylist,
  ]);

  return (
    <div
      onClick={handlePlay}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
        setMenuAnchor({ kind: "point", x: e.clientX, y: e.clientY });
      }}
      className="m3-track-row group relative flex items-center gap-3 p-[10px] rounded-[16px] cursor-pointer"
      style={{
        backgroundColor: isActive ? "var(--accent-container)" : "var(--surface-1)",
      }}
    >
      {/* 44dp Artwork with 11dp radius (Artwork.kt) */}
      <Artwork
        artworkPath={track.artworkPath}
        accentColor={track.accentColor}
        alt={track.title}
        size="sm"
        rounded="rounded-[11px]"
        className="!w-[44px] !h-[44px]"
      />

      {/* Title, Artist · Album, Duration (LibraryPanel.kt lines 880-888) */}
      <div className="m3-track-row-inner min-w-0 flex-1 flex flex-col gap-[2px]">
        <div
          className="text-[16px] leading-[24px] font-semibold truncate"
          style={{ color: isActive ? "var(--accent)" : "var(--text-primary)" }}
        >
          {track.title}
        </div>
        <div
          className="text-[11px] leading-[16px] font-normal truncate"
          style={{ color: "var(--text-secondary)" }}
        >
          <span>{ArtistNames.format(track.artist, "Local audio")}</span>
          {showAlbum && track.album && (
            <>
              <span className="mx-2 opacity-62">·</span>
              <span className="opacity-62">{track.album}</span>
            </>
          )}
        </div>
        {track.durationMs > 0 && (
          <div
            className="text-[11px] leading-[16px] tabular-nums opacity-80"
            style={{ color: "var(--text-secondary)" }}
          >
            {formatDuration(track.durationMs)}
          </div>
        )}
      </div>

      {/* Active playback glyph (LibraryPanel.kt line 889) */}
      {isActive &&
        (isPlaying ? (
          <div
            className="flex items-end gap-[3px] h-4 px-1"
            aria-label="Playing"
            style={{ color: "var(--accent)" }}
          >
            <span
              className="m3-eq-bar w-[3px] h-3.5 rounded-full"
              style={{ backgroundColor: "currentColor", animationDelay: "0ms" }}
            />
            <span
              className="m3-eq-bar w-[3px] h-4 rounded-full"
              style={{ backgroundColor: "currentColor", animationDelay: "180ms" }}
            />
            <span
              className="m3-eq-bar w-[3px] h-3 rounded-full"
              style={{ backgroundColor: "currentColor", animationDelay: "340ms" }}
            />
          </div>
        ) : (
          <Icon
            name="pause"
            size={24}
            style={{ color: "var(--accent)" }}
          />
        ))}

      {/* Right actions: Heart + More menu (LibraryPanel.kt lines 890-912) */}
      <div
        className="flex items-center shrink-0"
        onClick={(e) => e.stopPropagation()}
      >
        <button
          type="button"
          onClick={() => void toggleLike(track.id)}
          className="m3-icon-btn w-10 h-10 rounded-full flex items-center justify-center cursor-pointer"
          style={{
            color: track.liked ? "var(--accent)" : "var(--text-primary)",
          }}
          aria-label={track.liked ? `Unlike ${track.title}` : `Like ${track.title}`}
          title={track.liked ? "Unlike" : "Like"}
        >
          <motion.span
            key={track.liked ? "liked" : "unliked"}
            initial={{ scale: 0.78 }}
            animate={{ scale: 1 }}
            transition={SPRING_ICON}
            className="relative z-10 inline-flex"
          >
            <Icon name={track.liked ? "heart" : "liked"} size={24} />
          </motion.span>
        </button>

        <button
          ref={moreBtnRef}
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            if (menuAnchor) {
              setMenuAnchor(null);
            } else {
              setMenuAnchor({
                kind: "rect",
                rect: e.currentTarget.getBoundingClientRect(),
                align: "right",
              });
            }
          }}
          className="m3-icon-btn w-10 h-10 rounded-full flex items-center justify-center cursor-pointer"
          style={{ color: "var(--text-primary)" }}
          aria-label="Track options"
          title="Track options"
        >
          <Icon name="more" size={24} className="relative z-10" />
        </button>

        <ContextMenu
          anchor={menuAnchor}
          entries={menuEntries}
          onClose={() => setMenuAnchor(null)}
          triggerRef={moreBtnRef}
          ariaLabel={`Options for ${track.title}`}
        />
      </div>
    </div>
  );
});
