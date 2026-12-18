import { describe, expect, it } from "vitest";
import type { Track } from "../types/ipc";
import { formatBytes, formatDuration, formatPlayTimeLong } from "../utils/format";
import {
  ArtistNames,
  LibraryIndex,
  SORT_OPTIONS,
  countLabel,
  folderLeafName,
  parentDir,
  sortTracks,
} from "../utils/libraryIndex";

function makeTrack(overrides: Partial<Track> = {}): Track {
  return {
    id: overrides.id ?? "trk_1",
    path: overrides.path ?? "/music/Artist/Album/01.flac",
    title: overrides.title ?? "Track",
    artist: overrides.artist ?? "Artist",
    album: overrides.album ?? "Album",
    albumArtist: overrides.albumArtist ?? "",
    genre: overrides.genre ?? "Electronic",
    year: overrides.year === undefined ? 2023 : overrides.year,
    trackNum: overrides.trackNum === undefined ? 1 : overrides.trackNum,
    discNum: overrides.discNum === undefined ? 1 : overrides.discNum,
    durationMs: overrides.durationMs ?? 200_000,
    artworkPath: overrides.artworkPath ?? null,
    accentColor: overrides.accentColor ?? null,
    addedAt: overrides.addedAt ?? 1_700_000_000,
    fileSize: overrides.fileSize ?? 10_000_000,
    modifiedAt: overrides.modifiedAt ?? 1_700_000_000,
    liked: overrides.liked ?? false,
    playCount: overrides.playCount ?? 0,
    lastPlayedAt: overrides.lastPlayedAt ?? null,
  };
}

describe("ArtistNames", () => {
  it("normalizes NFKC keys and trims whitespace", () => {
    expect(ArtistNames.key("  Ｔｙｌｅｒ  ")).toBe("tyler");
  });

  it("splits collaborators across /, comma, semicolon, ampersand, Persian, and fullwidth separators", () => {
    expect(ArtistNames.split("Daft Punk / Pharrell Williams & Nile Rodgers")).toEqual([
      "Daft Punk",
      "Pharrell Williams",
      "Nile Rodgers",
    ]);
    expect(ArtistNames.split("A، B؛ C＆ D; E")).toEqual(["A", "B", "C", "D", "E"]);
  });

  it("preserves protected single artist names containing punctuation", () => {
    expect(ArtistNames.split("Tyler, The Creator")).toEqual(["Tyler, The Creator"]);
    expect(ArtistNames.split("Earth, Wind & Fire")).toEqual(["Earth, Wind & Fire"]);
    expect(ArtistNames.split("Panic! At The Disco")).toEqual(["Panic! At The Disco"]);
  });

  it("deduplicates collaborator names case-insensitively and formats with middle dot", () => {
    expect(ArtistNames.split("M83, m83 / Susanne Sundfør")).toEqual([
      "M83",
      "Susanne Sundfør",
    ]);
    expect(ArtistNames.format("A & B")).toBe("A · B");
    expect(ArtistNames.format("KA / Roc Marciano")).toBe("KA · Roc Marciano");
    expect(ArtistNames.format("", "Unknown artist")).toBe("Unknown artist");
  });
});

describe("Path and label helpers", () => {
  it("computes parentDir and folderLeafName for POSIX and Windows paths", () => {
    expect(parentDir("/Users/me/Music/Album/01.mp3")).toBe("/Users/me/Music/Album");
    expect(parentDir("C:\\Music\\Album\\01.flac")).toBe("C:/Music/Album");
    expect(folderLeafName("/Users/me/Music/Album/")).toBe("Album");
    expect(folderLeafName("C:\\Music\\Synth\\")).toBe("Synth");
  });

  it("formats countLabel and duration/bytes utilities", () => {
    expect(countLabel(1, "track")).toBe("1 track");
    expect(countLabel(0, "album")).toBe("0 albums");
    expect(formatDuration(65_000)).toBe("1:05");
    expect(formatDuration(3_661_000)).toBe("1:01:01");
    expect(formatDuration(-5)).toBe("0:00");
    expect(formatPlayTimeLong(3_900_000)).toBe("1h 5m");
    expect(formatBytes(1536)).toBe("1.5 KB");
  });
});

describe("LibraryIndex", () => {
  it("groups artists across collaborator splits and aggregates timestamps", () => {
    const t1 = makeTrack({
      id: "1",
      artist: "Daft Punk & Pharrell",
      addedAt: 100,
      lastPlayedAt: 500,
    });
    const t2 = makeTrack({
      id: "2",
      artist: "Daft Punk",
      addedAt: 200,
      lastPlayedAt: 300,
    });
    const groups = LibraryIndex.artists([t1, t2]);
    expect(groups.map((g) => g.title)).toEqual(["Daft Punk", "Pharrell"]);
    expect(groups[0].tracks).toHaveLength(2);
    expect(groups[0].latestAddedAt).toBe(200);
    expect(groups[0].lastPlayedAt).toBe(500);
  });

  it("joins multi-disc albums by albumArtist and separates same-title albums by folder fallback", () => {
    const disc1 = makeTrack({
      id: "d1",
      path: "/music/OST/Disc1/01.flac",
      album: "Soundtrack",
      albumArtist: "Composer",
      discNum: 1,
      trackNum: 2,
    });
    const disc2 = makeTrack({
      id: "d2",
      path: "/music/OST/Disc2/01.flac",
      album: "Soundtrack",
      albumArtist: "Composer",
      discNum: 2,
      trackNum: 1,
    });
    const otherA = makeTrack({
      id: "oa",
      path: "/music/BandA/Greatest Hits/01.mp3",
      album: "Greatest Hits",
      albumArtist: "",
      artist: "Band A",
    });
    const otherB = makeTrack({
      id: "ob",
      path: "/music/BandB/Greatest Hits/01.mp3",
      album: "Greatest Hits",
      albumArtist: "",
      artist: "Band B",
    });

    const albums = LibraryIndex.albums([disc2, disc1, otherA, otherB]);
    expect(albums).toHaveLength(3);
    const ost = albums.find((a) => a.title === "Soundtrack");
    expect(ost?.tracks.map((t) => t.id)).toEqual(["d1", "d2"]);
  });

  it("labels mixed-artist albums without albumArtist as Various artists", () => {
    const a = makeTrack({
      id: "1",
      path: "/comp/01.mp3",
      album: "Comp",
      albumArtist: "",
      artist: "Artist 1",
    });
    const b = makeTrack({
      id: "2",
      path: "/comp/02.mp3",
      album: "Comp",
      albumArtist: "",
      artist: "Artist 2",
    });
    const [alb] = LibraryIndex.albums([a, b]);
    expect(alb.subtitle).toBe("Various artists");

    const collab = makeTrack({
      id: "3",
      path: "/collab/01.flac",
      album: "Descendants of Cain",
      albumArtist: "KA / Roc Marciano",
      artist: "KA / Roc Marciano",
    });
    const [collabAlb] = LibraryIndex.albums([collab]);
    expect(collabAlb.subtitle).toBe("KA · Roc Marciano");
  });
});

describe("sortTracks", () => {
  it("exposes all 8 sort options", () => {
    expect(SORT_OPTIONS.map((o) => o.field)).toEqual([
      "title",
      "artist",
      "album",
      "addedAt",
      "durationMs",
      "trackNum",
      "playCount",
      "year",
    ]);
  });

  it("sorts by title, artist, album, addedAt, durationMs, trackNum, playCount, and year with nullsLast", () => {
    const tracks = [
      makeTrack({
        id: "b",
        title: "Beta",
        artist: "Zed",
        album: "Zoo",
        addedAt: 20,
        durationMs: 300,
        discNum: 1,
        trackNum: 2,
        playCount: 5,
        year: null,
      }),
      makeTrack({
        id: "a",
        title: "Alpha",
        artist: "Amy",
        album: "Ark",
        addedAt: 10,
        durationMs: 100,
        discNum: 1,
        trackNum: 1,
        playCount: 12,
        year: 2020,
      }),
      makeTrack({
        id: "c",
        title: "Gamma",
        artist: "",
        album: "",
        addedAt: 30,
        durationMs: 200,
        discNum: 2,
        trackNum: 1,
        playCount: 1,
        year: 2024,
      }),
    ];

    expect(sortTracks(tracks, "title", "asc").map((t) => t.id)).toEqual(["a", "b", "c"]);
    expect(sortTracks(tracks, "title", "desc").map((t) => t.id)).toEqual(["c", "b", "a"]);
    // nullsLast puts blank artist/album at the end regardless of asc/desc
    expect(sortTracks(tracks, "artist", "asc").map((t) => t.id)).toEqual(["a", "b", "c"]);
    expect(sortTracks(tracks, "artist", "desc").map((t) => t.id)).toEqual(["b", "a", "c"]);
    expect(sortTracks(tracks, "album", "asc").map((t) => t.id)).toEqual(["a", "b", "c"]);
    expect(sortTracks(tracks, "addedAt", "desc").map((t) => t.id)).toEqual(["c", "b", "a"]);
    expect(sortTracks(tracks, "durationMs", "asc").map((t) => t.id)).toEqual(["a", "c", "b"]);
    expect(sortTracks(tracks, "trackNum", "asc").map((t) => t.id)).toEqual(["a", "b", "c"]);
    expect(sortTracks(tracks, "playCount", "desc").map((t) => t.id)).toEqual(["a", "b", "c"]);
    expect(sortTracks(tracks, "year", "desc").map((t) => t.id)).toEqual(["c", "a", "b"]);
  });

  it("applies deterministic tie-breakers for equal primary sort keys", () => {
    const t1 = makeTrack({ id: "t1", title: "Zebra", artist: "Same", album: "A", trackNum: 2 });
    const t2 = makeTrack({ id: "t2", title: "Alpha", artist: "Same", album: "A", trackNum: 1 });
    expect(sortTracks([t1, t2], "artist", "asc").map((t) => t.id)).toEqual(["t2", "t1"]);
    expect(sortTracks([t1, t2], "album", "asc").map((t) => t.id)).toEqual(["t2", "t1"]);

    const missingNum = makeTrack({ id: "missing", title: "Bonus", trackNum: null, discNum: 1 });
    const zeroNum = makeTrack({ id: "zero", title: "Intro?", trackNum: 0, discNum: 1 });
    expect(
      sortTracks([missingNum, t1, zeroNum, t2], "trackNum", "asc").map((t) => t.id)
    ).toEqual(["t2", "t1", "missing", "zero"]);
  });

  it("handles empty inputs for ArtistNames and LibraryIndex", () => {
    expect(ArtistNames.split(null)).toEqual([]);
    expect(ArtistNames.split("   ")).toEqual([]);
    expect(LibraryIndex.artists([])).toEqual([]);
    expect(LibraryIndex.albums([])).toEqual([]);
  });

  it("handles edge cases in formatDuration, formatPlayTimeLong, and formatBytes", () => {
    expect(formatDuration(null)).toBe("0:00");
    expect(formatDuration(Number.NaN)).toBe("0:00");
    expect(formatPlayTimeLong(0)).toBe("0m");
    expect(formatPlayTimeLong(120_000)).toBe("2m");
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
  });
});
