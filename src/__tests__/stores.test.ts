import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppSettings, PlaybackState, Playlist, QueueSnapshot, Track } from "../types/ipc";

type TickHandler = (payload: { positionMs: number; durationMs: number }) => void;
const tickHandlers: TickHandler[] = [];
type StateHandler = (payload: PlaybackState) => void;
const stateHandlers: StateHandler[] = [];
type ProgressHandler = (payload: { scanning: boolean; scanned: number; total: number }) => void;
const progressHandlers: ProgressHandler[] = [];

const mockTrack = (id: string, title = `Track ${id}`): Track => ({
  id,
  path: `/music/${id}.flac`,
  title,
  artist: "Artist",
  album: "Album",
  albumArtist: "Artist",
  genre: "Pop",
  year: 2024,
  trackNum: 1,
  discNum: 1,
  durationMs: 180_000,
  artworkPath: null,
  accentColor: null,
  addedAt: 1000,
  fileSize: 1000,
  modifiedAt: 1000,
  liked: false,
  playCount: 0,
  lastPlayedAt: null,
});

const defaultPlayback = (): PlaybackState => ({
  status: "stopped",
  currentTrackId: null,
  currentTrack: null,
  positionMs: 0,
  durationMs: 0,
  volume: 0.8,
  muted: false,
  shuffle: false,
  repeat: "off",
  sleepTimerRemainingMs: null,
});

const defaultQueue = (): QueueSnapshot => ({
  items: [],
  currentIndex: -1,
  shuffle: false,
  repeat: "off",
});

const defaultSettings = (): AppSettings => ({
  theme: "dark",
  themePreset: "DYNAMIC_DARK",
  adaptiveAccent: true,
  startupIntro: true,
  folders: [],
  spicyLyricsApiKey: "",
  crossfade: { enabled: false, durationMs: 3000, gapless: true, curve: "equalPower" },
  equalizer: {
    enabled: false,
    preampDb: 0,
    bands: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    presetName: "Flat",
  },
  playbackRate: 1.0,
  keybindings: {
    playPause: "Space",
    nextTrack: "ArrowRight",
    prevTrack: "ArrowLeft",
    volumeUp: "ArrowUp",
    volumeDown: "ArrowDown",
    toggleMute: "KeyM",
    toggleLyrics: "KeyL",
    toggleQueue: "KeyQ",
    focusSearch: "KeyF",
  },
  minimizeToTray: false,
  closeToTray: false,
  showMiniPlayerOnClose: false,
});

vi.mock("../api/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/tauri")>();
  return {
    ...actual,
    isTauriRuntime: () => false,
    api: {
      ...actual.api,
      getPlaybackState: vi.fn(async () => defaultPlayback()),
      getQueue: vi.fn(async () => defaultQueue()),
      getPlaybackSession: vi.fn(async () => null),
      onPlaybackTick: vi.fn(async (cb: TickHandler) => {
        tickHandlers.push(cb);
        return () => {};
      }),
      onPlaybackState: vi.fn(async (cb: StateHandler) => {
        stateHandlers.push(cb);
        return () => {};
      }),
      onQueueUpdated: vi.fn(async () => () => {}),
      onMiniPlayerState: vi.fn(async () => () => {}),
      onPlaybackError: vi.fn(async () => () => {}),
      onLibraryProgress: vi.fn(async (cb: ProgressHandler) => {
        progressHandlers.push(cb);
        return () => {};
      }),
      playTrack: vi.fn(async (id: string) => ({
        ...defaultPlayback(),
        status: "playing" as const,
        currentTrackId: id,
        currentTrack: mockTrack(id),
        durationMs: 180_000,
      })),
      togglePlayPause: vi.fn(async () => ({
        ...defaultPlayback(),
        status: "paused" as const,
      })),
      nextTrack: vi.fn(async () => ({
        ...defaultPlayback(),
        status: "playing" as const,
        currentTrackId: "t2",
        currentTrack: mockTrack("t2"),
      })),
      prevTrack: vi.fn(async () => ({
        ...defaultPlayback(),
        status: "playing" as const,
        currentTrackId: "t1",
        currentTrack: mockTrack("t1"),
      })),
      seek: vi.fn(async () => {}),
      enqueueTracks: vi.fn(async () => defaultQueue()),
      removeFromQueue: vi.fn(async () => defaultQueue()),
      setVolume: vi.fn(async () => {}),
      setMuted: vi.fn(async () => {}),
      setShuffle: vi.fn(async () => {}),
      setRepeat: vi.fn(async () => {}),
      setCrossfadeConfig: vi.fn(async () => {}),
      getLyrics: vi.fn(async (trackId: string) => ({
        trackId,
        type: "line" as const,
        source: "LRC",
        lines: [{ startMs: 0, endMs: 1000, text: "Line" }],
        songWriters: [],
      })),
      getTracks: vi.fn(async () => [mockTrack("t1"), mockTrack("t2")]),
      getPlaylists: vi.fn(async () => [] as Playlist[]),
      getPinnedTrackIds: vi.fn(async () => []),
      getHomePins: vi.fn(async () => []),
      toggleLikeTrack: vi.fn(async (id: string, liked: boolean) => ({
        ...mockTrack(id),
        liked,
      })),
      togglePinTrack: vi.fn(async (id: string) => [id]),
      createPlaylist: vi.fn(async (name: string) => ({
        id: "pl_1",
        name,
        description: "",
        createdAt: 1,
        updatedAt: 1,
        trackIds: [],
      })),
      renamePlaylist: vi.fn(async (id: string, name: string) => ({
        id,
        name,
        description: "",
        createdAt: 1,
        updatedAt: 2,
        trackIds: [],
      })),
      deletePlaylist: vi.fn(async () => true),
      toggleHomePin: vi.fn(async (type: "album" | "playlist", id: string) => [
        { type, id },
      ]),
      getSettings: vi.fn(async () => defaultSettings()),
      saveSettings: vi.fn(async (s: AppSettings) => s),
      getEqPresets: vi.fn(async () => []),
    },
  };
});

import { api } from "../api/tauri";
import { useLibraryStore } from "../store/useLibraryStore";
import { usePlayerStore } from "../store/usePlayerStore";
import { useSettingsStore } from "../store/useSettingsStore";

describe("Zustand stores and tick render isolation", () => {
  beforeEach(() => {
    tickHandlers.length = 0;
    progressHandlers.length = 0;
    vi.clearAllMocks();
    usePlayerStore.setState({
      playback: defaultPlayback(),
      queue: defaultQueue(),
      savedSession: null,
      lyrics: null,
      lyricsLoading: false,
      fullPlayerOpen: false,
      queueDrawerOpen: false,
      miniPlayerOpen: false,
      playbackError: null,
      initialized: false,
    });
    useLibraryStore.setState({
      tracks: [mockTrack("t1"), mockTrack("t2")],
      playlists: [],
      pinnedTrackIds: [],
      homePins: [],
      loading: false,
      sortBy: "addedAt",
      sortDir: "desc",
      activeDialog: null,
      dialogReturnTarget: null,
      settingsTab: "audio",
    });
  });

  it("isolates playback:tick updates so non-tick selectors fire 0 times", async () => {
    await usePlayerStore.getState().init();
    await usePlayerStore.getState().playTrack("t1");

    const posListener = vi.fn();
    const trackListener = vi.fn();
    const statusListener = vi.fn();
    const volumeListener = vi.fn();
    const closedTimerListener = vi.fn();

    let prevPos = usePlayerStore.getState().playback.positionMs;
    let prevTrack = usePlayerStore.getState().playback.currentTrack;
    let prevStatus = usePlayerStore.getState().playback.status;
    let prevVol = usePlayerStore.getState().playback.volume;

    const unsub = usePlayerStore.subscribe((s) => {
      if (s.playback.positionMs !== prevPos) {
        prevPos = s.playback.positionMs;
        posListener(prevPos);
      }
      if (s.playback.currentTrack !== prevTrack) {
        prevTrack = s.playback.currentTrack;
        trackListener();
      }
      if (s.playback.status !== prevStatus) {
        prevStatus = s.playback.status;
        statusListener();
      }
      if (s.playback.volume !== prevVol) {
        prevVol = s.playback.volume;
        volumeListener();
      }
      // Mirrors SleepTimerDialog derived selector when dialog is closed
      const activeDialog = useLibraryStore.getState().activeDialog;
      if (activeDialog === "sleepTimer") {
        closedTimerListener();
      }
    });

    expect(tickHandlers.length).toBeGreaterThan(0);
    const emitTick = tickHandlers[tickHandlers.length - 1];
    for (let i = 1; i <= 20; i += 1) {
      emitTick({ positionMs: i * 500, durationMs: 180_000 });
    }
    // Duplicate tick should be a complete no-op
    emitTick({ positionMs: 10_000, durationMs: 180_000 });

    expect(posListener).toHaveBeenCalledTimes(20);
    expect(trackListener).toHaveBeenCalledTimes(0);
    expect(statusListener).toHaveBeenCalledTimes(0);
    expect(volumeListener).toHaveBeenCalledTimes(0);
    expect(closedTimerListener).toHaveBeenCalledTimes(0);
    unsub();
  });

  it("cycles repeat mode off -> all -> one -> off and toggles shuffle", async () => {
    await usePlayerStore.getState().cycleRepeat();
    expect(usePlayerStore.getState().playback.repeat).toBe("all");
    await usePlayerStore.getState().cycleRepeat();
    expect(usePlayerStore.getState().playback.repeat).toBe("one");
    await usePlayerStore.getState().cycleRepeat();
    expect(usePlayerStore.getState().playback.repeat).toBe("off");

    await usePlayerStore.getState().toggleShuffle();
    expect(usePlayerStore.getState().playback.shuffle).toBe(true);
    expect(api.setShuffle).toHaveBeenCalledWith(true);
  });

  it("resumes saved session and seeks to saved positionMs", async () => {
    usePlayerStore.setState({
      savedSession: {
        queueTrackIds: ["t1", "t2"],
        currentIndex: 1,
        positionMs: 42_000,
        updatedAt: 1000,
      },
    });
    await usePlayerStore.getState().resumeSavedSession();
    expect(api.playTrack).toHaveBeenCalledWith("t2", ["t1", "t2"]);
    expect(api.seek).toHaveBeenCalledWith(42_000);
  });

  it("ignores stale loadLyrics responses when track changes mid-flight", async () => {
    let resolveFirst!: (val: Awaited<ReturnType<typeof api.getLyrics>>) => void;
    vi.mocked(api.getLyrics).mockImplementationOnce(
      () =>
        new Promise((res) => {
          resolveFirst = res;
        })
    );

    usePlayerStore.setState((s) => ({
      playback: { ...s.playback, currentTrackId: "t1" },
    }));
    const p1 = usePlayerStore.getState().loadLyrics("t1");
    usePlayerStore.setState((s) => ({
      playback: { ...s.playback, currentTrackId: "t2" },
    }));
    resolveFirst({
      trackId: "t1",
      type: "line",
      source: "LRC",
      lines: [{ startMs: 0, endMs: 1000, text: "Stale" }],
      songWriters: [],
    });
    await p1;
    expect(usePlayerStore.getState().lyrics).toBeNull();
  });

  it("manages library sort defaults, likes, home pins, and playlists", async () => {
    const lib = useLibraryStore.getState();
    lib.setSort("title");
    expect(useLibraryStore.getState().sortBy).toBe("title");
    expect(useLibraryStore.getState().sortDir).toBe("asc");
    useLibraryStore.getState().setSort("title");
    expect(useLibraryStore.getState().sortDir).toBe("desc");

    await useLibraryStore.getState().toggleLike("t1");
    expect(useLibraryStore.getState().tracks[0].liked).toBe(true);

    const pl = await useLibraryStore.getState().createPlaylist("Chill");
    expect(pl.name).toBe("Chill");
    await useLibraryStore.getState().renamePlaylist(pl.id, "Deep Chill");
    expect(useLibraryStore.getState().playlists[0].name).toBe("Deep Chill");
    await useLibraryStore.getState().toggleHomePin("playlist", pl.id);
    expect(useLibraryStore.getState().homePins).toEqual([
      { type: "playlist", id: pl.id },
    ]);
    await useLibraryStore.getState().deletePlaylist(pl.id);
    expect(useLibraryStore.getState().playlists).toHaveLength(0);
  });

  it("loads and updates settings in useSettingsStore", async () => {
    await useSettingsStore.getState().init();
    expect(useSettingsStore.getState().loaded).toBe(true);
    expect(useSettingsStore.getState().settings.themePreset).toBe("DYNAMIC_DARK");
  });

  it("updates volume, mute, next/prev track, and pinned track IDs", async () => {
    await usePlayerStore.getState().setVolume(0.45);
    expect(usePlayerStore.getState().playback.volume).toBe(0.45);
    await usePlayerStore.getState().toggleMute();
    expect(usePlayerStore.getState().playback.muted).toBe(true);
    await usePlayerStore.getState().nextTrack();
    expect(usePlayerStore.getState().playback.currentTrackId).toBe("t2");
    await usePlayerStore.getState().prevTrack();
    expect(usePlayerStore.getState().playback.currentTrackId).toBe("t1");
    await useLibraryStore.getState().togglePin("t1");
    expect(useLibraryStore.getState().pinnedTrackIds).toEqual(["t1"]);
  });

  it("toggles player UI drawer/modal flags and clears playback errors", () => {
    usePlayerStore.getState().setFullPlayerOpen(true);
    usePlayerStore.getState().setFullPlayerTab("artwork");
    usePlayerStore.getState().setQueueDrawerOpen(true);
    expect(usePlayerStore.getState().fullPlayerOpen).toBe(true);
    expect(usePlayerStore.getState().fullPlayerTab).toBe("artwork");
    expect(usePlayerStore.getState().queueDrawerOpen).toBe(true);
    usePlayerStore.setState({ playbackError: "Decode failed" });
    usePlayerStore.getState().clearPlaybackError();
    expect(usePlayerStore.getState().playbackError).toBeNull();
  });

  it("enqueues tracks and removes from queue via usePlayerStore", async () => {
    vi.mocked(api.enqueueTracks).mockResolvedValueOnce({
      items: [mockTrack("t1")],
      currentIndex: 0,
      shuffle: false,
      repeat: "off",
    });
    await usePlayerStore.getState().enqueueTracks(["t1"], false);
    expect(usePlayerStore.getState().queue.items).toHaveLength(1);

    vi.mocked(api.removeFromQueue).mockResolvedValueOnce(defaultQueue());
    await usePlayerStore.getState().removeFromQueue([0]);
    expect(usePlayerStore.getState().queue.items).toHaveLength(0);
  });

  it("updates equalizer and crossfade settings via useSettingsStore", async () => {
    await useSettingsStore.getState().updateCrossfade({
      enabled: true,
      durationMs: 4000,
      gapless: false,
      curve: "linear",
    });
    expect(useSettingsStore.getState().settings.crossfade.enabled).toBe(true);
    expect(useSettingsStore.getState().settings.crossfade.durationMs).toBe(4000);
  });

  it("defaults reduceAnimations to false and persists via setReduceAnimations", async () => {
    expect(useSettingsStore.getState().reduceAnimations).toBe(false);
    await useSettingsStore.getState().setReduceAnimations(true);
    expect(useSettingsStore.getState().reduceAnimations).toBe(true);
    expect(useSettingsStore.getState().settings.reduceAnimations).toBe(true);
    expect(api.saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ reduceAnimations: true })
    );
  });

  it("supports hybrid drill-down navHistory with navigateTopLevel, drillInto, and goBack", () => {
    const lib = useLibraryStore.getState();
    lib.navigateTopLevel("home");
    expect(useLibraryStore.getState().navHistory).toHaveLength(0);

    lib.drillInto({
      activeNav: "library",
      libraryTab: "albums",
      selectedAlbumId: "Currents",
      selectedFilter: { kind: "album", value: "Currents" },
      fromLabel: "Home",
    });

    const afterDrill = useLibraryStore.getState();
    expect(afterDrill.navHistory).toHaveLength(1);
    expect(afterDrill.navHistory[0].label).toBe("Home");
    expect(afterDrill.navDirection).toBe("forward");
    expect(afterDrill.selectedFilter).toEqual({ kind: "album", value: "Currents" });

    // Drill deeper into an artist from the album
    afterDrill.drillInto({
      activeNav: "library",
      libraryTab: "artists",
      selectedFilter: { kind: "artist", value: "Tame Impala" },
    });
    expect(useLibraryStore.getState().navHistory).toHaveLength(2);
    expect(useLibraryStore.getState().navHistory[1].label).toBe("Currents");

    // Go back restores album
    expect(useLibraryStore.getState().goBack()).toBe(true);
    expect(useLibraryStore.getState().navDirection).toBe("back");
    expect(useLibraryStore.getState().selectedFilter).toEqual({ kind: "album", value: "Currents" });

    // Go back restores Home
    expect(useLibraryStore.getState().goBack()).toBe(true);
    expect(useLibraryStore.getState().activeNav).toBe("home");
    expect(useLibraryStore.getState().navHistory).toHaveLength(0);

    // Go back when empty returns false
    expect(useLibraryStore.getState().goBack()).toBe(false);

    // Switching top-level tab clears history
    useLibraryStore.getState().drillInto({
      activeNav: "library",
      libraryTab: "albums",
      selectedFilter: { kind: "album", value: "Currents" },
    });
    expect(useLibraryStore.getState().navHistory).toHaveLength(1);
    useLibraryStore.getState().navigateTopLevel("library", "songs");
    expect(useLibraryStore.getState().navHistory).toHaveLength(0);
    expect(useLibraryStore.getState().selectedFilter).toBeNull();
  });

  it("defaults lyricsSource to spicy and persists switching to metadata", async () => {
    expect(useSettingsStore.getState().lyricsSource).toBe("spicy");
    await useSettingsStore.getState().setLyricsSource("metadata");
    expect(useSettingsStore.getState().lyricsSource).toBe("metadata");
    expect(useSettingsStore.getState().settings.lyricsSource).toBe("metadata");
    expect(api.saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ lyricsSource: "metadata" })
    );
  });

  it("ignores stale togglePlayPause IPC response when newer playback:state event arrives first", async () => {
    stateHandlers.length = 0;
    const unlisten = await usePlayerStore.getState().init();

    let resolveToggle!: (v: PlaybackState) => void;
    vi.mocked(api.togglePlayPause).mockReturnValueOnce(
      new Promise<PlaybackState>((r) => {
        resolveToggle = r;
      })
    );

    const togglePromise = usePlayerStore.getState().togglePlayPause();
    // Authoritative event arrives with paused status while IPC call is still in flight
    stateHandlers[0]?.({
      ...defaultPlayback(),
      status: "paused",
      currentTrackId: "t1",
      currentTrack: mockTrack("t1"),
    });
    expect(usePlayerStore.getState().playback.status).toBe("paused");

    // Stale IPC return resolves with old "playing" status — must NOT clobber "paused"
    resolveToggle({
      ...defaultPlayback(),
      status: "playing",
      currentTrackId: "t1",
      currentTrack: mockTrack("t1"),
    });
    await togglePromise;
    expect(usePlayerStore.getState().playback.status).toBe("paused");
    unlisten();
  });

  it("remembers Settings Library & Folders tab when closing Duplicates opened from Settings", () => {
    const lib = useLibraryStore.getState();
    lib.openDialog("settings");
    lib.setSettingsTab("library");
    lib.openDialog("duplicates", "settings");

    expect(useLibraryStore.getState().activeDialog).toBe("duplicates");
    expect(useLibraryStore.getState().dialogReturnTarget).toBe("settings");
    expect(useLibraryStore.getState().settingsTab).toBe("library");

    // Closing Duplicates returns to Settings with Library & Folders tab preserved
    useLibraryStore.getState().openDialog(useLibraryStore.getState().dialogReturnTarget);
    expect(useLibraryStore.getState().activeDialog).toBe("settings");
    expect(useLibraryStore.getState().dialogReturnTarget).toBeNull();
    expect(useLibraryStore.getState().settingsTab).toBe("library");

    // Opening Duplicates directly from Library closes to null
    useLibraryStore.getState().openDialog("duplicates");
    useLibraryStore.getState().openDialog(useLibraryStore.getState().dialogReturnTarget);
    expect(useLibraryStore.getState().activeDialog).toBeNull();
  });

  it("ignores stale init() library load when refreshLibrary() runs during initial load", async () => {
    let resolveInitialTracks!: (tracks: Track[]) => void;
    vi.mocked(api.getTracks)
      .mockReturnValueOnce(
        new Promise<Track[]>((resolve) => {
          resolveInitialTracks = resolve;
        })
      )
      .mockResolvedValueOnce([mockTrack("fresh-1"), mockTrack("fresh-2")]);

    const initPromise = useLibraryStore.getState().init();
    await vi.waitFor(() => {
      expect(progressHandlers).toHaveLength(1);
    });
    expect(useLibraryStore.getState().loading).toBe(true);

    // Watcher emits scanning: false before initial Promise.all resolves
    progressHandlers[0]({ scanning: false, scanned: 2, total: 2 });
    await vi.waitFor(() => {
      expect(useLibraryStore.getState().tracks.map((t) => t.id)).toEqual([
        "fresh-1",
        "fresh-2",
      ]);
    });
    expect(useLibraryStore.getState().loading).toBe(false);

    // Stale initial load resolves afterward — must NOT overwrite fresh data
    resolveInitialTracks([mockTrack("stale-1")]);
    const unlisten = await initPromise;
    expect(useLibraryStore.getState().tracks.map((t) => t.id)).toEqual([
      "fresh-1",
      "fresh-2",
    ]);
    expect(useLibraryStore.getState().loading).toBe(false);
    unlisten();
  });

  it("ignores stale refreshLibrary() response when a newer refresh completes first", async () => {
    let resolveFirst!: (tracks: Track[]) => void;
    vi.mocked(api.getTracks)
      .mockReturnValueOnce(
        new Promise<Track[]>((resolve) => {
          resolveFirst = resolve;
        })
      )
      .mockResolvedValueOnce([mockTrack("newest")]);

    const first = useLibraryStore.getState().refreshLibrary();
    await useLibraryStore.getState().refreshLibrary();
    expect(useLibraryStore.getState().tracks.map((t) => t.id)).toEqual(["newest"]);

    resolveFirst([mockTrack("older")]);
    await first;
    expect(useLibraryStore.getState().tracks.map((t) => t.id)).toEqual(["newest"]);
  });
});
