import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useLibraryStore } from "../store/useLibraryStore";
import { usePlayerStore } from "../store/usePlayerStore";
import { useSettingsStore } from "../store/useSettingsStore";
import type { Track } from "../types/ipc";
import {
  ArtistNames,
  LibraryIndex,
  SORT_OPTIONS,
  countLabel,
  folderLeafName,
  parentDir,
  sortTracks,
  type SortField,
  type SortOrder,
} from "../utils/libraryIndex";
import { useVirtualList } from "../utils/useVirtualList";
import { Artwork } from "./Artwork";
import { AutoHideListScrollbar } from "./AutoHideListScrollbar";
import {
  ContextMenu,
  type ContextMenuAnchor,
  type ContextMenuEntry,
} from "./ContextMenu";
import { Icon, type IconName } from "./Icon";
import { TrackRow } from "./TrackRow";

interface LibraryGroupItem {
  id: string;
  title: string;
  subtitle: string;
  artworkPath: string | null;
  accentColor: string | null;
  tracks: Track[];
}

function CollectionGridCard({
  group,
  kind,
  isPinned,
  onOpen,
  onPlayAll,
  onPlayNext,
  onAddToQueue,
  onAddToPlaylist,
  onTogglePin,
  onRenamePlaylist,
  onDeletePlaylist,
  onRemoveFolder,
}: {
  group: LibraryGroupItem;
  kind: "albums" | "artists" | "playlists" | "folders";
  isPinned: boolean;
  onOpen: () => void;
  onPlayAll: () => void;
  onPlayNext: () => void;
  onAddToQueue: () => void;
  onAddToPlaylist?: () => void;
  onTogglePin?: () => void;
  onRenamePlaylist?: () => void;
  onDeletePlaylist?: () => void;
  onRemoveFolder?: () => void;
}) {
  const [menuAnchor, setMenuAnchor] = useState<ContextMenuAnchor | null>(null);
  const moreBtnRef = useRef<HTMLButtonElement | null>(null);
  const hasTracks = group.tracks.length > 0;

  const openIcon: IconName =
    kind === "albums"
      ? "album"
      : kind === "playlists"
        ? "playlist"
        : kind === "artists"
          ? "artist"
          : "folder";
  const singularLabel =
    kind === "albums"
      ? "album"
      : kind === "playlists"
        ? "playlist"
        : kind === "artists"
          ? "artist"
          : "folder";

  const entries = useMemo<ContextMenuEntry[]>(() => {
    const list: ContextMenuEntry[] = [
      {
        id: "open",
        label: `Open ${singularLabel}`,
        icon: openIcon,
        onSelect: onOpen,
      },
      {
        id: "play",
        label: "Play all",
        icon: "play",
        disabled: !hasTracks,
        onSelect: onPlayAll,
      },
      {
        id: "play-next",
        label: "Play next",
        icon: "next",
        disabled: !hasTracks,
        onSelect: onPlayNext,
      },
      {
        id: "add-queue",
        label: "Add to queue",
        icon: "queue",
        disabled: !hasTracks,
        onSelect: onAddToQueue,
      },
    ];

    if (onAddToPlaylist) {
      list.push({
        id: "add-playlist",
        label: "Add to playlist",
        icon: "playlist_add",
        disabled: !hasTracks,
        onSelect: onAddToPlaylist,
      });
    }

    if (onTogglePin) {
      list.push(
        { type: "divider", id: "div-pin" },
        {
          id: "pin",
          label: isPinned ? "Unpin from Home" : "Pin to Home",
          icon: isPinned ? "unpin" : "pin",
          onSelect: onTogglePin,
        }
      );
    }

    if (onRenamePlaylist || onDeletePlaylist) {
      list.push({ type: "divider", id: "div-pl-manage" });
      if (onRenamePlaylist) {
        list.push({
          id: "rename",
          label: "Rename playlist",
          icon: "info",
          onSelect: onRenamePlaylist,
        });
      }
      if (onDeletePlaylist) {
        list.push({
          id: "delete",
          label: "Delete playlist",
          icon: "remove",
          danger: true,
          onSelect: onDeletePlaylist,
        });
      }
    }

    if (onRemoveFolder) {
      list.push(
        { type: "divider", id: "div-folder" },
        {
          id: "remove-folder",
          label: "Remove folder",
          icon: "remove",
          danger: true,
          onSelect: onRemoveFolder,
        }
      );
    }

    return list;
  }, [
    singularLabel,
    openIcon,
    onOpen,
    hasTracks,
    onPlayAll,
    onPlayNext,
    onAddToQueue,
    onAddToPlaylist,
    onTogglePin,
    isPinned,
    onRenamePlaylist,
    onDeletePlaylist,
    onRemoveFolder,
  ]);

  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onOpen}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onOpen();
        }
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
        setMenuAnchor({ kind: "point", x: e.clientX, y: e.clientY });
      }}
      className="m3-card group relative text-center p-4 rounded-[20px] flex flex-col items-center gap-2 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
      style={{ backgroundColor: "var(--surface-1)" }}
    >
      <div className="relative w-full h-[116px] flex items-center justify-center">
        <div className="overflow-hidden rounded-[28px]">
          <Artwork
            artworkPath={group.artworkPath}
            accentColor={group.accentColor}
            alt={group.title}
            size="lg"
            rounded="rounded-[28px]"
            className="m3-card-art !w-[112px] !h-[112px]"
          />
        </div>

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
          className="m3-icon-btn absolute right-0 top-0 w-7 h-7 rounded-full flex items-center justify-center cursor-pointer"
          style={{ color: "var(--text-primary)" }}
          aria-label={`Options for ${group.title}`}
          title="Options"
        >
          <Icon name="more" size={20} className="relative z-10" />
        </button>

        <button
          type="button"
          disabled={!hasTracks}
          onClick={(e) => {
            e.stopPropagation();
            onPlayAll();
          }}
          className="absolute right-0 bottom-0 w-8 h-8 rounded-full flex items-center justify-center shadow-md opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-all duration-150 hover:scale-105 active:scale-95 disabled:opacity-0 cursor-pointer"
          style={{
            backgroundColor: "var(--accent)",
            color: "var(--on-accent)",
          }}
          aria-label={`Play ${group.title}`}
          title="Play"
        >
          <Icon name="play" size={18} />
        </button>
      </div>

      <div className="w-full text-[14px] leading-[20px] font-medium truncate">
        {group.title}
      </div>
      <div
        className="w-full text-[11px] leading-[16px] truncate"
        style={{ color: "var(--text-secondary)" }}
      >
        {group.subtitle}
      </div>

      <ContextMenu
        anchor={menuAnchor}
        entries={entries}
        onClose={() => setMenuAnchor(null)}
        triggerRef={moreBtnRef}
        ariaLabel={`${group.title} options`}
      />
    </div>
  );
}

interface LibraryViewProps {
  canGoBack?: boolean;
  onBack?: () => void;
}

export function LibraryView({ canGoBack = true, onBack }: LibraryViewProps) {
  const activeNav = useLibraryStore((s) => s.activeNav);
  const libraryTab = useLibraryStore((s) => s.libraryTab);
  const tracks = useLibraryStore((s) => s.tracks);
  const playlists = useLibraryStore((s) => s.playlists);
  const homePins = useLibraryStore((s) => s.homePins);
  const selectedPlaylistId = useLibraryStore((s) => s.selectedPlaylistId);
  const selectedFilter = useLibraryStore((s) => s.selectedFilter);
  const navHistory = useLibraryStore((s) => s.navHistory);
  const navDirection = useLibraryStore((s) => s.navDirection);
  const searchQuery = useLibraryStore((s) => s.searchQuery);
  const sortBy = useLibraryStore((s) => s.sortBy);
  const sortDir = useLibraryStore((s) => s.sortDir);
  const scanProgress = useLibraryStore((s) => s.scanProgress);

  const setActiveNav = useLibraryStore((s) => s.setActiveNav);
  const setSelectedPlaylistId = useLibraryStore((s) => s.setSelectedPlaylistId);
  const setSelectedFilter = useLibraryStore((s) => s.setSelectedFilter);
  const drillInto = useLibraryStore((s) => s.drillInto);
  const goBack = useLibraryStore((s) => s.goBack);
  const setSearchQuery = useLibraryStore((s) => s.setSearchQuery);
  const setSort = useLibraryStore((s) => s.setSort);
  const createPlaylist = useLibraryStore((s) => s.createPlaylist);
  const renamePlaylist = useLibraryStore((s) => s.renamePlaylist);
  const removeTrackFromPlaylist = useLibraryStore((s) => s.removeTrackFromPlaylist);
  const deletePlaylist = useLibraryStore((s) => s.deletePlaylist);
  const toggleHomePin = useLibraryStore((s) => s.toggleHomePin);
  const openDialog = useLibraryStore((s) => s.openDialog);
  const openPlaylistPicker = useLibraryStore((s) => s.openPlaylistPicker);
  const scanFolders = useLibraryStore((s) => s.scanFolders);
  const addFolder = useSettingsStore((s) => s.addFolder);
  const removeFolder = useSettingsStore((s) => s.removeFolder);
  const playTrack = usePlayerStore((s) => s.playTrack);
  const enqueueTracks = usePlayerStore((s) => s.enqueueTracks);

  const [searchOpen, setSearchOpen] = useState(activeNav === "search");
  const [sortMenuAnchor, setSortMenuAnchor] = useState<ContextMenuAnchor | null>(null);
  const sortBtnRef = useRef<HTMLButtonElement | null>(null);
  const [newPlaylistModal, setNewPlaylistModal] = useState(false);
  const [renameTargetPlaylist, setRenameTargetPlaylist] = useState<{
    id: string;
    name: string;
  } | null>(null);
  const [renamePlaylistName, setRenamePlaylistName] = useState("");
  const [deleteTargetPlaylist, setDeleteTargetPlaylist] = useState<{
    id: string;
    name: string;
  } | null>(null);
  const [newPlaylistName, setNewPlaylistName] = useState("");
  const [playlistSorted, setPlaylistSorted] = useState(false);
  const [albumSortOverride, setAlbumSortOverride] = useState<{
    sortBy: SortField;
    sortDir: SortOrder;
  } | null>(null);
  const listScrollRef = useRef<HTMLDivElement | null>(null);

  const activeAlbumId =
    selectedFilter?.kind === "album" ? selectedFilter.value : null;

  useEffect(() => {
    setPlaylistSorted(false);
  }, [selectedPlaylistId]);

  useEffect(() => {
    setAlbumSortOverride(null);
  }, [activeAlbumId]);

  useEffect(() => {
    if (activeNav === "search") {
      setSearchOpen(true);
    }
  }, [activeNav]);

  const activePlaylist = useMemo(
    () => playlists.find((p) => p.id === selectedPlaylistId) ?? null,
    [playlists, selectedPlaylistId]
  );

  const allAlbums = useMemo(() => LibraryIndex.albums(tracks), [tracks]);
  const allArtists = useMemo(() => LibraryIndex.artists(tracks), [tracks]);

  const isAlbumDetail = selectedFilter?.kind === "album";
  const effectiveSortBy: SortField = isAlbumDetail
    ? (albumSortOverride?.sortBy ?? "trackNum")
    : sortBy;
  const effectiveSortDir: SortOrder = isAlbumDetail
    ? (albumSortOverride?.sortDir ?? "asc")
    : sortDir;

  const filteredAndSortedTracks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const albumTrackIds =
      selectedFilter?.kind === "album"
        ? new Set(
            allAlbums
              .find((a) => a.id === selectedFilter.value)
              ?.tracks.map((t) => t.id) ?? []
          )
        : null;

    const list = tracks.filter((t) => {
      if (activeNav === "liked" && !t.liked) return false;
      if (selectedFilter) {
        if (selectedFilter.kind === "album" && albumTrackIds) {
          if (!albumTrackIds.has(t.id)) return false;
        }
        if (selectedFilter.kind === "artist") {
          const split = ArtistNames.split(t.artist);
          const keys = (split.length > 0 ? split : ["Unknown artist"]).map((a) =>
            ArtistNames.key(a)
          );
          if (!keys.includes(ArtistNames.key(selectedFilter.value))) return false;
        }
        if (
          selectedFilter.kind === "folder" &&
          parentDir(t.path) !== selectedFilter.value
        ) {
          return false;
        }
      }
      if (!q) return true;
      return (
        t.title.toLowerCase().includes(q) ||
        t.artist.toLowerCase().includes(q) ||
        t.album.toLowerCase().includes(q) ||
        t.path.toLowerCase().includes(q) ||
        t.genre.toLowerCase().includes(q)
      );
    });

    return sortTracks(list, effectiveSortBy, effectiveSortDir);
  }, [
    tracks,
    allAlbums,
    activeNav,
    selectedFilter,
    searchQuery,
    effectiveSortBy,
    effectiveSortDir,
  ]);

  const albums = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return allAlbums.filter(
      (a) =>
        !q ||
        a.title.toLowerCase().includes(q) ||
        a.subtitle.toLowerCase().includes(q) ||
        a.tracks.some((t) => t.title.toLowerCase().includes(q))
    );
  }, [allAlbums, searchQuery]);

  const artists = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return allArtists.filter(
      (a) =>
        !q ||
        a.title.toLowerCase().includes(q) ||
        a.tracks.some((t) => t.title.toLowerCase().includes(q))
    );
  }, [allArtists, searchQuery]);

  const folders = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const map = new Map<string, Track[]>();
    for (const t of tracks) {
      const dir = parentDir(t.path);
      const list = map.get(dir) ?? [];
      list.push(t);
      map.set(dir, list);
    }
    return [...map.entries()]
      .map(([dir, items]) => ({
        id: dir,
        title: folderLeafName(dir),
        subtitle: `${countLabel(items.length, "track")} · ${dir}`,
        artworkPath: items.find((t) => t.artworkPath)?.artworkPath ?? null,
        accentColor: items.find((t) => t.accentColor)?.accentColor ?? null,
        tracks: items,
      }))
      .filter(
        (f) =>
          !q ||
          f.title.toLowerCase().includes(q) ||
          f.id.toLowerCase().includes(q) ||
          f.tracks.some((t) => t.title.toLowerCase().includes(q))
      )
      .sort((a, b) => a.title.localeCompare(b.title));
  }, [tracks, searchQuery]);

  const playlistGroups = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const trackById = new Map(tracks.map((t) => [t.id, t]));
    return playlists
      .map((pl) => {
        const items = pl.trackIds
          .map((id) => trackById.get(id))
          .filter((t): t is Track => Boolean(t));
        return {
          id: pl.id,
          title: pl.name,
          subtitle: `${items.length} of ${pl.trackIds.length} tracks available`,
          artworkPath: items.find((t) => t.artworkPath)?.artworkPath ?? null,
          accentColor: items.find((t) => t.accentColor)?.accentColor ?? null,
          tracks: items,
        };
      })
      .filter(
        (g) =>
          !q ||
          g.title.toLowerCase().includes(q) ||
          g.tracks.some((t) => t.title.toLowerCase().includes(q))
      );
  }, [playlists, tracks, searchQuery]);

  const activePlaylistTracks = useMemo(() => {
    if (!activePlaylist) return [];
    const trackById = new Map(tracks.map((t) => [t.id, t]));
    const q = searchQuery.trim().toLowerCase();
    return activePlaylist.trackIds
      .map((id) => trackById.get(id))
      .filter((t): t is Track => Boolean(t))
      .filter(
        (t) =>
          !q ||
          t.title.toLowerCase().includes(q) ||
          t.artist.toLowerCase().includes(q) ||
          t.album.toLowerCase().includes(q)
      );
  }, [activePlaylist, tracks, searchQuery]);

  const handleAddFolder = async () => {
    try {
      const selected = await openFileDialog({
        directory: true,
        multiple: false,
      });
      if (typeof selected === "string" && selected.trim()) {
        await addFolder(selected);
        await scanFolders([selected]);
      }
    } catch {
      // ignore cancelled dialog
    }
  };

  const handleCreatePlaylist = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = newPlaylistName.trim();
    if (!trimmed) return;
    const pl = await createPlaylist(trimmed);
    setNewPlaylistName("");
    setNewPlaylistModal(false);
    setSelectedPlaylistId(pl.id);
  };

  const handleBack = () => {
    if (goBack()) {
      return;
    }
    if (onBack) {
      onBack();
      return;
    }
    setActiveNav("home");
  };

  const inCollection =
    activeNav === "library" &&
    (libraryTab === "albums" ||
      libraryTab === "artists" ||
      libraryTab === "playlists" ||
      libraryTab === "folders");

  const showGroups =
    inCollection && selectedFilter === null && activePlaylist === null;

  const visibleGroups: LibraryGroupItem[] =
    libraryTab === "albums"
      ? albums
      : libraryTab === "artists"
        ? artists
        : libraryTab === "playlists"
          ? playlistGroups
          : libraryTab === "folders"
            ? folders
            : [];

  const countInHeader =
    selectedFilter === null &&
    activePlaylist === null &&
    activeNav === "library" &&
    (libraryTab === "songs" ||
      libraryTab === "albums" ||
      libraryTab === "artists");

  const displayedTracks = useMemo(() => {
    if (!activePlaylist) return filteredAndSortedTracks;
    return playlistSorted
      ? sortTracks(activePlaylistTracks, sortBy, sortDir)
      : activePlaylistTracks;
  }, [
    activePlaylist,
    activePlaylistTracks,
    playlistSorted,
    filteredAndSortedTracks,
    sortBy,
    sortDir,
  ]);

  const displayedTrackIds = useMemo(
    () => displayedTracks.map((t) => t.id),
    [displayedTracks]
  );

  useEffect(() => {
    if (listScrollRef.current) {
      listScrollRef.current.scrollTop = 0;
    }
  }, [activeNav, libraryTab, selectedPlaylistId, selectedFilter]);

  const getTrackRowHeight = useCallback(
    (idx: number) => (displayedTracks[idx]?.durationMs > 0 ? 84 : 68),
    [displayedTracks]
  );
  const virtualTracks = useVirtualList({
    scrollRef: listScrollRef,
    count: !showGroups ? displayedTracks.length : 0,
    getItemHeight: getTrackRowHeight,
    overscan: 8,
  });

  const activeAlbumGroup = useMemo(
    () =>
      selectedFilter?.kind === "album"
        ? allAlbums.find((a) => a.id === selectedFilter.value) ?? null
        : null,
    [allAlbums, selectedFilter]
  );

  // Header artwork for Album & Playlist detail views (#5)
  const headerArtwork = useMemo<{
    show: boolean;
    artworkPath: string | null;
    accentColor: string | null;
  }>(() => {
    if (selectedFilter?.kind === "album") {
      return {
        show: true,
        artworkPath:
          activeAlbumGroup?.artworkPath ??
          displayedTracks.find((t) => t.artworkPath)?.artworkPath ??
          null,
        accentColor:
          activeAlbumGroup?.accentColor ??
          displayedTracks.find((t) => t.accentColor)?.accentColor ??
          null,
      };
    }
    if (activePlaylist) {
      return {
        show: true,
        artworkPath:
          activePlaylistTracks.find((t) => t.artworkPath)?.artworkPath ?? null,
        accentColor:
          activePlaylistTracks.find((t) => t.accentColor)?.accentColor ?? null,
      };
    }
    return { show: false, artworkPath: null, accentColor: null };
  }, [selectedFilter, activeAlbumGroup, displayedTracks, activePlaylist, activePlaylistTracks]);

  // Header title & subtitle matching LibraryPanel.kt lines 363-445
  let title = "Tracks";
  let subtitle = countLabel(displayedTracks.length, "track");
  if (activeNav === "liked") {
    title = "Liked songs";
    subtitle = "Your favorites, kept for next time.";
  } else if (activeNav === "search") {
    title = "Search";
    subtitle = countLabel(displayedTracks.length, "track");
  } else if (selectedFilter) {
    if (selectedFilter.kind === "folder") {
      title = folderLeafName(selectedFilter.value);
      subtitle = `${countLabel(displayedTracks.length, "track")} · ${selectedFilter.value}`;
    } else if (selectedFilter.kind === "album") {
      title = activeAlbumGroup?.title ?? selectedFilter.value;
      subtitle = activeAlbumGroup
        ? `${activeAlbumGroup.subtitle} · ${countLabel(displayedTracks.length, "track")}`
        : countLabel(displayedTracks.length, "track");
    } else {
      const grp = allArtists.find(
        (a) => a.id === ArtistNames.key(selectedFilter.value)
      );
      title = grp?.title ?? selectedFilter.value;
      subtitle = countLabel(displayedTracks.length, "track");
    }
  } else if (activePlaylist) {
    title = activePlaylist.name;
    subtitle = `${activePlaylistTracks.length} of ${activePlaylist.trackIds.length} tracks available`;
  } else if (libraryTab === "albums") {
    title = "Albums";
    subtitle = countLabel(albums.length, "album");
  } else if (libraryTab === "artists") {
    title = "Artists";
    subtitle = countLabel(artists.length, "artist");
  } else if (libraryTab === "playlists") {
    title = "Playlists";
    subtitle = "Your own collections.";
  } else if (libraryTab === "folders") {
    title = "Folders";
    subtitle = "Your music folders.";
  }

  const activeSortLabel =
    SORT_OPTIONS.find((o) => o.field === effectiveSortBy)?.label ?? "Title";

  const handleSelectSortField = useCallback(
    (field: SortField) => {
      if (isAlbumDetail) {
        setAlbumSortOverride((prev) => {
          const curField = prev?.sortBy ?? "trackNum";
          const curDir = prev?.sortDir ?? "asc";
          const nextDir: SortOrder =
            curField === field && curDir === "asc" ? "desc" : "asc";
          return { sortBy: field, sortDir: nextDir };
        });
        return;
      }
      setSort(field);
      if (activePlaylist) {
        setPlaylistSorted(true);
      }
    },
    [isAlbumDetail, setSort, activePlaylist]
  );

  const sortMenuEntries = useMemo<ContextMenuEntry[]>(() => {
    const list: ContextMenuEntry[] = [];
    if (activePlaylist && playlistSorted) {
      list.push(
        {
          id: "playlist-order",
          label: "Playlist order",
          icon: "playlist",
          onSelect: () => setPlaylistSorted(false),
        },
        { type: "divider", id: "div-pl-order" }
      );
    }
    for (const opt of SORT_OPTIONS) {
      const isSelected =
        effectiveSortBy === opt.field && (!activePlaylist || playlistSorted);
      list.push({
        id: `sort:${opt.field}`,
        label: opt.label,
        selected: isSelected,
        trailing: isSelected ? (effectiveSortDir === "asc" ? "↑" : "↓") : undefined,
        onSelect: () => handleSelectSortField(opt.field),
      });
    }
    return list;
  }, [
    activePlaylist,
    playlistSorted,
    effectiveSortBy,
    effectiveSortDir,
    handleSelectSortField,
  ]);

  const showActionBar = !(showGroups && countInHeader);

  const albumPinId =
    selectedFilter?.kind === "album" ? selectedFilter.value : null;
  const isAlbumPinned = albumPinId
    ? homePins.some((p) => p.type === "album" && p.id === albumPinId)
    : false;
  const isPlaylistPinned = activePlaylist
    ? homePins.some((p) => p.type === "playlist" && p.id === activePlaylist.id)
    : false;

  const handleOpenAlbumFromRow = useCallback(
    (albumName: string) => {
      const targetKey = ArtistNames.key(albumName);
      const matched = allAlbums.find((a) => ArtistNames.key(a.title) === targetKey);
      const albumId = matched ? matched.id : albumName || "Unknown album";
      drillInto({
        activeNav: "library",
        libraryTab: "albums",
        selectedPlaylistId: null,
        selectedAlbumId: albumId,
        selectedFilter: {
          kind: "album",
          value: albumId,
        },
      });
    },
    [allAlbums, drillInto]
  );

  const handleOpenArtistFromRow = useCallback(
    (artistName: string) => {
      drillInto({
        activeNav: "library",
        libraryTab: "artists",
        selectedPlaylistId: null,
        selectedFilter: {
          kind: "artist",
          value: ArtistNames.key(artistName || "Unknown artist"),
        },
      });
    },
    [drillInto]
  );

  const showBack = canGoBack && navHistory.length > 0;
  const backLabel = showBack ? navHistory[navHistory.length - 1].label : undefined;

  return (
    <div className="flex-1 min-h-0 flex flex-col gap-[10px]">
      {/* Content Header (LibraryPanel.kt lines 431-491) */}
      <div className="flex items-center gap-3 shrink-0">
        <div
          className="shrink-0 overflow-hidden transition-all duration-200"
          style={{
            width: showBack ? 40 : 0,
            marginRight: showBack ? 0 : -12,
            opacity: showBack ? 1 : 0,
            transform: showBack ? "translateX(0)" : "translateX(-8px)",
            pointerEvents: showBack ? "auto" : "none",
            transitionTimingFunction: "cubic-bezier(0.22, 1, 0.36, 1)",
          }}
        >
          <button
            type="button"
            tabIndex={showBack ? 0 : -1}
            onClick={handleBack}
            aria-label={backLabel ? `Back to ${backLabel}` : "Back"}
            title={backLabel ? `Back to ${backLabel}` : "Back"}
            className="m3-icon-btn w-10 h-10 rounded-full flex items-center justify-center shrink-0 cursor-pointer"
            style={{ color: "var(--text-primary)" }}
          >
            <Icon name="back" size={24} className="relative z-10" />
          </button>
        </div>

        {headerArtwork.show && (
          <Artwork
            artworkPath={headerArtwork.artworkPath}
            accentColor={headerArtwork.accentColor}
            alt={title}
            size="md"
            rounded="rounded-[14px]"
            className="!w-14 !h-14 shrink-0 shadow-sm"
          />
        )}

        <div className="min-w-0 flex-1">
          <h1 className="text-[28px] leading-[36px] font-normal truncate">
            {title}
          </h1>
          <p
            className="text-[12px] leading-[16px] truncate"
            style={{ color: "var(--text-secondary)" }}
          >
            {subtitle}
          </p>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={() => {
              if (searchOpen) setSearchQuery("");
              setSearchOpen((v) => !v);
            }}
            aria-label={searchOpen ? "Close search" : "Open search"}
            className="m3-pill-btn w-[56px] h-[40px] rounded-full flex items-center justify-center cursor-pointer"
            style={{
              backgroundColor: "var(--accent-container)",
              color: "var(--on-accent-container)",
            }}
          >
            <Icon name="search" size={20} className="relative z-10" />
          </button>

          <button
            type="button"
            disabled={scanProgress.scanning}
            onClick={() => void handleAddFolder()}
            className="m3-pill-btn h-10 pl-[14px] pr-[18px] rounded-full text-[14px] leading-[20px] font-medium flex items-center gap-2 disabled:opacity-40 cursor-pointer"
            style={{
              backgroundColor: "var(--accent)",
              color: "var(--on-accent)",
            }}
          >
            <Icon name="folder" size={20} className="relative z-10" />
            <span className="relative z-10">Add folder</span>
          </button>
        </div>
      </div>

      {/* Expandable Search Bar (LibraryPanel.kt lines 505-523) */}
      {searchOpen && (
        <div
          className="shrink-0 flex items-center gap-3 px-4 py-3 rounded-[24px] border border-[var(--outline-strong)] focus-within:border-[var(--accent)] transition-colors search-bar-enter"
          style={{
            backgroundColor: "var(--surface-0)",
          }}
        >
          <Icon name="search" size={20} style={{ color: "var(--text-secondary)" }} />
          <input
            type="text"
            autoFocus
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setSearchQuery("");
                setSearchOpen(false);
              }
            }}
            placeholder={`Search ${title}`}
            className="bg-transparent text-sm outline-none flex-1 placeholder:text-[var(--text-muted)]"
          />
          <button
            type="button"
            onClick={() => {
              setSearchQuery("");
              setSearchOpen(false);
            }}
            aria-label="Close search"
            className="w-7 h-7 rounded-full flex items-center justify-center hover:bg-[var(--surface-variant)] cursor-pointer"
            style={{ color: "var(--text-primary)" }}
          >
            <Icon name="back" size={20} />
          </button>
        </div>
      )}

      {/* Action / Sort / Play All Row (LibraryPanel.kt lines 524-586) */}
      {showActionBar && (
        <div className="shrink-0 flex flex-wrap items-center gap-2">
          {countInHeader ? (
            <div className="flex-1" />
          ) : (
            <div className="flex-1 text-[14px] leading-[20px] font-medium">
              {showGroups
                ? countLabel(visibleGroups.length, "collection")
                : countLabel(displayedTracks.length, "track")}
            </div>
          )}

          {!showGroups && (
            <>
              <button
                ref={sortBtnRef}
                type="button"
                onClick={(e) => {
                  if (sortMenuAnchor) {
                    setSortMenuAnchor(null);
                  } else {
                    setSortMenuAnchor({
                      kind: "rect",
                      rect: e.currentTarget.getBoundingClientRect(),
                      align: "right",
                    });
                  }
                }}
                className="h-10 px-3 rounded-full text-[12px] leading-[16px] font-medium flex items-center cursor-pointer hover:bg-[var(--surface-variant)] transition-colors"
                style={{
                  border: "1px solid var(--outline-strong)",
                  color: "var(--accent)",
                }}
              >
                <span>
                  {activePlaylist && !playlistSorted
                    ? "Sort: Playlist order"
                    : `Sort: ${activeSortLabel} (${effectiveSortDir === "asc" ? "↑" : "↓"})`}
                </span>
              </button>

              <ContextMenu
                anchor={sortMenuAnchor}
                entries={sortMenuEntries}
                onClose={() => setSortMenuAnchor(null)}
                triggerRef={sortBtnRef}
                ariaLabel="Sort options"
                widthClass="w-52"
              />

              {activeNav === "library" &&
                libraryTab === "songs" &&
                !selectedFilter && (
                  <button
                    type="button"
                    onClick={() => openDialog("duplicates")}
                    className="m3-pill-btn h-10 px-3 rounded-full text-[12px] leading-[16px] font-medium flex items-center gap-1.5 cursor-pointer hover:bg-[var(--surface-variant)]"
                    style={{
                      border: "1px solid var(--outline-strong)",
                      color: "var(--accent)",
                    }}
                  >
                    <Icon name="search" size={18} className="relative z-10" />
                    <span className="relative z-10">Duplicates</span>
                  </button>
                )}

              <button
                type="button"
                disabled={displayedTracks.length === 0}
                onClick={() =>
                  void playTrack(displayedTracks[0].id, displayedTrackIds)
                }
                className="m3-pill-btn h-10 pl-[14px] pr-[18px] rounded-full text-[14px] leading-[20px] font-medium flex items-center gap-2 disabled:opacity-40 cursor-pointer"
                style={{
                  backgroundColor: "var(--accent-container)",
                  color: "var(--on-accent-container)",
                }}
              >
                <Icon name="play" size={20} className="relative z-10" />
                <span className="relative z-10">Play all</span>
              </button>
            </>
          )}

          {activeNav === "library" &&
            libraryTab === "playlists" &&
            !activePlaylist && (
              <button
                type="button"
                onClick={() => {
                  setNewPlaylistName("");
                  setNewPlaylistModal(true);
                }}
                className="h-10 px-3 rounded-full text-[14px] leading-[20px] font-medium flex items-center gap-1.5 hover:bg-[var(--surface-variant)] cursor-pointer"
                style={{ color: "var(--accent)" }}
              >
                <Icon name="add" size={20} />
                <span>New playlist</span>
              </button>
            )}

          {albumPinId && (
            <button
              type="button"
              onClick={() => void toggleHomePin("album", albumPinId)}
              className="h-10 px-3 rounded-full text-[14px] leading-[20px] font-medium flex items-center gap-1.5 hover:bg-[var(--surface-variant)] cursor-pointer"
              style={{ color: "var(--accent)" }}
            >
              <Icon name={isAlbumPinned ? "unpin" : "pin"} size={20} />
              <span>{isAlbumPinned ? "Unpin" : "Pin to Home"}</span>
            </button>
          )}

          {activePlaylist && (
            <>
              <button
                type="button"
                onClick={() => void toggleHomePin("playlist", activePlaylist.id)}
                className="h-10 px-3 rounded-full text-[14px] leading-[20px] font-medium flex items-center gap-1.5 hover:bg-[var(--surface-variant)] cursor-pointer"
                style={{ color: "var(--accent)" }}
              >
                <Icon name={isPlaylistPinned ? "unpin" : "pin"} size={20} />
                <span>{isPlaylistPinned ? "Unpin" : "Pin to Home"}</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setRenamePlaylistName(activePlaylist.name);
                  setRenameTargetPlaylist({
                    id: activePlaylist.id,
                    name: activePlaylist.name,
                  });
                }}
                className="h-10 px-3 rounded-full text-[14px] leading-[20px] font-medium hover:bg-[var(--surface-variant)] cursor-pointer"
                style={{ color: "var(--accent)" }}
              >
                Rename
              </button>
              <button
                type="button"
                onClick={() =>
                  setDeleteTargetPlaylist({
                    id: activePlaylist.id,
                    name: activePlaylist.name,
                  })
                }
                className="h-10 px-3 rounded-full text-[14px] leading-[20px] font-medium hover:bg-[var(--surface-variant)] cursor-pointer"
                style={{ color: "var(--accent)" }}
              >
                Delete
              </button>
            </>
          )}

          {selectedFilter?.kind === "folder" && (
            <button
              type="button"
              onClick={async () => {
                await removeFolder(selectedFilter.value);
                setSelectedFilter(null);
                await scanFolders();
              }}
              className="h-10 px-3 rounded-full text-[14px] leading-[20px] font-medium hover:bg-[var(--surface-variant)] cursor-pointer"
              style={{ color: "var(--accent)" }}
            >
              Remove folder
            </button>
          )}
        </div>
      )}

      {/* Scrollable Grid or Track List (LibraryPanel.kt lines 597-663) */}
      <div
        key={`${selectedFilter?.kind ?? ""}:${selectedFilter?.value ?? ""}:${selectedPlaylistId ?? ""}`}
        className={`relative flex-1 min-h-0 flex flex-col ${
          navDirection === "back" ? "page-motion-back" : "page-motion-enter"
        }`}
      >
        <div ref={listScrollRef} className="flex-1 min-h-0 overflow-y-auto no-scrollbar pr-3 pb-6">
        {showGroups ? (
          visibleGroups.length === 0 ? (
            <div className="h-full min-h-[280px] flex flex-col items-center justify-center gap-3 text-center">
              <Artwork
                artworkPath={null}
                alt="Empty"
                size="lg"
                rounded="rounded-[16px]"
                className="!w-16 !h-16"
              />
              <div className="text-[22px] leading-[28px] font-normal">
                No {libraryTab} yet
              </div>
              <div
                className="text-[12px] leading-[16px]"
                style={{ color: "var(--text-secondary)" }}
              >
                {libraryTab === "playlists"
                  ? "Create a playlist, then use a track's menu to add songs."
                  : libraryTab === "folders"
                    ? "Add a music folder to see it here."
                    : "Choose a music folder or try another search."}
              </div>
            </div>
          ) : (
            <div
              className="grid gap-3"
              style={{
                gridTemplateColumns: "repeat(auto-fill, minmax(170px, 1fr))",
              }}
            >
              {visibleGroups.map((group) => {
                const groupTrackIds = group.tracks.map((t) => t.id);
                const groupKind =
                  libraryTab === "playlists" ||
                  libraryTab === "artists" ||
                  libraryTab === "folders"
                    ? libraryTab
                    : "albums";
                const isPinned =
                  groupKind === "albums"
                    ? homePins.some((p) => p.type === "album" && p.id === group.id)
                    : groupKind === "playlists"
                      ? homePins.some(
                          (p) => p.type === "playlist" && p.id === group.id
                        )
                      : false;

                const openGroup = () => {
                  if (libraryTab === "playlists") {
                    drillInto({ selectedPlaylistId: group.id });
                  } else if (libraryTab === "albums") {
                    drillInto({
                      selectedAlbumId: group.id,
                      selectedFilter: { kind: "album", value: group.id },
                    });
                  } else if (libraryTab === "artists") {
                    drillInto({
                      selectedFilter: { kind: "artist", value: group.id },
                    });
                  } else if (libraryTab === "folders") {
                    drillInto({
                      selectedFilter: { kind: "folder", value: group.id },
                    });
                  }
                };

                return (
                  <CollectionGridCard
                    key={group.id}
                    group={group}
                    kind={groupKind}
                    isPinned={isPinned}
                    onOpen={openGroup}
                    onPlayAll={() => {
                      if (groupTrackIds.length > 0) {
                        void playTrack(groupTrackIds[0], groupTrackIds);
                      }
                    }}
                    onPlayNext={() => {
                      if (groupTrackIds.length > 0) {
                        void enqueueTracks(groupTrackIds, true);
                      }
                    }}
                    onAddToQueue={() => {
                      if (groupTrackIds.length > 0) {
                        void enqueueTracks(groupTrackIds, false);
                      }
                    }}
                    onAddToPlaylist={
                      groupKind !== "playlists"
                        ? () => openPlaylistPicker(groupTrackIds)
                        : undefined
                    }
                    onTogglePin={
                      groupKind === "albums"
                        ? () => void toggleHomePin("album", group.id)
                        : groupKind === "playlists"
                          ? () => void toggleHomePin("playlist", group.id)
                          : undefined
                    }
                    onRenamePlaylist={
                      groupKind === "playlists"
                        ? () => {
                            setRenamePlaylistName(group.title);
                            setRenameTargetPlaylist({
                              id: group.id,
                              name: group.title,
                            });
                          }
                        : undefined
                    }
                    onDeletePlaylist={
                      groupKind === "playlists"
                        ? () =>
                            setDeleteTargetPlaylist({
                              id: group.id,
                              name: group.title,
                            })
                        : undefined
                    }
                    onRemoveFolder={
                      groupKind === "folders"
                        ? () => {
                            void (async () => {
                              await removeFolder(group.id);
                              await scanFolders();
                            })();
                          }
                        : undefined
                    }
                  />
                );
              })}
            </div>
          )
        ) : displayedTracks.length === 0 ? (
          <div className="h-full min-h-[280px] flex flex-col items-center justify-center gap-3 text-center">
            <Artwork
              artworkPath={null}
              alt="No tracks"
              size="lg"
              rounded="rounded-[16px]"
              className="!w-16 !h-16"
            />
            <div className="text-[22px] leading-[28px] font-normal">
              No tracks here yet
            </div>
            <div
              className="text-[12px] leading-[16px]"
              style={{ color: "var(--text-secondary)" }}
            >
              {activeNav === "liked"
                ? "Tap a heart next to a track to save it here."
                : "Try another search or add a music folder."}
            </div>
          </div>
        ) : (
          <div
            className="relative w-full"
            style={{ height: virtualTracks.totalHeight }}
          >
            {virtualTracks.virtualItems.map((vItem) => {
              const track = displayedTracks[vItem.index];
              if (!track) return null;
              return (
                <div
                  key={track.id}
                  style={{
                    position: "absolute",
                    top: vItem.top,
                    left: 0,
                    right: 0,
                  }}
                >
                  <TrackRow
                    track={track}
                    index={vItem.index}
                    queueIds={displayedTrackIds}
                    onOpenAlbum={handleOpenAlbumFromRow}
                    onOpenArtist={handleOpenArtistFromRow}
                    onRemoveFromPlaylist={
                      activePlaylist
                        ? () =>
                            void removeTrackFromPlaylist(activePlaylist.id, track.id)
                        : undefined
                    }
                  />
                </div>
              );
            })}
          </div>
        )}
        </div>
        <AutoHideListScrollbar scrollRef={listScrollRef} />
      </div>

      {/* New Playlist Modal */}
      {newPlaylistModal &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            className="fixed inset-0 z-[105] flex items-center justify-center p-6 bg-black/55 backdrop-blur-[2px]"
            onMouseDown={(e) => {
              if (e.target === e.currentTarget) setNewPlaylistModal(false);
            }}
          >
            <form
              onSubmit={(e) => void handleCreatePlaylist(e)}
              className="w-full max-w-[400px] p-6 rounded-[28px] flex flex-col gap-[18px] shadow-2xl"
              style={{
                backgroundColor: "var(--surface-2)",
                border: "1px solid var(--outline)",
                color: "var(--text-primary)",
              }}
            >
              <h2 className="text-[22px] leading-[28px] font-normal">
                New playlist
              </h2>
              <label className="block space-y-1">
                <span
                  className="text-xs font-medium"
                  style={{ color: "var(--text-secondary)" }}
                >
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
                    color: "var(--text-primary)",
                  }}
                />
              </label>
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setNewPlaylistModal(false)}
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
          </div>,
          document.body
        )}

      {/* Rename Playlist Modal */}
      {renameTargetPlaylist &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            className="fixed inset-0 z-[105] flex items-center justify-center p-6 bg-black/55 backdrop-blur-[2px]"
            onMouseDown={(e) => {
              if (e.target === e.currentTarget) setRenameTargetPlaylist(null);
            }}
          >
            <form
              onSubmit={async (e) => {
                e.preventDefault();
                const trimmed = renamePlaylistName.trim();
                if (!trimmed) return;
                await renamePlaylist(renameTargetPlaylist.id, trimmed);
                setRenameTargetPlaylist(null);
              }}
              className="w-full max-w-[400px] p-6 rounded-[28px] flex flex-col gap-[18px] shadow-2xl"
              style={{
                backgroundColor: "var(--surface-2)",
                border: "1px solid var(--outline)",
                color: "var(--text-primary)",
              }}
            >
              <h2 className="text-[22px] leading-[28px] font-normal">
                Rename playlist
              </h2>
              <label className="block space-y-1">
                <span
                  className="text-xs font-medium"
                  style={{ color: "var(--text-secondary)" }}
                >
                  Playlist name
                </span>
                <input
                  type="text"
                  autoFocus
                  value={renamePlaylistName}
                  onChange={(e) => setRenamePlaylistName(e.target.value)}
                  placeholder="Playlist name"
                  className="w-full px-3.5 py-2.5 rounded-xl text-sm outline-none border border-[var(--outline-strong)] focus:border-[var(--accent)] transition-colors"
                  style={{
                    backgroundColor: "var(--surface-1)",
                    color: "var(--text-primary)",
                  }}
                />
              </label>
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setRenameTargetPlaylist(null)}
                  className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                  style={{ color: "var(--accent)" }}
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={!renamePlaylistName.trim()}
                  className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--surface-variant)] disabled:opacity-40 cursor-pointer transition-colors"
                  style={{ color: "var(--accent)" }}
                >
                  Save
                </button>
              </div>
            </form>
          </div>,
          document.body
        )}

      {/* Delete Playlist Confirmation */}
      {deleteTargetPlaylist &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            className="fixed inset-0 z-[105] flex items-center justify-center p-6 bg-black/55 backdrop-blur-[2px]"
            onMouseDown={(e) => {
              if (e.target === e.currentTarget) setDeleteTargetPlaylist(null);
            }}
          >
            <div
              className="w-full max-w-[400px] p-6 rounded-[28px] flex flex-col gap-[18px] shadow-2xl"
              style={{
                backgroundColor: "var(--surface-2)",
                border: "1px solid var(--outline)",
                color: "var(--text-primary)",
              }}
            >
              <h2 className="text-[22px] leading-[28px] font-normal">
                Delete playlist?
              </h2>
              <p
                className="text-[14px] leading-[20px]"
                style={{ color: "var(--text-secondary)" }}
              >
                The playlist is removed. Your music files stay on disk.
              </p>
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setDeleteTargetPlaylist(null)}
                  className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--surface-variant)] cursor-pointer transition-colors"
                  style={{ color: "var(--accent)" }}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    await deletePlaylist(deleteTargetPlaylist.id);
                    setDeleteTargetPlaylist(null);
                  }}
                  className="h-10 px-4 rounded-full text-sm font-medium hover:bg-[var(--danger-container)] cursor-pointer transition-colors"
                  style={{ color: "var(--danger)" }}
                >
                  Delete
                </button>
              </div>
            </div>
          </div>,
          document.body
        )}
    </div>
  );
}
