import { listen } from "@tauri-apps/api/event";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { MotionConfig, motion } from "./motion/react";
import { useEffect, useMemo, useState } from "react";
import appIconUrl from "./assets/branding/app-icon.png";
import { getWindowLabel, isTauriRuntime, api } from "./api/tauri";
import { DevAgentation, isAgentationElement } from "./components/DevAgentation";
import { FullPlayer } from "./components/FullPlayer";
import { HomeScreen } from "./components/HomeScreen";
import { Icon } from "./components/Icon";
import { LibraryView } from "./components/LibraryView";
import { PlayerBar } from "./components/PlayerBar";
import { QueueDrawer } from "./components/QueueDrawer";
import { Sidebar, SIDEBAR_NAV_ITEMS, type NavItem } from "./components/Sidebar";
import { StartupIntro, getStartupIntroEnabled } from "./components/StartupIntro";
import { AddToPlaylistDialog } from "./components/dialogs/AddToPlaylistDialog";
import { DuplicatesDialog } from "./components/dialogs/DuplicatesDialog";
import { EqualizerDialog } from "./components/dialogs/EqualizerDialog";
import { SettingsDialog } from "./components/dialogs/SettingsDialog";
import { SleepTimerDialog } from "./components/dialogs/SleepTimerDialog";
import { StatsDialog } from "./components/dialogs/StatsDialog";
import { TagEditorDialog } from "./components/dialogs/TagEditorDialog";
import { UnlockDriveDialog } from "./components/dialogs/UnlockDriveDialog";
import { useLibraryStore } from "./store/useLibraryStore";
import { usePlayerStore } from "./store/usePlayerStore";
import {
  SHORTCUT_ACTIONS,
  isMacPlatform,
  matchesKeyCombination,
  useSettingsStore,
} from "./store/useSettingsStore";
import { SPRING_PILL } from "./motion/presets";
import { installGlobalRipple } from "./motion/ripple";
import { ThemeProvider } from "./theme/ThemeProvider";
import type { ShortcutAction, UnmountedSource } from "./types/ipc";
import { introState } from "./utils/introState";
import { MiniPlayer } from "./windows/MiniPlayer";

function MainWindow() {
  const initPlayer = usePlayerStore((s) => s.init);
  const initLibrary = useLibraryStore((s) => s.init);
  const initSettings = useSettingsStore((s) => s.init);

  const activeNav = useLibraryStore((s) => s.activeNav);
  const libraryTab = useLibraryStore((s) => s.libraryTab);
  const selectedPlaylistId = useLibraryStore((s) => s.selectedPlaylistId);
  const selectedAlbumId = useLibraryStore((s) => s.selectedAlbumId);
  const selectedFilter = useLibraryStore((s) => s.selectedFilter);
  const navHistory = useLibraryStore((s) => s.navHistory);
  const navDirection = useLibraryStore((s) => s.navDirection);
  const activeDialog = useLibraryStore((s) => s.activeDialog);

  const navigateTopLevel = useLibraryStore((s) => s.navigateTopLevel);
  const goBack = useLibraryStore((s) => s.goBack);
  const openDialog = useLibraryStore((s) => s.openDialog);
  const scanFolders = useLibraryStore((s) => s.scanFolders);
  const addFolder = useSettingsStore((s) => s.addFolder);

  const shortcutBindings = useSettingsStore((s) => s.shortcutBindings);
  const togglePlayPause = usePlayerStore((s) => s.togglePlayPause);
  const nextTrack = usePlayerStore((s) => s.nextTrack);
  const prevTrack = usePlayerStore((s) => s.prevTrack);
  const seek = usePlayerStore((s) => s.seek);
  const toggleMute = usePlayerStore((s) => s.toggleMute);
  const setVolume = usePlayerStore((s) => s.setVolume);
  const setFullPlayerOpen = usePlayerStore((s) => s.setFullPlayerOpen);
  const setFullPlayerTab = usePlayerStore((s) => s.setFullPlayerTab);

  const [showIntro, setShowIntro] = useState(() => {
    const enabled = getStartupIntroEnabled();
    introState.setActive(enabled);
    return enabled;
  });
  const [unmountedSources, setUnmountedSources] = useState<UnmountedSource[]>([]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let cancelled = false;
    void api
      .getUnmountedSources()
      .then((list) => {
        if (!cancelled && list.length > 0) {
          setUnmountedSources(list);
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    introState.setActive(showIntro);
  }, [showIntro]);

  const handleSelectChip = (item: NavItem) => {
    navigateTopLevel(item.nav, item.tab);
  };

  // Global Back navigation: Mouse side button 4 + Cmd+[ (macOS) / Alt+ArrowLeft (Win/Linux)
  useEffect(() => {
    const mac = isMacPlatform();
    const isEditableEvent = (e: KeyboardEvent): boolean => {
      const path = typeof e.composedPath === "function" ? e.composedPath() : [e.target];
      return path.some((node) => {
        if (isAgentationElement(node)) return true;
        if (!(node instanceof HTMLElement)) return false;
        return (
          node.tagName === "INPUT" ||
          node.tagName === "TEXTAREA" ||
          node.tagName === "SELECT" ||
          node.isContentEditable
        );
      });
    };

    const onMouseUp = (e: MouseEvent) => {
      if (e.button === 3 && useLibraryStore.getState().navHistory.length > 0) {
        e.preventDefault();
        goBack();
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (activeDialog || usePlayerStore.getState().fullPlayerOpen) return;
      if (isEditableEvent(e)) return;
      const isBackShortcut = mac
        ? e.metaKey && !e.ctrlKey && !e.altKey && e.code === "BracketLeft"
        : e.altKey && !e.ctrlKey && !e.metaKey && e.code === "ArrowLeft";
      if (isBackShortcut && useLibraryStore.getState().navHistory.length > 0) {
        e.preventDefault();
        goBack();
      }
    };

    window.addEventListener("mouseup", onMouseUp);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mouseup", onMouseUp);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [activeDialog, goBack]);

  useEffect(() => {
    let cancelled = false;
    void initSettings();
    let unlistenPlayer: (() => void) | undefined;
    let unlistenLibrary: (() => void) | undefined;
    let unlistenMenuSettings: (() => void) | undefined;
    let unlistenMenuFolder: (() => void) | undefined;

    void initPlayer().then((fn) => {
      if (cancelled) fn();
      else unlistenPlayer = fn;
    });
    void initLibrary().then((fn) => {
      if (cancelled) fn();
      else unlistenLibrary = fn;
    });

    if (isTauriRuntime()) {
      void listen("menu:open-settings", () => {
        openDialog("settings");
      }).then((fn) => {
        if (cancelled) fn();
        else unlistenMenuSettings = fn;
      });
      void listen("menu:add-folder", async () => {
        try {
          const selected = await openFileDialog({ directory: true, multiple: false });
          if (typeof selected === "string" && selected.trim()) {
            await addFolder(selected);
            await scanFolders([selected]);
          }
        } catch {
          // ignore cancelled dialog
        }
      }).then((fn) => {
        if (cancelled) fn();
        else unlistenMenuFolder = fn;
      });
    }

    return () => {
      cancelled = true;
      unlistenPlayer?.();
      unlistenLibrary?.();
      unlistenMenuSettings?.();
      unlistenMenuFolder?.();
    };
  }, [initPlayer, initLibrary, initSettings, openDialog, addFolder, scanFolders]);

  // Global keyboard shortcuts (ignored when typing in inputs)
  useEffect(() => {
    const executeShortcutAction = (action: ShortcutAction) => {
      const playback = usePlayerStore.getState().playback;
      switch (action) {
        case "play_pause":
          void togglePlayPause();
          break;
        case "next_track":
          void nextTrack();
          break;
        case "prev_track":
          void prevTrack();
          break;
        case "seek_forward":
          if (playback.durationMs > 0) {
            void seek(Math.min(playback.durationMs, playback.positionMs + 5000));
          }
          break;
        case "seek_backward":
          if (playback.durationMs > 0) {
            void seek(Math.max(0, playback.positionMs - 5000));
          }
          break;
        case "volume_up":
          void setVolume(Math.min(1, playback.volume + 0.05));
          break;
        case "volume_down":
          void setVolume(Math.max(0, playback.volume - 0.05));
          break;
        case "mute":
          void toggleMute();
          break;
        case "toggle_fullscreen":
          if (isTauriRuntime()) {
            const win = getCurrentWindow();
            void win
              .isFullscreen()
              .then((fs) => win.setFullscreen(!fs))
              .catch(() => {});
          } else if (document.fullscreenElement) {
            void document.exitFullscreen().catch(() => {});
          } else {
            void document.documentElement.requestFullscreen?.().catch(() => {});
          }
          break;
        case "toggle_full_player": {
          const open = usePlayerStore.getState().fullPlayerOpen;
          setFullPlayerOpen(!open);
          break;
        }
        case "toggle_lyrics": {
          const { fullPlayerOpen, fullPlayerTab } = usePlayerStore.getState();
          if (!fullPlayerOpen) {
            setFullPlayerTab("lyrics");
            setFullPlayerOpen(true);
          } else {
            setFullPlayerTab(fullPlayerTab === "lyrics" ? "artwork" : "lyrics");
          }
          break;
        }
      }
    };

    const consumedKeyDownCodes = new Set<string>();
    const macOs = isMacPlatform();
    const macSystemCodes = new Set([
      "KeyQ",
      "KeyW",
      "KeyH",
      "KeyM",
      "KeyC",
      "KeyV",
      "KeyX",
      "KeyA",
      "KeyZ",
      "Comma",
    ]);

    const isEditableShortcutEvent = (e: KeyboardEvent): boolean => {
      const path = typeof e.composedPath === "function" ? e.composedPath() : [e.target];
      return path.some((node) => {
        if (isAgentationElement(node)) return true;
        if (!(node instanceof HTMLElement)) return false;
        return (
          node.tagName === "INPUT" ||
          node.tagName === "TEXTAREA" ||
          node.tagName === "SELECT" ||
          node.isContentEditable
        );
      });
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (macOs && e.metaKey && !e.ctrlKey && !e.altKey && macSystemCodes.has(e.code)) {
        return;
      }

      if (
        typeof e.composedPath === "function" &&
        e.composedPath().some((node) => isAgentationElement(node))
      ) {
        return;
      }
      const textInputActive = isEditableShortcutEvent(e);

      for (const action of SHORTCUT_ACTIONS) {
        const combo = shortcutBindings[action];
        if (!combo || !matchesKeyCombination(e, combo)) continue;

        const hasModifiers = Boolean(combo.ctrl || combo.meta || combo.alt || combo.shift);
        if (textInputActive && !hasModifiers) {
          return;
        }

        e.preventDefault();
        e.stopPropagation();
        consumedKeyDownCodes.add(e.code);
        executeShortcutAction(action);
        return;
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (consumedKeyDownCodes.delete(e.code)) {
        e.preventDefault();
        e.stopPropagation();
      }
    };

    window.addEventListener("keydown", onKeyDown, { capture: true });
    window.addEventListener("keyup", onKeyUp, { capture: true });
    return () => {
      window.removeEventListener("keydown", onKeyDown, { capture: true });
      window.removeEventListener("keyup", onKeyUp, { capture: true });
    };
  }, [
    shortcutBindings,
    togglePlayPause,
    nextTrack,
    prevTrack,
    seek,
    toggleMute,
    setVolume,
    setFullPlayerOpen,
    setFullPlayerTab,
  ]);

  return (
    <ThemeProvider>
      <div
        className="h-screen w-screen flex flex-col overflow-hidden adaptive-transition"
        style={{ backgroundColor: "var(--surface-0)", color: "var(--text-primary)" }}
      >
        {/* Top Header Bar across full width (Main.kt lines 633-643) */}
        <header className="shrink-0 px-7 py-[14px] flex items-center select-none">
          <div className="flex items-center gap-3">
            <img
              src={appIconUrl}
              alt="Umimuko Music"
              className="w-[42px] h-[42px] object-contain shrink-0 app-brand-icon"
              draggable={false}
            />
            <span className="text-[22px] leading-[28px] font-normal">
              Umimuko Music
            </span>
          </div>

          <div className="flex-1" />

          <button
            type="button"
            onClick={() => openDialog("settings")}
            aria-label="Settings"
            title="Settings"
            className="m3-icon-btn group w-10 h-10 rounded-full flex items-center justify-center cursor-pointer"
            style={{
              backgroundColor: "var(--accent-container)",
              color: "var(--on-accent-container)",
            }}
          >
            <Icon
              name="settings"
              size={22}
              className="relative z-10 transition-transform duration-300 group-hover:rotate-45"
            />
          </button>
        </header>

        {/* Main Body: Left Sidebar + Content Column (LibraryPanel.kt lines 369-385) */}
        <div className="flex-1 min-h-0 flex">
          <Sidebar />

          <main className="flex-1 min-w-0 min-h-0 flex flex-col overflow-hidden pl-6 pr-7 pt-2">
            {/* Compact horizontal chip strip on narrow viewports (LibraryPanel.kt lines 386-430) */}
            <div className="flex md:hidden items-center gap-1.5 overflow-x-auto no-scrollbar pb-2.5 shrink-0">
              {SIDEBAR_NAV_ITEMS.map((item) => {
                const selected =
                  item.nav === "home"
                    ? activeNav === "home"
                    : item.nav === "liked"
                      ? activeNav === "liked"
                      : activeNav === "library" && libraryTab === item.tab;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => handleSelectChip(item)}
                    data-active={selected ? "true" : "false"}
                    className="m3-nav-item relative overflow-hidden h-8 px-4 rounded-[8px] text-[14px] leading-[20px] shrink-0 cursor-pointer"
                    style={{
                      border: selected ? "1px solid transparent" : "1px solid var(--outline)",
                      fontWeight: selected ? 600 : 500,
                    }}
                  >
                    {selected && (
                      <motion.span
                        layoutId="compact-nav-pill"
                        transition={SPRING_PILL}
                        className="absolute inset-0 rounded-[8px]"
                        style={{ backgroundColor: "var(--accent-container)" }}
                      />
                    )}
                    <span className="relative z-10">{item.label}</span>
                  </button>
                );
              })}
            </div>

            <div
              key={
                activeNav === "home"
                  ? "home"
                  : activeNav === "liked"
                    ? "liked"
                    : `library:${libraryTab}:${selectedPlaylistId ?? ""}:${selectedAlbumId ?? ""}:${selectedFilter?.kind ?? ""}:${selectedFilter?.value ?? ""}`
              }
              className={`flex-1 min-h-0 flex flex-col ${
                navDirection === "back" ? "page-motion-back" : "page-motion-enter"
              }`}
            >
              {activeNav === "home" ? (
                <HomeScreen canGoBack={navHistory.length > 0} onBack={goBack} />
              ) : (
                <LibraryView canGoBack onBack={goBack} />
              )}
            </div>
          </main>
        </div>

        <PlayerBar />
        <QueueDrawer />
        <FullPlayer />

        {/* Dialogs */}
        <AddToPlaylistDialog />
        <EqualizerDialog />
        <TagEditorDialog />
        <DuplicatesDialog />
        <StatsDialog />
        <SleepTimerDialog />
        <SettingsDialog />
        <UnlockDriveDialog
          sources={unmountedSources}
          onSourcesChange={setUnmountedSources}
          onUnlocked={() => void scanFolders()}
          onClose={() => setUnmountedSources([])}
        />

        {showIntro && <StartupIntro onFinished={() => setShowIntro(false)} />}
        <DevAgentation />
      </div>
    </ThemeProvider>
  );
}

export function App() {
  const windowLabel = useMemo(() => getWindowLabel(), []);
  const reduceAnimations = useSettingsStore((s) => s.reduceAnimations);

  useEffect(() => {
    return installGlobalRipple();
  }, []);

  // Suppress WebKitGTK / browser default context menu (Back, Forward, Stop, Reload)
  // on non-editable elements that don't handle their own context menu.
  useEffect(() => {
    const onContextMenu = (e: MouseEvent) => {
      const path = typeof e.composedPath === "function" ? e.composedPath() : [e.target];
      const allowNative = path.some((node) => {
        if (isAgentationElement(node)) return true;
        if (!(node instanceof HTMLElement)) return false;
        return (
          node.tagName === "INPUT" ||
          node.tagName === "TEXTAREA" ||
          node.isContentEditable
        );
      });
      if (!allowNative) {
        e.preventDefault();
      }
    };
    window.addEventListener("contextmenu", onContextMenu);
    return () => window.removeEventListener("contextmenu", onContextMenu);
  }, []);

  useEffect(() => {
    document.documentElement.dataset.reduceMotion = reduceAnimations
      ? "true"
      : "false";
  }, [reduceAnimations]);

  return (
    <MotionConfig reducedMotion={reduceAnimations ? "always" : "never"}>
      {windowLabel === "mini-player" ? <MiniPlayer /> : <MainWindow />}
    </MotionConfig>
  );
}

export default App;
