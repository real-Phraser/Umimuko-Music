import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { SPRING_DIALOG } from "../../motion/presets";
import { AnimatePresence, motion } from "../../motion/react";
import { useLibraryStore } from "../../store/useLibraryStore";
import { countLabel } from "../../utils/libraryIndex";
import { Icon } from "../Icon";

export function AddToPlaylistDialog() {
  const trackIds = useLibraryStore((s) => s.playlistPickerTrackIds);
  const playlists = useLibraryStore((s) => s.playlists);
  const createPlaylist = useLibraryStore((s) => s.createPlaylist);
  const addTracksToPlaylist = useLibraryStore((s) => s.addTracksToPlaylist);
  const openPlaylistPicker = useLibraryStore((s) => s.openPlaylistPicker);

  const [newPlaylistName, setNewPlaylistName] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const open = Boolean(trackIds && trackIds.length > 0);

  useEffect(() => {
    if (!open) {
      setNewPlaylistName("");
      setSubmitting(false);
      return;
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        openPlaylistPicker(null);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open, openPlaylistPicker]);

  if (typeof document === "undefined") return null;

  return createPortal(
    <AnimatePresence>
      {open && trackIds && (
        <motion.div
          key="add-to-playlist-backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.16 }}
          className="fixed inset-0 z-[105] flex items-center justify-center p-6 bg-black/55 backdrop-blur-[2px]"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) {
              openPlaylistPicker(null);
            }
          }}
        >
          <motion.div
            key="add-to-playlist-card"
            initial={{ opacity: 0, scale: 0.94, y: 10 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.95, y: 6 }}
            transition={SPRING_DIALOG}
            className="w-full max-w-[400px] p-6 rounded-[24px] flex flex-col gap-4 border select-none"
            style={{
              backgroundColor: "var(--surface-2)",
              borderColor: "var(--outline-strong)",
              color: "var(--text-primary)",
              boxShadow: "var(--shadow-elevated)",
            }}
          >
            <div className="flex items-center justify-between gap-2">
              <div className="min-w-0">
                <h2 className="text-[20px] leading-[26px] font-semibold truncate">
                  Add to playlist
                </h2>
                {trackIds.length > 1 && (
                  <p
                    className="text-xs mt-0.5"
                    style={{ color: "var(--text-secondary)" }}
                  >
                    {countLabel(trackIds.length, "track")} selected
                  </p>
                )}
              </div>
              <button
                type="button"
                onClick={() => openPlaylistPicker(null)}
                className="m3-icon-btn w-8 h-8 rounded-full flex items-center justify-center cursor-pointer"
                style={{ color: "var(--text-primary)" }}
                aria-label="Close"
                title="Close"
              >
                <Icon name="close" size={18} className="relative z-10" />
              </button>
            </div>

            <div className="max-h-60 overflow-y-auto flex flex-col gap-1 pr-0.5">
              {playlists.length === 0 ? (
                <div
                  className="py-5 text-center text-sm"
                  style={{ color: "var(--text-secondary)" }}
                >
                  No playlists yet. Create one below.
                </div>
              ) : (
                playlists.map((pl) => {
                  const allAlreadyIn = trackIds.every((id) =>
                    pl.trackIds.includes(id)
                  );
                  return (
                    <button
                      key={pl.id}
                      type="button"
                      disabled={allAlreadyIn || submitting}
                      onClick={async () => {
                        setSubmitting(true);
                        try {
                          await addTracksToPlaylist(pl.id, trackIds);
                          openPlaylistPicker(null);
                        } finally {
                          setSubmitting(false);
                        }
                      }}
                      className="w-full px-3.5 py-2.5 rounded-xl text-left text-[13px] leading-[18px] flex items-center justify-between gap-2 hover:bg-[var(--surface-variant)] disabled:opacity-50 cursor-pointer transition-colors"
                    >
                      <span className="flex items-center gap-2.5 min-w-0">
                        <Icon
                          name="playlist"
                          size={18}
                          className="shrink-0"
                          style={{
                            color: allAlreadyIn
                              ? "var(--accent)"
                              : "var(--text-secondary)",
                          }}
                        />
                        <span className="truncate font-medium">{pl.name}</span>
                      </span>
                      <span
                        className="text-xs shrink-0"
                        style={{
                          color: allAlreadyIn
                            ? "var(--accent)"
                            : "var(--text-secondary)",
                        }}
                      >
                        {allAlreadyIn
                          ? "Added"
                          : countLabel(pl.trackIds.length, "track")}
                      </span>
                    </button>
                  );
                })
              )}
            </div>

            <form
              onSubmit={async (e) => {
                e.preventDefault();
                const trimmed = newPlaylistName.trim();
                if (!trimmed || submitting) return;
                setSubmitting(true);
                try {
                  await createPlaylist(trimmed, trackIds);
                  setNewPlaylistName("");
                  openPlaylistPicker(null);
                } finally {
                  setSubmitting(false);
                }
              }}
              className="flex items-center gap-2 pt-3 border-t"
              style={{ borderColor: "var(--outline)" }}
            >
              <input
                type="text"
                value={newPlaylistName}
                onChange={(e) => setNewPlaylistName(e.target.value)}
                placeholder="New playlist name…"
                className="flex-1 min-w-0 px-3.5 py-2 rounded-xl text-sm outline-none border border-[var(--outline-strong)] focus:border-[var(--accent)] transition-colors"
                style={{
                  backgroundColor: "var(--surface-1)",
                  color: "var(--text-primary)",
                }}
              />
              <button
                type="submit"
                disabled={!newPlaylistName.trim() || submitting}
                className="m3-pill-btn h-9 px-4 rounded-full text-sm font-medium disabled:opacity-40 cursor-pointer shrink-0"
                style={{
                  backgroundColor: "var(--accent)",
                  color: "var(--on-accent)",
                }}
              >
                <span className="relative z-10">Create</span>
              </button>
            </form>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body
  );
}
