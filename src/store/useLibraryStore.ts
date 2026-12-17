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
export type DialogType =
  | null
  | "equalizer"
  | "settings"
  | "stats"
  | "duplicates"
  | "sleepTimer";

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
  searchQuery: string;
  sortBy: SortField;
  sortDir: "asc" | "desc";

  activeDialog: DialogType;
  tagEditorTrack: Track | null;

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
  removeTrackFromPlaylist: (playlistId: string, trackId: string) => Promise<void>;
  deletePlaylist: (playlistId: string) => Promise<void>;

  setActiveNav: (nav: NavSection) => void;
  setLibraryTab: (tab: LibraryTab) => void;
  setSelectedPlaylistId: (id: string | null) => void;
  setSelectedAlbumId: (id: string | null) => void;
  setSearchQuery: (query: string) => void;
  setSort: (field: SortField) => void;
  openDialog: (dialog: DialogType) => void;
  openTagEditor: (track: Track | null) => void;
}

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
  searchQuery: "",
  sortBy: "addedAt",
  sortDir: "desc",

  activeDialog: null,
  tagEditorTrack: null,

  init: async () => {
    set({ loading: true });
    try {
      const [tracks, playlists, pinnedTrackIds, homePins] = await Promise.all([
        api.getTracks(),
        api.getPlaylists(),
        api.getPinnedTrackIds(),
        api.getHomePins(),
      ]);
      set({ tracks, playlists, pinnedTrackIds, homePins, loading: false });
    } catch {
      set({ loading: false });
    }

    const unlistenProgress = await api.onLibraryProgress((scanProgress) => {
      set({ scanProgress });
      if (!scanProgress.scanning) {
        void get().refreshLibrary();
      }
    });

    return () => {
      unlistenProgress();
    };
  },

  refreshLibrary: async () => {
    const [tracks, playlists, pinnedTrackIds, homePins] = await Promise.all([
      api.getTracks(),
      api.getPlaylists(),
      api.getPinnedTrackIds(),
      api.getHomePins(),
    ]);
    set({ tracks, playlists, pinnedTrackIds, homePins });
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
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  setSort: (field) =>
    set((s) => ({
      sortBy: field,
      sortDir: s.sortBy === field && s.sortDir === "asc" ? "desc" : "asc",
    })),
  openDialog: (activeDialog) => set({ activeDialog }),
  openTagEditor: (tagEditorTrack) => set({ tagEditorTrack }),
}));
