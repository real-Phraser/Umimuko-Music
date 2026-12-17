import { motion } from "../motion/react";
import { memo, useState } from "react";
import { SPRING_ICON } from "../motion/presets";
import { useLibraryStore } from "../store/useLibraryStore";
import { usePlayerStore } from "../store/usePlayerStore";
import type { Playlist, Track } from "../types/ipc";
import { formatDuration } from "../utils/format";
import { Artwork } from "./Artwork";
import { Icon } from "./Icon";

const EMPTY_PLAYLISTS: Playlist[] = [];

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
  openUpward = false,
  onMenuOpenChange,
  onOpenAlbum,
  onOpenArtist,
  onRemoveFromPlaylist,
}: TrackRowProps) {
  const [menuOpen, setMenuOpenState] = useState(false);
  const [addPlaylistOpen, setAddPlaylistOpen] = useState(false);
  const [newPlaylistOpen, setNewPlaylistOpen] = useState(false);
  const [newPlaylistName, setNewPlaylistName] = useState("");

  const setMenuOpen = (next: boolean | ((prev: boolean) => boolean)) => {
    setMenuOpenState((prev) => {
      const resolved = typeof next === "function" ? next(prev) : next;
      if (resolved !== prev) {
        onMenuOpenChange?.(resolved);
      }
      return resolved;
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
  const playlists = useLibraryStore((s) => (addPlaylistOpen ? s.playlists : EMPTY_PLAYLISTS));
  const toggleLike = useLibraryStore((s) => s.toggleLike);
  const togglePin = useLibraryStore((s) => s.togglePin);
  const createPlaylist = useLibraryStore((s) => s.createPlaylist);
  const addTrackToPlaylist = useLibraryStore((s) => s.addTrackToPlaylist);
  const openTagEditor = useLibraryStore((s) => s.openTagEditor);

  const handlePlay = () => {
    if (isActive) {
      void togglePlayPause();
    } else {
      void playTrack(track.id, queueIds);
    }
  };

  return (
    <>
      <div
        onClick={handlePlay}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenuOpen(true);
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
            <span>{track.artist || "Local audio"}</span>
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

          <div className="relative">
            <button
              type="button"
              onClick={() => setMenuOpen((v) => !v)}
              className="m3-icon-btn w-10 h-10 rounded-full flex items-center justify-center cursor-pointer"
              style={{ color: "var(--text-primary)" }}
              aria-label="Track options"
              title="Track options"
            >
              <Icon name="more" size={24} />
            </button>

            {menuOpen && (
              <>
                <div
                  className="fixed inset-0 z-30"
                  onClick={() => setMenuOpen(false)}
                />
                <div
                  className={`m3-menu-pop absolute right-0 ${
                    openUpward ? "bottom-10" : "top-10"
                  } z-40 w-60 py-1.5 rounded-xl shadow-2xl border`}
                  style={{
                    backgroundColor: "var(--surface-3)",
                    borderColor: "var(--outline)",
                    boxShadow: "var(--shadow-elevated)",
                  }}
                >
                  <button
                    type="button"
                    onClick={() => {
                      void enqueueTracks([track.id], true);
                      setMenuOpen(false);
                    }}
                    className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                  >
                    <Icon name="next" size={18} />
                    <span>Play next</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      void enqueueTracks([track.id], false);
                      setMenuOpen(false);
                    }}
                    className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                  >
                    <Icon name="queue" size={18} />
                    <span>Add to queue</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setMenuOpen(false);
                      setAddPlaylistOpen(true);
                    }}
                    className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                  >
                    <Icon name="playlist_add" size={18} />
                    <span>Add to playlist</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      void togglePin(track.id);
                      setMenuOpen(false);
                    }}
                    className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                  >
                    <Icon name={isPinned ? "unpin" : "pin"} size={18} />
                    <span>{isPinned ? "Unpin from Home" : "Pin to Home"}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      openTagEditor(track);
                      setMenuOpen(false);
                    }}
                    className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                  >
                    <Icon name="info" size={18} />
                    <span>Edit tags</span>
                  </button>
                  {onOpenAlbum && (
                    <button
                      type="button"
                      onClick={() => {
                        onOpenAlbum(track.album || "Unknown Album");
                        setMenuOpen(false);
                      }}
                      className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                    >
                      <Icon name="album" size={18} />
                      <span className="truncate">
                        Go to album: {track.album || "Unknown album"}
                      </span>
                    </button>
                  )}
                  {onOpenArtist && (
                    <button
                      type="button"
                      onClick={() => {
                        onOpenArtist(track.artist || "Unknown Artist");
                        setMenuOpen(false);
                      }}
                      className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                    >
                      <Icon name="artist" size={18} />
                      <span className="truncate">
                        Go to artist: {track.artist || "Unknown artist"}
                      </span>
                    </button>
                  )}
                  {onRemoveFromPlaylist && (
                    <button
                      type="button"
                      onClick={() => {
                        onRemoveFromPlaylist();
                        setMenuOpen(false);
                      }}
                      className="w-full px-3.5 py-2.5 text-left text-[13px] leading-[18px] font-medium flex items-center gap-3 hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                      style={{ color: "var(--danger)" }}
                    >
                      <Icon name="remove" size={18} />
                      <span>Remove from playlist</span>
                    </button>
                  )}
                </div>
              </>
            )}
          </div>
        </div>
      </div>

      {/* Add to playlist modal (LibraryPanel.kt lines 708-721) */}
      {addPlaylistOpen && !newPlaylistOpen && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-6 bg-black/55 backdrop-blur-[2px]"
          onClick={(e) => e.stopPropagation()}
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) setAddPlaylistOpen(false);
          }}
        >
          <div
            className="w-full max-w-[400px] p-6 rounded-[28px] flex flex-col gap-[18px] shadow-2xl"
            style={{
              backgroundColor: "var(--surface-2)",
              border: "1px solid var(--outline)",
            }}
          >
            <h2 className="text-[22px] leading-[28px] font-normal">
              Add to playlist
            </h2>

            <div className="max-h-[280px] overflow-y-auto flex flex-col gap-1">
              {playlists.length === 0 ? (
                <p className="text-sm" style={{ color: "var(--text-secondary)" }}>
                  Create a playlist first.
                </p>
              ) : (
                playlists.map((pl) => {
                  const alreadyIn = pl.trackIds.includes(track.id);
                  return (
                    <button
                      key={pl.id}
                      type="button"
                      disabled={alreadyIn}
                      onClick={async () => {
                        await addTrackToPlaylist(pl.id, track.id);
                        setAddPlaylistOpen(false);
                      }}
                      className="w-full h-10 px-3.5 rounded-full text-left text-sm font-medium hover:bg-[var(--surface-variant)] disabled:opacity-45 cursor-pointer transition-colors truncate"
                      style={{ color: "var(--accent)" }}
                    >
                      {pl.name}
                      {alreadyIn ? " · Added" : ""}
                    </button>
                  );
                })
              )}
            </div>

            <div className="flex items-center justify-end gap-2">
              <button
                type="button"
                onClick={() => setAddPlaylistOpen(false)}
                className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                style={{ color: "var(--accent)" }}
              >
                Close
              </button>
              <button
                type="button"
                onClick={() => {
                  setNewPlaylistName("");
                  setNewPlaylistOpen(true);
                }}
                className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                style={{ color: "var(--accent)" }}
              >
                New playlist
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Inline New Playlist modal from Add to playlist */}
      {newPlaylistOpen && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-6 bg-black/55 backdrop-blur-[2px]"
          onClick={(e) => e.stopPropagation()}
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) setNewPlaylistOpen(false);
          }}
        >
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              const trimmed = newPlaylistName.trim();
              if (!trimmed) return;
              await createPlaylist(trimmed, [track.id]);
              setNewPlaylistOpen(false);
              setAddPlaylistOpen(false);
            }}
            className="w-full max-w-[400px] p-6 rounded-[28px] flex flex-col gap-[18px] shadow-2xl"
            style={{
              backgroundColor: "var(--surface-2)",
              border: "1px solid var(--outline)",
            }}
          >
            <h2 className="text-[22px] leading-[28px] font-normal">
              New playlist
            </h2>
            <label className="block space-y-1">
              <span className="text-xs font-medium" style={{ color: "var(--text-secondary)" }}>
                Playlist name
              </span>
              <input
                type="text"
                autoFocus
                value={newPlaylistName}
                onChange={(e) => setNewPlaylistName(e.target.value)}
                placeholder="Playlist name"
                className="w-full px-3.5 py-2.5 rounded-xl text-sm outline-none border border-[var(--outline-strong)] focus:border-[var(--accent)] transition-colors"
                style={{
                  backgroundColor: "var(--surface-1)",
                }}
              />
            </label>
            <div className="flex items-center justify-end gap-2">
              <button
                type="button"
                onClick={() => setNewPlaylistOpen(false)}
                className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                style={{ color: "var(--accent)" }}
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={!newPlaylistName.trim()}
                className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--surface-variant)] disabled:opacity-40 cursor-pointer transition-colors"
                style={{ color: "var(--accent)" }}
              >
                Save
              </button>
            </div>
          </form>
        </div>
      )}
    </>
  );
});
