import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("zustand", async (importOriginal) => {
  const actual = await importOriginal<typeof import("zustand")>();
  return {
    ...actual,
    create: ((fn: unknown) => {
      if (typeof fn !== "function") return actual.create(fn as never);
      return actual.create(((set: unknown, get: unknown, api: { getInitialState: unknown; getState: unknown }) => {
        api.getInitialState = api.getState;
        return (fn as (s: unknown, g: unknown, a: unknown) => unknown)(set, get, api);
      }) as never);
    }) as unknown as typeof actual.create,
  };
});
import { Artwork } from "../components/Artwork";
import { BouncingText, computeBounceOffset } from "../components/BouncingText";
import { computeContextMenuPosition } from "../components/ContextMenu";
import { FullPlayer } from "../components/FullPlayer";
import { HoverLinkText } from "../components/HoverLinkText";
import { LibraryView } from "../components/LibraryView";
import { QueueDrawer } from "../components/QueueDrawer";
import { TrackRow } from "../components/TrackRow";
import { useLibraryStore } from "../store/useLibraryStore";
import { usePlayerStore } from "../store/usePlayerStore";
import type { Track } from "../types/ipc";
import { LibraryIndex } from "../utils/libraryIndex";
import { computeVirtualRange } from "../utils/useVirtualList";

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => null),
}));

vi.mock("../api/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/tauri")>();
  return {
    ...actual,
    isTauriRuntime: () => false,
    resolveArtworkUrl: (p?: string | null) => (p ? `asset://${p}` : null),
  };
});

function makeTrack(index: number, overrides: Partial<Track> = {}): Track {
  return {
    id: overrides.id ?? `trk_${index}`,
    path: overrides.path ?? `/music/Album/song_${index}.flac`,
    title: overrides.title ?? `Song Title ${index}`,
    artist: overrides.artist ?? "Test Artist",
    album: overrides.album ?? "Test Album",
    albumArtist: overrides.albumArtist ?? "Test Artist",
    genre: "Synthwave",
    year: 2024,
    trackNum: index + 1,
    discNum: 1,
    durationMs: 210_000,
    artworkPath: overrides.artworkPath ?? null,
    accentColor: overrides.accentColor ?? null,
    addedAt: 1_700_000_000 + index,
    fileSize: 5_000_000,
    modifiedAt: 1_700_000_000,
    liked: overrides.liked ?? false,
    playCount: 0,
    lastPlayedAt: null,
  };
}

describe("computeVirtualRange", () => {
  it("handles empty lists cleanly", () => {
    const res = computeVirtualRange({
      count: 0,
      getItemHeight: () => 80,
      scrollTop: 0,
      viewportHeight: 600,
    });
    expect(res.indices).toEqual([]);
    expect(res.totalHeight).toBe(0);
  });

  it("slices a 10,000-row list to only visible + overscan items", () => {
    const res = computeVirtualRange({
      count: 10_000,
      getItemHeight: () => 80,
      scrollTop: 80_000, // item 1000
      viewportHeight: 640, // 8 visible items
      overscan: 6,
    });
    expect(res.totalHeight).toBe(800_000);
    expect(res.startIndex).toBe(994);
    expect(res.endIndex).toBe(1013);
    expect(res.indices.length).toBe(20);
  });

  it("supports variable heights and retains pinnedIndices outside the viewport", () => {
    const res = computeVirtualRange({
      count: 200,
      getItemHeight: (i) => (i % 10 === 0 ? 32 : 58),
      scrollTop: 5000,
      viewportHeight: 400,
      overscan: 4,
      pinnedIndices: [3, 195],
    });
    expect(res.indices[0]).toBe(3);
    expect(res.indices[res.indices.length - 1]).toBe(195);
  });

  it("handles boundary clamping and defaultViewportHeight fallback", () => {
    const fallback = computeVirtualRange({
      count: 50,
      getItemHeight: () => 50,
      scrollTop: 0,
      viewportHeight: 0,
      defaultViewportHeight: 200,
      overscan: 2,
    });
    expect(fallback.startIndex).toBe(0);
    expect(fallback.endIndex).toBe(5);

    const clampedEnd = computeVirtualRange({
      count: 10,
      getItemHeight: () => 50,
      scrollTop: 9999,
      viewportHeight: 200,
      overscan: 2,
    });
    expect(clampedEnd.endIndex).toBe(9);
  });
});

describe("computeBounceOffset", () => {
  it("returns 0 when text does not overflow", () => {
    expect(computeBounceOffset(0, 0)).toBe(0);
    expect(computeBounceOffset(5000, 1)).toBe(0);
  });

  it("follows start pause, forward slide, end pause, return slide, and wrap-around", () => {
    // overflow = 240px -> slideMs = 10_000ms, period = 1400 + 10000 + 1100 + 10000 = 22500ms
    expect(computeBounceOffset(1000, 240)).toBe(0);
    expect(computeBounceOffset(1400 + 5000, 240)).toBeCloseTo(120, 4);
    expect(computeBounceOffset(1400 + 10_000 + 500, 240)).toBe(240);
    expect(computeBounceOffset(1400 + 10_000 + 1100 + 5000, 240)).toBeCloseTo(120, 4);
    expect(computeBounceOffset(22_500 + 500, 240)).toBe(0);
  });

  it("clamps slide duration at 30s max for extreme overflow", () => {
    expect(computeBounceOffset(1400 + 15_000, 2400)).toBeCloseTo(1200, 4);
    expect(computeBounceOffset(1400 + 30_000, 2400)).toBe(2400);
  });
});

describe("Key UI components & virtualized lists", () => {
  beforeEach(() => {
    usePlayerStore.setState({
      playback: {
        status: "playing",
        currentTrackId: "trk_1",
        currentTrack: makeTrack(1),
        positionMs: 10_000,
        durationMs: 210_000,
        volume: 0.8,
        muted: false,
        shuffle: false,
        repeat: "off",
        sleepTimerRemainingMs: null,
      },
      queue: {
        items: [],
        currentIndex: -1,
        shuffle: false,
        repeat: "off",
      },
      queueDrawerOpen: false,
      fullPlayerOpen: false,
    });
    useLibraryStore.setState({
      activeNav: "library",
      libraryTab: "songs",
      selectedPlaylistId: null,
      selectedAlbumId: null,
      searchQuery: "",
      sortBy: "title",
      sortDir: "asc",
      tracks: [],
      playlists: [],
      pinnedTrackIds: [],
      homePins: [],
    });
  });

  it("renders BouncingText as span or interactive button", () => {
    const plain = renderToStaticMarkup(<BouncingText text="Hello World" centered />);
    expect(plain).toContain("<span");
    expect(plain).toContain("Hello World");

    const btn = renderToStaticMarkup(
      <BouncingText text="Clickable Title" onClick={() => {}} />
    );
    expect(btn).toContain("<button");
    expect(btn).toContain("Clickable Title");
  });

  it("renders HoverLinkText and Artwork with or without artworkPath", () => {
    const disabled = renderToStaticMarkup(<HoverLinkText text="Plain" enabled={false} />);
    expect(disabled).toContain("<span");

    const enabled = renderToStaticMarkup(
      <HoverLinkText text="Artist" onClick={() => {}} />
    );
    expect(enabled).toContain("<button");

    const fallbackArt = renderToStaticMarkup(<Artwork artworkPath={null} alt="Cover" />);
    expect(fallbackArt).toContain("<svg");

    const imgArt = renderToStaticMarkup(
      <Artwork artworkPath="/tmp/cover.png" alt="Album Cover" />
    );
    expect(imgArt).toContain('src="asset:///tmp/cover.png"');
  });

  it("renders TrackRow with metadata, duration, and active state", () => {
    const html = renderToStaticMarkup(
      <TrackRow track={makeTrack(1, { liked: true })} index={0} />
    );
    expect(html).toContain("Song Title 1");
    expect(html).toContain("Test Artist");
    expect(html).toContain("Test Album");
    expect(html).toContain("3:30");
    expect(html).toContain('aria-label="Unlike Song Title 1"');
  });

  it("virtualizes LibraryView with 1,500 tracks so DOM renders only a small window", () => {
    const tracks = Array.from({ length: 1500 }, (_, i) => makeTrack(i));
    useLibraryStore.setState({ tracks });

    const html = renderToStaticMarkup(<LibraryView />);
    expect(html).toContain("1500 tracks");
    const renderedRows = (html.match(/aria-label="Track options"/g) ?? []).length;
    expect(renderedRows).toBeGreaterThan(5);
    expect(renderedRows).toBeLessThan(40);
  });

  it("virtualizes QueueDrawer with 500 queued tracks and section headers", () => {
    const items = Array.from({ length: 500 }, (_, i) => makeTrack(i));
    usePlayerStore.setState({
      queueDrawerOpen: true,
      queue: {
        items,
        keys: items.map((_, i) => i + 1),
        currentIndex: 2,
        shuffle: false,
        repeat: "off",
      },
    });

    const html = renderToStaticMarkup(<QueueDrawer />);
    expect(html).toContain("500 tracks");
    expect(html).toContain("Played");
    expect(html).toContain("Now playing");
    expect(html).toContain("Next up");
    const renderedRows = (html.match(/aria-label="Queue actions"/g) ?? []).length;
    expect(renderedRows).toBeGreaterThan(5);
    expect(renderedRows).toBeLessThan(40);
  });

  it("renders QueueDrawer empty state and shuffled badge", () => {
    usePlayerStore.setState({
      queueDrawerOpen: true,
      queue: { items: [], currentIndex: -1, shuffle: false, repeat: "off" },
    });
    const emptyHtml = renderToStaticMarkup(<QueueDrawer />);
    expect(emptyHtml).toContain("Nothing queued");

    const items = [makeTrack(0), makeTrack(1)];
    usePlayerStore.setState({
      queueDrawerOpen: true,
      queue: {
        items,
        keys: [1, 2],
        shuffleOrder: [1, 0],
        currentIndex: 1,
        shuffle: true,
        repeat: "off",
      },
    });
    const shuffledHtml = renderToStaticMarkup(<QueueDrawer />);
    expect(shuffledHtml).toContain("Shuffled");
  });

  it("renders LibraryView empty liked state and album grid", () => {
    useLibraryStore.setState({ activeNav: "liked", tracks: [] });
    const likedHtml = renderToStaticMarkup(<LibraryView />);
    expect(likedHtml).toContain("Liked songs");
    expect(likedHtml).toContain("No tracks here yet");

    useLibraryStore.setState({
      activeNav: "library",
      libraryTab: "albums",
      tracks: [makeTrack(1, { album: "Discovery" })],
    });
    const albumsHtml = renderToStaticMarkup(<LibraryView />);
    expect(albumsHtml).toContain("Discovery");
    expect(albumsHtml).toContain('aria-label="Options for Discovery"');
  });

  it("formats multi-artist slash strings with middle dot in TrackRow and FullPlayer", () => {
    const collabTrack = makeTrack(1, {
      title: "Sins of the Father",
      artist: "KA / Roc Marciano",
      album: "Descendants of Cain",
    });
    const rowHtml = renderToStaticMarkup(<TrackRow track={collabTrack} index={0} />);
    expect(rowHtml).toContain("KA · Roc Marciano");
    expect(rowHtml).not.toContain("KA / Roc Marciano");

    usePlayerStore.setState({
      fullPlayerOpen: true,
      fullPlayerTab: "artwork",
      playback: {
        ...usePlayerStore.getState().playback,
        currentTrackId: collabTrack.id,
        currentTrack: collabTrack,
      },
    });
    const fpHtml = renderToStaticMarkup(<FullPlayer />);
    expect(fpHtml).toContain("KA · Roc Marciano");
    expect(fpHtml).not.toContain("KA / Roc Marciano");
  });

  it("renders Album detail view with 56x56 header cover artwork and defaults to Track Number (↑) sort without mutating global sort", () => {
    const t3 = makeTrack(2, {
      id: "trk_3",
      title: "Third Song",
      album: "Ninth Day",
      albumArtist: "He And His Friends",
      trackNum: 3,
      addedAt: 3000,
      artworkPath: "/tmp/ninth-day.jpg",
    });
    const t1 = makeTrack(0, {
      id: "trk_1",
      title: "First Song",
      album: "Ninth Day",
      albumArtist: "He And His Friends",
      trackNum: 1,
      addedAt: 1000,
      artworkPath: "/tmp/ninth-day.jpg",
    });
    const t2 = makeTrack(1, {
      id: "trk_2",
      title: "Second Song",
      album: "Ninth Day",
      albumArtist: "He And His Friends",
      trackNum: 2,
      addedAt: 2000,
      artworkPath: "/tmp/ninth-day.jpg",
    });
    const allTracks = [t3, t1, t2];
    const [albumGroup] = LibraryIndex.albums(allTracks);

    useLibraryStore.setState({
      activeNav: "library",
      libraryTab: "albums",
      tracks: allTracks,
      sortBy: "addedAt",
      sortDir: "desc",
      selectedAlbumId: albumGroup.id,
      selectedFilter: { kind: "album", value: albumGroup.id },
    });

    const html = renderToStaticMarkup(<LibraryView />);
    expect(html).toContain("Sort: Track Number (↑)");
    expect(html).toContain("!w-14 !h-14");
    expect(html).toContain('src="asset:///tmp/ninth-day.jpg"');
    const idx1 = html.indexOf("First Song");
    const idx2 = html.indexOf("Second Song");
    const idx3 = html.indexOf("Third Song");
    expect(idx1).toBeGreaterThan(-1);
    expect(idx1).toBeLessThan(idx2);
    expect(idx2).toBeLessThan(idx3);
    // Global Tracks sort stays untouched
    expect(useLibraryStore.getState().sortBy).toBe("addedAt");
    expect(useLibraryStore.getState().sortDir).toBe("desc");
  });

  it("flips and clamps ContextMenu positions near viewport edges", () => {
    const nearBottomRight = computeContextMenuPosition(
      {
        kind: "rect",
        rect: { left: 1140, top: 740, right: 1180, bottom: 780, width: 40, height: 40 },
        align: "right",
      },
      { width: 220, height: 180 },
      { width: 1200, height: 800 }
    );
    expect(nearBottomRight.top).toBeLessThan(740);
    expect(nearBottomRight.transformOrigin).toBe("bottom right");

    const pointNearEdge = computeContextMenuPosition(
      { kind: "point", x: 1185, y: 785 },
      { width: 220, height: 180 },
      { width: 1200, height: 800 }
    );
    expect(pointNearEdge.left).toBeLessThanOrEqual(1200 - 220 - 8);
    expect(pointNearEdge.top).toBeLessThanOrEqual(800 - 180 - 8);
    expect(pointNearEdge.transformOrigin).toBe("bottom right");
  });
});
