import { create } from "zustand";
import { api } from "../api/tauri";
import type {
  HomePin,
  LibraryScanProgress,
  Playlist,
  TagUpdateInput,
  Track,
} from "../types/ipc";
import type { SortField } from "../utils/libraryIndex";

export type { SortField };
export type NavSection = "home" | "library" | "liked" | "search";
export type LibraryTab = "songs" | "albums" | "artists" | "playlists" | "folders";
export type LibraryFilter =
  | { kind: "album" | "artist" | "folder"; value: string }
  | null;

export interface NavHistoryEntry {
  activeNav: NavSection;
  libraryTab: LibraryTab;
  selectedPlaylistId: string | null;
  selectedAlbumId: string | null;
  selectedFilter: LibraryFilter;
  label: string;
}

export interface DrillTarget {
  activeNav?: NavSection;
  libraryTab?: LibraryTab;
  selectedPlaylistId?: string | null;
  selectedAlbumId?: string | null;
  selectedFilter?: LibraryFilter;
  fromLabel?: string;
}

function deriveCurrentLabel(state: {
  activeNav: NavSection;
  libraryTab: LibraryTab;
  selectedPlaylistId: string | null;
  selectedFilter: LibraryFilter;
  playlists: Playlist[];
}): string {
  if (state.selectedFilter) {
    if (state.selectedFilter.kind === "folder") {
      const leaf = state.selectedFilter.value
        .split(/[/\\]/)
        .filter(Boolean)
        .pop();
      return leaf || state.selectedFilter.value;
    }
    return state.selectedFilter.value;
  }
  if (state.selectedPlaylistId) {
    const pl = state.playlists.find((p) => p.id === state.selectedPlaylistId);
    return pl?.name || "Playlist";
  }
  if (state.activeNav === "home") return "Home";
  if (state.activeNav === "liked") return "Liked songs";
  if (state.activeNav === "search") return "Search";
  switch (state.libraryTab) {
    case "songs":
      return "Tracks";
    case "albums":
      return "Albums";
    case "artists":
      return "Artists";
    case "playlists":
      return "Playlists";
    case "folders":
      return "Folders";
  }
}
export type DialogType =
  | null
  | "equalizer"
  | "settings"
  | "stats"
  | "duplicates"
  | "sleepTimer";

export type SettingsTabId =
  | "audio"
  | "library"
  | "lyrics"
  | "appearance"
  | "keybindings"
  | "stats"
  | "about";

interface LibraryStore {
  tracks: Track[];
  playlists: Playlist[];
  pinnedTrackIds: string[];
  homePins: HomePin[];
  scanProgress: LibraryScanProgress;
  loading: boolean;

  activeNav: NavSection;
  libraryTab: LibraryTab;
  selectedPlaylistId: string | null;
  selectedAlbumId: string | null;
  selectedFilter: LibraryFilter;
  navHistory: NavHistoryEntry[];
  navDirection: "forward" | "back";
  searchQuery: string;
  sortBy: SortField;
  sortDir: "asc" | "desc";

  activeDialog: DialogType;
  dialogReturnTarget: DialogType;
  settingsTab: SettingsTabId;
  tagEditorTrack: Track | null;
  playlistPickerTrackIds: string[] | null;

  init: () => Promise<() => void>;
  refreshLibrary: () => Promise<void>;
  scanFolders: (folders?: string[]) => Promise<void>;
  toggleLike: (trackId: string) => Promise<void>;
  togglePin: (trackId: string) => Promise<void>;
  toggleHomePin: (pinType: "album" | "playlist", id: string) => Promise<void>;
  moveHomePin: (pinType: "album" | "playlist", id: string, delta: number) => Promise<void>;
  updateTags: (input: TagUpdateInput) => Promise<void>;
  deleteTrack: (trackId: string, deleteFile?: boolean) => Promise<void>;
  createPlaylist: (name: string, trackIds?: string[]) => Promise<Playlist>;
  renamePlaylist: (playlistId: string, name: string) => Promise<void>;
  addTrackToPlaylist: (playlistId: string, trackId: string) => Promise<void>;
  addTracksToPlaylist: (playlistId: string, trackIds: string[]) => Promise<void>;
  removeTrackFromPlaylist: (playlistId: string, trackId: string) => Promise<void>;
  deletePlaylist: (playlistId: string) => Promise<void>;

  setActiveNav: (nav: NavSection) => void;
  setLibraryTab: (tab: LibraryTab) => void;
  setSelectedPlaylistId: (id: string | null) => void;
  setSelectedAlbumId: (id: string | null) => void;
  setSelectedFilter: (filter: LibraryFilter) => void;
  navigateTopLevel: (nav: NavSection, tab?: LibraryTab) => void;
  drillInto: (target: DrillTarget) => void;
  goBack: () => boolean;
  setSearchQuery: (query: string) => void;
  setSort: (field: SortField) => void;
  openDialog: (dialog: DialogType, returnTo?: DialogType) => void;
  setSettingsTab: (tab: SettingsTabId) => void;
  openTagEditor: (track: Track | null) => void;
  openPlaylistPicker: (trackIds: string[] | null) => void;
}

let libraryLoadSeq = 0;

export const useLibraryStore = create<LibraryStore>((set, get) => ({
  tracks: [],
  playlists: [],
  pinnedTrackIds: [],
  homePins: [],
  scanProgress: { scanning: false, scanned: 0, total: 0 },
  loading: false,

  activeNav: "home",
  libraryTab: "songs",
  selectedPlaylistId: null,
  selectedAlbumId: null,
  selectedFilter: null,
  navHistory: [],
  navDirection: "forward",
  searchQuery: "",
  sortBy: "addedAt",
  sortDir: "desc",

  activeDialog: null,
  dialogReturnTarget: null,
  settingsTab: "audio",
  tagEditorTrack: null,
  playlistPickerTrackIds: null,

  init: async () => {
    set({ loading: true });
    // Subscribe before loading initial tracks so background watcher updates cannot be missed.
    const unlistenProgress = await api.onLibraryProgress((scanProgress) => {
      set({ scanProgress });
      if (!scanProgress.scanning) {
        void get().refreshLibrary();
      }
    });

    const seq = ++libraryLoadSeq;
    try {
      const [tracks, playlists, pinnedTrackIds, homePins] = await Promise.all([
        api.getTracks(),
        api.getPlaylists(),
        api.getPinnedTrackIds(),
        api.getHomePins(),
      ]);
      if (seq === libraryLoadSeq) {
        set({ tracks, playlists, pinnedTrackIds, homePins, loading: false });
      }
    } catch {
      if (seq === libraryLoadSeq) {
        set({ loading: false });
      }
    }

    return () => {
      unlistenProgress();
    };
  },

  refreshLibrary: async () => {
    const seq = ++libraryLoadSeq;
    try {
      const [tracks, playlists, pinnedTrackIds, homePins] = await Promise.all([
        api.getTracks(),
        api.getPlaylists(),
        api.getPinnedTrackIds(),
        api.getHomePins(),
      ]);
      if (seq === libraryLoadSeq) {
        set({ tracks, playlists, pinnedTrackIds, homePins, loading: false });
      }
    } catch (err) {
      if (seq === libraryLoadSeq) {
        set({ loading: false });
      }
      throw err;
    }
  },

  scanFolders: async (folders) => {
    set({
      scanProgress: { scanning: true, scanned: 0, total: get().tracks.length },
    });
    const tracks = await api.scanFolders(folders);
    set({
      tracks,
      scanProgress: { scanning: false, scanned: tracks.length, total: tracks.length },
    });
  },

  toggleLike: async (trackId) => {
    const target = get().tracks.find((t) => t.id === trackId);
    if (!target) return;
    const updated = await api.toggleLikeTrack(trackId, !target.liked);
    set((s) => ({
      tracks: s.tracks.map((t) => (t.id === trackId ? updated : t)),
    }));
  },

  togglePin: async (trackId) => {
    const pinnedTrackIds = await api.togglePinTrack(trackId);
    set({ pinnedTrackIds });
  },

  toggleHomePin: async (pinType, id) => {
    const homePins = await api.toggleHomePin(pinType, id);
    set((s) => ({
      homePins,
      playlists:
        pinType === "playlist"
          ? s.playlists.map((p) =>
              p.id === id
                ? {
                    ...p,
                    pinned: homePins.some(
                      (hp) => hp.type === "playlist" && hp.id === id
                    ),
                  }
                : p
            )
          : s.playlists,
    }));
  },

  moveHomePin: async (pinType, id, delta) => {
    const homePins = await api.moveHomePin(pinType, id, delta);
    set({ homePins });
  },

  updateTags: async (input) => {
    const updated = await api.updateTrackTags(input);
    set((s) => ({
      tracks: s.tracks.map((t) => (t.id === updated.id ? updated : t)),
      tagEditorTrack: null,
    }));
  },

  deleteTrack: async (trackId, deleteFile = false) => {
    await api.deleteTrack(trackId, deleteFile);
    set((s) => ({
      tracks: s.tracks.filter((t) => t.id !== trackId),
      pinnedTrackIds: s.pinnedTrackIds.filter((id) => id !== trackId),
    }));
  },

  createPlaylist: async (name, trackIds = []) => {
    const created = await api.createPlaylist(name, trackIds);
    set((s) => ({ playlists: [...s.playlists, created] }));
    return created;
  },

  renamePlaylist: async (playlistId, name) => {
    const updated = await api.renamePlaylist(playlistId, name);
    set((s) => ({
      playlists: s.playlists.map((p) => (p.id === playlistId ? updated : p)),
    }));
  },

  addTrackToPlaylist: async (playlistId, trackId) => {
    const updated = await api.addTrackToPlaylist(playlistId, trackId);
    set((s) => ({
      playlists: s.playlists.map((p) => (p.id === playlistId ? updated : p)),
    }));
  },

  addTracksToPlaylist: async (playlistId, trackIds) => {
    const target = get().playlists.find((p) => p.id === playlistId);
    const existing = new Set(target?.trackIds ?? []);
    let latest = target ?? null;
    for (const id of trackIds) {
      if (!existing.has(id)) {
        existing.add(id);
        latest = await api.addTrackToPlaylist(playlistId, id);
      }
    }
    if (latest) {
      const updated = latest;
      set((s) => ({
        playlists: s.playlists.map((p) => (p.id === playlistId ? updated : p)),
      }));
    }
  },

  removeTrackFromPlaylist: async (playlistId, trackId) => {
    const updated = await api.removeTrackFromPlaylist(playlistId, trackId);
    set((s) => ({
      playlists: s.playlists.map((p) => (p.id === playlistId ? updated : p)),
    }));
  },

  deletePlaylist: async (playlistId) => {
    await api.deletePlaylist(playlistId);
    set((s) => ({
      playlists: s.playlists.filter((p) => p.id !== playlistId),
      selectedPlaylistId: s.selectedPlaylistId === playlistId ? null : s.selectedPlaylistId,
      homePins: s.homePins.filter(
        (hp) => !(hp.type === "playlist" && hp.id === playlistId)
      ),
    }));
  },

  setActiveNav: (activeNav) => set({ activeNav }),
  setLibraryTab: (libraryTab) => set({ libraryTab }),
  setSelectedPlaylistId: (selectedPlaylistId) => set({ selectedPlaylistId }),
  setSelectedAlbumId: (selectedAlbumId) => set({ selectedAlbumId }),
  setSelectedFilter: (selectedFilter) => set({ selectedFilter }),
  navigateTopLevel: (nav, tab) =>
    set((s) => ({
      activeNav: nav,
      libraryTab: tab ?? s.libraryTab,
      selectedPlaylistId: null,
      selectedAlbumId: null,
      selectedFilter: null,
      searchQuery: "",
      navHistory: [],
      navDirection: "forward",
    })),
  drillInto: (target) =>
    set((s) => {
      const nextNav = target.activeNav ?? s.activeNav;
      const nextTab = target.libraryTab ?? s.libraryTab;
      const nextPlaylistId =
        target.selectedPlaylistId !== undefined ? target.selectedPlaylistId : null;
      const nextAlbumId =
        target.selectedAlbumId !== undefined ? target.selectedAlbumId : null;
      const nextFilter =
        target.selectedFilter !== undefined ? target.selectedFilter : null;

      const sameRoute =
        s.activeNav === nextNav &&
        s.libraryTab === nextTab &&
        s.selectedPlaylistId === nextPlaylistId &&
        s.selectedAlbumId === nextAlbumId &&
        s.selectedFilter?.kind === nextFilter?.kind &&
        s.selectedFilter?.value === nextFilter?.value;
      if (sameRoute) return s;

      const snapshot: NavHistoryEntry = {
        activeNav: s.activeNav,
        libraryTab: s.libraryTab,
        selectedPlaylistId: s.selectedPlaylistId,
        selectedAlbumId: s.selectedAlbumId,
        selectedFilter: s.selectedFilter,
        label: target.fromLabel || deriveCurrentLabel(s),
      };

      return {
        activeNav: nextNav,
        libraryTab: nextTab,
        selectedPlaylistId: nextPlaylistId,
        selectedAlbumId: nextAlbumId,
        selectedFilter: nextFilter,
        navHistory: [...s.navHistory.slice(-24), snapshot],
        navDirection: "forward",
      };
    }),
  goBack: () => {
    const s = get();
    if (s.navHistory.length === 0) return false;
    const prev = s.navHistory[s.navHistory.length - 1];
    set({
      activeNav: prev.activeNav,
      libraryTab: prev.libraryTab,
      selectedPlaylistId: prev.selectedPlaylistId,
      selectedAlbumId: prev.selectedAlbumId,
      selectedFilter: prev.selectedFilter,
      navHistory: s.navHistory.slice(0, -1),
      navDirection: "back",
    });
    return true;
  },
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  setSort: (field) =>
    set((s) => ({
      sortBy: field,
      sortDir: s.sortBy === field && s.sortDir === "asc" ? "desc" : "asc",
    })),
  openDialog: (activeDialog, returnTo = null) =>
    set({
      activeDialog,
      dialogReturnTarget: returnTo,
    }),
  setSettingsTab: (settingsTab) => set({ settingsTab }),
  openTagEditor: (tagEditorTrack) => set({ tagEditorTrack }),
  openPlaylistPicker: (playlistPickerTrackIds) => set({ playlistPickerTrackIds }),
}));
