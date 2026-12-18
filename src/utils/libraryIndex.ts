import type { Track } from "../types/ipc";

const SINGLE_ARTISTS = new Set([
  "tyler, the creator",
  "earth, wind & fire",
  "earth & fire",
  "panic! at the disco",
]);

export const ArtistNames = {
  key(name: string): string {
    return name.trim().normalize("NFKC").toLowerCase();
  },

  split(value: string | null | undefined): string[] {
    if (!value) return [];
    const trimmed = value.trim();
    if (!trimmed) return [];
    if (SINGLE_ARTISTS.has(ArtistNames.key(trimmed))) {
      return [trimmed];
    }
    const names = new Map<string, string>();
    for (const part of value.split(/[/,\u060C;\u061B&\uFF06]+/)) {
      const name = part.trim().replace(/\s+/g, " ");
      if (name) {
        const k = ArtistNames.key(name);
        if (!names.has(k)) {
          names.set(k, name);
        }
      }
    }
    return [...names.values()];
  },

  format(value: string | null | undefined, fallback = ""): string {
    const parts = ArtistNames.split(value);
    return parts.length > 0 ? parts.join(" · ") : fallback;
  },
};

export function parentDir(path: string): string {
  const normalized = path.replace(/\\/g, "/");
  const idx = normalized.lastIndexOf("/");
  return idx > 0 ? normalized.slice(0, idx) : "/";
}

export function folderLeafName(dir: string): string {
  const cleaned = dir.replace(/\\/g, "/").replace(/\/+$/, "");
  const idx = cleaned.lastIndexOf("/");
  return idx >= 0 ? cleaned.slice(idx + 1) || dir : dir;
}

export function countLabel(count: number, singular: string): string {
  return count === 1 ? `1 ${singular}` : `${count} ${singular}s`;
}

export interface MusicGroup {
  id: string;
  title: string;
  subtitle: string;
  artworkPath: string | null;
  accentColor: string | null;
  tracks: Track[];
  lastPlayedAt: number;
  latestAddedAt: number;
}

export const LibraryIndex = {
  artists(tracks: Track[]): MusicGroup[] {
    const names = new Map<string, string>();
    const groups = new Map<string, Track[]>();
    for (const track of tracks) {
      const split = ArtistNames.split(track.artist);
      const artists = split.length > 0 ? split : ["Unknown artist"];
      for (const artist of artists) {
        const id = ArtistNames.key(artist);
        if (!names.has(id)) names.set(id, artist);
        const list = groups.get(id);
        if (list) {
          list.push(track);
        } else {
          groups.set(id, [track]);
        }
      }
    }
    return [...groups.entries()]
      .map(([id, items]) => ({
        id,
        title: names.get(id) ?? id,
        subtitle: countLabel(items.length, "track"),
        artworkPath: items.find((t) => t.artworkPath)?.artworkPath ?? null,
        accentColor: items.find((t) => t.accentColor)?.accentColor ?? null,
        tracks: items,
        lastPlayedAt: items.reduce((m, t) => Math.max(m, t.lastPlayedAt ?? 0), 0),
        latestAddedAt: items.reduce((m, t) => Math.max(m, t.addedAt), 0),
      }))
      .sort((a, b) => a.title.toLowerCase().localeCompare(b.title.toLowerCase()));
  },

  albums(tracks: Track[]): MusicGroup[] {
    const groups = new Map<string, Track[]>();
    for (const track of tracks) {
      // Album-artist tag joins multi-disc folders; folder fallback avoids merging unrelated same-title albums.
      const owner = track.albumArtist.trim()
        ? track.albumArtist
        : parentDir(track.path);
      const id = `${ArtistNames.key(track.album)}\u0000${ArtistNames.key(owner)}`;
      const list = groups.get(id);
      if (list) {
        list.push(track);
      } else {
        groups.set(id, [track]);
      }
    }

    return [...groups.entries()]
      .map(([id, items]) => {
        const sorted = [...items].sort((a, b) => {
          const da = a.discNum && a.discNum > 0 ? a.discNum : Number.MAX_SAFE_INTEGER;
          const db = b.discNum && b.discNum > 0 ? b.discNum : Number.MAX_SAFE_INTEGER;
          if (da !== db) return da - db;
          const ta = a.trackNum && a.trackNum > 0 ? a.trackNum : Number.MAX_SAFE_INTEGER;
          const tb = b.trackNum && b.trackNum > 0 ? b.trackNum : Number.MAX_SAFE_INTEGER;
          if (ta !== tb) return ta - tb;
          return a.title.toLowerCase().localeCompare(b.title.toLowerCase());
        });
        const first = sorted[0];
        const uniqueArtists = new Map<string, string>();
        for (const item of sorted) {
          for (const artist of ArtistNames.split(item.artist)) {
            const k = ArtistNames.key(artist);
            if (!uniqueArtists.has(k)) uniqueArtists.set(k, artist);
          }
        }
        const artistValues = [...uniqueArtists.values()];
        const subtitle = first.albumArtist.trim()
          ? ArtistNames.format(first.albumArtist, first.albumArtist.trim())
          : artistValues.length === 1
            ? artistValues[0]
            : "Various artists";

        return {
          id,
          title: first.album.trim() || "Unknown album",
          subtitle,
          artworkPath: sorted.find((t) => t.artworkPath)?.artworkPath ?? null,
          accentColor: sorted.find((t) => t.accentColor)?.accentColor ?? null,
          tracks: sorted,
          lastPlayedAt: sorted.reduce((m, t) => Math.max(m, t.lastPlayedAt ?? 0), 0),
          latestAddedAt: sorted.reduce((m, t) => Math.max(m, t.addedAt), 0),
        };
      })
      .sort((a, b) => a.title.toLowerCase().localeCompare(b.title.toLowerCase()));
  },
};

export type SortField =
  | "title"
  | "artist"
  | "album"
  | "addedAt"
  | "durationMs"
  | "trackNum"
  | "playCount"
  | "year";

export type SortOrder = "asc" | "desc";

export const SORT_OPTIONS: Array<{ field: SortField; label: string }> = [
  { field: "title", label: "Title" },
  { field: "artist", label: "Artist" },
  { field: "album", label: "Album" },
  { field: "addedAt", label: "Date Added" },
  { field: "durationMs", label: "Duration" },
  { field: "trackNum", label: "Track Number" },
  { field: "playCount", label: "Play Count" },
  { field: "year", label: "Release Year" },
];

function compareCaseInsensitive(a: string, b: string): number {
  return a.localeCompare(b, undefined, { sensitivity: "base" });
}

function compareNullableString(
  a: string,
  b: string,
  descending: boolean
): number {
  const aBlank = !a || !a.trim();
  const bBlank = !b || !b.trim();
  if (aBlank && bBlank) return 0;
  if (aBlank) return 1; // nullsLast
  if (bBlank) return -1;
  const cmp = compareCaseInsensitive(a, b);
  return descending ? -cmp : cmp;
}

function compareNullableNumber(
  a: number | null,
  b: number | null,
  descending: boolean
): number {
  if (a === null && b === null) return 0;
  if (a === null) return 1; // nullsLast
  if (b === null) return -1;
  return descending ? b - a : a - b;
}

export function sortTracks(
  tracks: Track[],
  field: SortField,
  order: SortOrder
): Track[] {
  const desc = order === "desc";
  return [...tracks].sort((a, b) => {
    switch (field) {
      case "title":
        return compareNullableString(a.title, b.title, desc);

      case "artist":
        return (
          compareNullableString(a.artist, b.artist, desc) ||
          compareNullableString(a.album, b.album, false) ||
          (a.discNum ?? 0) - (b.discNum ?? 0) ||
          (a.trackNum ?? 0) - (b.trackNum ?? 0) ||
          compareCaseInsensitive(a.title, b.title)
        );

      case "album":
        return (
          compareNullableString(a.album, b.album, desc) ||
          (a.discNum ?? 0) - (b.discNum ?? 0) ||
          (a.trackNum ?? 0) - (b.trackNum ?? 0) ||
          compareCaseInsensitive(a.title, b.title)
        );

      case "addedAt":
        return (
          (desc ? b.addedAt - a.addedAt : a.addedAt - b.addedAt) ||
          compareCaseInsensitive(a.title, b.title)
        );

      case "durationMs":
        return (
          (desc ? b.durationMs - a.durationMs : a.durationMs - b.durationMs) ||
          compareCaseInsensitive(a.title, b.title)
        );

      case "trackNum": {
        const da = a.discNum && a.discNum > 0 ? a.discNum : null;
        const db = b.discNum && b.discNum > 0 ? b.discNum : null;
        const ta = a.trackNum && a.trackNum > 0 ? a.trackNum : null;
        const tb = b.trackNum && b.trackNum > 0 ? b.trackNum : null;
        return (
          compareNullableNumber(da, db, desc) ||
          compareNullableNumber(ta, tb, desc) ||
          compareCaseInsensitive(a.title, b.title)
        );
      }

      case "playCount":
        return (
          (desc ? b.playCount - a.playCount : a.playCount - b.playCount) ||
          compareCaseInsensitive(a.title, b.title)
        );

      case "year": {
        const ya = a.year && a.year > 0 ? a.year : null;
        const yb = b.year && b.year > 0 ? b.year : null;
        return (
          compareNullableNumber(ya, yb, desc) ||
          compareNullableString(a.album, b.album, false) ||
          (a.trackNum ?? 0) - (b.trackNum ?? 0) ||
          compareCaseInsensitive(a.title, b.title)
        );
      }
    }
  });
}
