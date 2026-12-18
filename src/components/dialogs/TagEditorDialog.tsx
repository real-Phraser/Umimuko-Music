import { useEffect, useRef, useState } from "react";
import { api, resolveArtworkUrl } from "../../api/tauri";
import { useLibraryStore } from "../../store/useLibraryStore";
import { ArtistNames } from "../../utils/libraryIndex";
import { Icon } from "../Icon";
import { DialogShell } from "./DialogShell";

function M3OutlinedField({
  label,
  value,
  onChange,
  numeric = false,
  className = "",
}: {
  label: string;
  value: string;
  onChange: (next: string) => void;
  numeric?: boolean;
  className?: string;
}) {
  return (
    <label className={`block space-y-1 ${className}`}>
      <span className="text-xs font-medium" style={{ color: "var(--text-secondary)" }}>
        {label}
      </span>
      <input
        type="text"
        inputMode={numeric ? "numeric" : "text"}
        value={value}
        onChange={(e) =>
          onChange(numeric ? e.target.value.replace(/\D/g, "") : e.target.value)
        }
        className="w-full px-3.5 py-2.5 rounded-xl text-sm outline-none border border-[var(--outline-strong)] focus:border-[var(--accent)] transition-colors"
        style={{ backgroundColor: "var(--surface-0)" }}
      />
    </label>
  );
}

export function TagEditorDialog() {
  const track = useLibraryStore((s) => s.tagEditorTrack);
  const openTagEditor = useLibraryStore((s) => s.openTagEditor);
  const updateTags = useLibraryStore((s) => s.updateTags);

  const [title, setTitle] = useState("");
  const [artist, setArtist] = useState("");
  const [album, setAlbum] = useState("");
  const [albumArtist, setAlbumArtist] = useState("");
  const [genre, setGenre] = useState("");
  const [year, setYear] = useState("");
  const [trackNum, setTrackNum] = useState("");
  const [discNum, setDiscNum] = useState("");
  const [lyrics, setLyrics] = useState("");
  const [previewCoverUrl, setPreviewCoverUrl] = useState<string | null>(null);
  const [fetchedCoverBase64, setFetchedCoverBase64] = useState<string | null>(null);
  const [fetchingCover, setFetchingCover] = useState(false);
  const [saving, setSaving] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [isError, setIsError] = useState(false);

  useEffect(() => {
    if (!track) return;
    setTitle(track.title);
    setArtist(track.artist);
    setAlbum(track.album);
    setAlbumArtist(track.albumArtist);
    setGenre(track.genre);
    setYear(track.year !== null && track.year > 0 ? String(track.year) : "");
    setTrackNum(track.trackNum !== null && track.trackNum > 0 ? String(track.trackNum) : "");
    setDiscNum(track.discNum !== null && track.discNum > 0 ? String(track.discNum) : "");
    setLyrics("");
    setPreviewCoverUrl(resolveArtworkUrl(track.artworkPath));
    setFetchedCoverBase64(null);
    setFetchingCover(false);
    setStatusMessage(null);
    setIsError(false);

    let cancelled = false;
    void api
      .getTrackTags(track.id)
      .then((tags) => {
        if (cancelled) return;
        setDiscNum(tags.discNum !== null && tags.discNum > 0 ? String(tags.discNum) : "");
        setLyrics(tags.lyrics || "");
        if (tags.artworkPath) {
          setPreviewCoverUrl(resolveArtworkUrl(tags.artworkPath));
        }
      })
      .catch(() => {
        // Fallback to track summary fields
      });

    return () => {
      cancelled = true;
    };
  }, [track]);

  const lastTrackRef = useRef(track);
  if (track) {
    lastTrackRef.current = track;
  }
  const displayTrack = track ?? lastTrackRef.current;

  if (!displayTrack) return null;

  const ext = displayTrack.path.split(".").pop()?.toUpperCase() || "AUDIO";
  const coverUrl = previewCoverUrl ?? resolveArtworkUrl(displayTrack.artworkPath);

  const handleAutoFetchCover = async () => {
    setFetchingCover(true);
    setStatusMessage("Searching iTunes, Deezer & MusicBrainz for cover art...");
    setIsError(false);
    try {
      const res = await api.fetchCoverArt(artist.trim(), album.trim(), title.trim());
      setFetchedCoverBase64(res.imageBase64);
      setPreviewCoverUrl(`data:image/jpeg;base64,${res.imageBase64}`);
      setStatusMessage(`Cover art fetched from ${res.source}. Click Save Changes to embed.`);
      setIsError(false);
    } catch (err) {
      setStatusMessage(
        err instanceof Error ? err.message : "Could not find matching cover art."
      );
      setIsError(true);
    } finally {
      setFetchingCover(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!title.trim()) return;
    setSaving(true);
    setStatusMessage("Writing ID3 / metadata tags safely...");
    setIsError(false);
    try {
      await updateTags({
        trackId: displayTrack.id,
        title: title.trim(),
        artist: artist.trim() || "Unknown Artist",
        album: album.trim() || "Unknown Album",
        albumArtist: albumArtist.trim(),
        genre: genre.trim(),
        year: year.trim() ? Number(year) : null,
        trackNum: trackNum.trim() ? Number(trackNum) : null,
        discNum: discNum.trim() ? Number(discNum) : null,
        lyrics: lyrics.trim(),
        coverArtBase64: fetchedCoverBase64,
      });
    } catch {
      setStatusMessage("Failed writing tags to file. Please check file permissions.");
      setIsError(true);
    } finally {
      setSaving(false);
    }
  };

  return (
    <DialogShell
      open={Boolean(track)}
      title="Edit Track Tags"
      subtitle={displayTrack.path}
      onClose={() => openTagEditor(null)}
      maxWidth="max-w-[760px]"
      headerRight={
        <span
          className="px-2.5 py-1 rounded-[8px] text-xs font-medium"
          style={{
            backgroundColor: "var(--accent-container)",
            color: "var(--accent)",
          }}
        >
          {ext}
        </span>
      }
    >
      <form onSubmit={handleSubmit} className="space-y-4">
        {/* Cover Artwork Header matching TagEditorDialog.kt */}
        <div className="flex items-center gap-5">
          <div
            className="w-[100px] h-[100px] shrink-0 overflow-hidden flex items-center justify-center"
            style={{
              borderRadius: "25%",
              backgroundColor: "rgba(var(--accent-rgb), 0.18)",
            }}
          >
            {coverUrl ? (
              <img
                src={coverUrl}
                alt={displayTrack.title}
                className="w-full h-full object-cover"
                draggable={false}
              />
            ) : (
              <Icon name="music" size={32} style={{ color: "var(--accent)" }} />
            )}
          </div>
          <div className="min-w-0 flex-1 space-y-2">
            <div className="text-sm font-semibold">Cover Artwork</div>
            <div className="text-xs truncate" style={{ color: "var(--text-secondary)" }}>
              {ArtistNames.format(displayTrack.artist, "Unknown artist")} · {displayTrack.album}
            </div>
            <button
              type="button"
              disabled={fetchingCover || saving}
              onClick={() => void handleAutoFetchCover()}
              className="h-9 px-3.5 rounded-full text-xs font-medium inline-flex items-center gap-2 cursor-pointer disabled:opacity-45 transition-colors hover:opacity-90"
              style={{
                backgroundColor: "var(--accent-container)",
                color: "var(--on-accent-container)",
              }}
            >
              {fetchingCover && (
                <span
                  className="w-3.5 h-3.5 rounded-full border-2 border-t-transparent animate-spin"
                  style={{
                    borderColor: "var(--on-accent-container)",
                    borderTopColor: "transparent",
                  }}
                />
              )}
              <span>{fetchingCover ? "Fetching..." : "Auto-Fetch Artwork"}</span>
            </button>
          </div>
        </div>

        {statusMessage && (
          <div
            className="text-xs font-medium"
            style={{ color: isError ? "var(--danger)" : "var(--accent)" }}
          >
            {statusMessage}
          </div>
        )}

        <div className="h-px" style={{ backgroundColor: "var(--outline)" }} />

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <M3OutlinedField
            label="Title"
            value={title}
            onChange={setTitle}
            className="sm:col-span-2"
          />
          <M3OutlinedField label="Artist" value={artist} onChange={setArtist} />
          <M3OutlinedField
            label="Album Artist"
            value={albumArtist}
            onChange={setAlbumArtist}
          />
          <M3OutlinedField
            label="Album"
            value={album}
            onChange={setAlbum}
            className="sm:col-span-2"
          />
          <M3OutlinedField
            label="Release Year"
            value={year}
            onChange={setYear}
            numeric
          />
          <M3OutlinedField label="Genre" value={genre} onChange={setGenre} />
          <M3OutlinedField
            label="Track #"
            value={trackNum}
            onChange={setTrackNum}
            numeric
          />
          <M3OutlinedField
            label="Disc #"
            value={discNum}
            onChange={setDiscNum}
            numeric
          />
        </div>

        <label className="block space-y-1">
          <span className="text-xs font-medium" style={{ color: "var(--text-secondary)" }}>
            Lyrics (Plain or LRC)
          </span>
          <textarea
            value={lyrics}
            onChange={(e) => setLyrics(e.target.value)}
            rows={4}
            placeholder="Paste plain or synced [mm:ss.xx] LRC lyrics..."
            className="w-full px-3.5 py-2.5 rounded-xl text-sm outline-none border border-[var(--outline-strong)] focus:border-[var(--accent)] transition-colors resize-y min-h-[96px]"
            style={{ backgroundColor: "var(--surface-0)" }}
          />
        </label>

        <div className="pt-2 flex justify-end gap-3">
          <button
            type="button"
            disabled={saving}
            onClick={() => openTagEditor(null)}
            className="h-10 px-4 rounded-full text-sm font-medium cursor-pointer hover:bg-[var(--surface-variant)] transition-colors"
            style={{ color: "var(--accent)" }}
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={saving || !title.trim()}
            className="h-10 px-5 rounded-full text-sm font-medium cursor-pointer disabled:opacity-45 transition-opacity hover:opacity-90"
            style={{
              backgroundColor: "var(--accent)",
              color: "var(--on-accent)",
            }}
          >
            {saving ? "Saving..." : "Save Changes"}
          </button>
        </div>
      </form>
    </DialogShell>
  );
}
