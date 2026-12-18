import { create } from "zustand";
import { api, BUILT_IN_EQ_PRESETS, DEFAULT_APP_SETTINGS } from "../api/tauri";
import { setStartupIntroEnabled } from "../components/StartupIntro";
import { setStoredThemePresetId } from "../theme/ThemeProvider";
import { useLibraryStore } from "./useLibraryStore";
import { usePlayerStore } from "./usePlayerStore";
import type {
  AppSettings,
  CrossfadeConfig,
  EqualizerConfig,
  EqualizerPreset,
  KeyCombination,
  LyricsSourceMode,
  ShortcutAction,
  ShortcutBindings,
  ThemeMode,
} from "../types/ipc";

const KEYBINDINGS_STORAGE_KEY = "umimuko_keybindings_v1";
const PLAYBACK_RATE_STORAGE_KEY = "umimuko_playback_rate";

function clampPlaybackRate(rate: number): number {
  if (!Number.isFinite(rate)) return 1.0;
  return Math.min(2.0, Math.max(0.5, Math.round(rate * 100) / 100));
}

function loadPlaybackRate(): number {
  try {
    const raw = localStorage.getItem(PLAYBACK_RATE_STORAGE_KEY);
    if (!raw) return 1.0;
    return clampPlaybackRate(Number(raw));
  } catch {
    return 1.0;
  }
}

export const SHORTCUT_ACTIONS: ShortcutAction[] = [
  "play_pause",
  "next_track",
  "prev_track",
  "seek_forward",
  "seek_backward",
  "volume_up",
  "volume_down",
  "mute",
  "toggle_fullscreen",
  "toggle_full_player",
  "toggle_lyrics",
];

export type ShortcutCategory = "Playback" | "Audio" | "View";

export const SHORTCUT_ACTION_META: Record<
  ShortcutAction,
  { title: string; category: ShortcutCategory }
> = {
  play_pause: { title: "Play / Pause", category: "Playback" },
  next_track: { title: "Next Track", category: "Playback" },
  prev_track: { title: "Previous Track", category: "Playback" },
  seek_forward: { title: "Seek Forward (+5s)", category: "Playback" },
  seek_backward: { title: "Seek Backward (-5s)", category: "Playback" },
  volume_up: { title: "Volume Up (+5%)", category: "Audio" },
  volume_down: { title: "Volume Down (-5%)", category: "Audio" },
  mute: { title: "Mute / Unmute", category: "Audio" },
  toggle_fullscreen: { title: "Toggle Full Screen Window", category: "View" },
  toggle_full_player: { title: "Toggle Fullscreen Player", category: "View" },
  toggle_lyrics: { title: "Toggle Synced Lyrics", category: "View" },
};

export function isMacPlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  return (
    /Mac|iPod|iPhone|iPad/i.test(navigator.platform) ||
    /Mac OS X/i.test(navigator.userAgent)
  );
}

export function getDefaultShortcutBindings(
  isMac: boolean = isMacPlatform()
): ShortcutBindings {
  if (isMac) {
    return {
      play_pause: { code: "Space" },
      next_track: { code: "ArrowRight", meta: true },
      prev_track: { code: "ArrowLeft", meta: true },
      seek_forward: { code: "ArrowRight", shift: true },
      seek_backward: { code: "ArrowLeft", shift: true },
      volume_up: { code: "ArrowUp", meta: true },
      volume_down: { code: "ArrowDown", meta: true },
      mute: { code: "KeyM" },
      toggle_fullscreen: { code: "KeyF", ctrl: true, meta: true },
      toggle_full_player: { code: "KeyF" },
      toggle_lyrics: { code: "KeyL" },
    };
  }
  return {
    play_pause: { code: "Space" },
    next_track: { code: "ArrowRight", ctrl: true },
    prev_track: { code: "ArrowLeft", ctrl: true },
    seek_forward: { code: "ArrowRight", shift: true },
    seek_backward: { code: "ArrowLeft", shift: true },
    volume_up: { code: "ArrowUp", ctrl: true },
    volume_down: { code: "ArrowDown", ctrl: true },
    mute: { code: "KeyM" },
    toggle_fullscreen: { code: "F11" },
    toggle_full_player: { code: "KeyF" },
    toggle_lyrics: { code: "KeyL" },
  };
}

export function matchesKeyCombination(
  e: KeyboardEvent,
  combo: KeyCombination
): boolean {
  if (e.code !== combo.code) return false;
  if (e.ctrlKey !== Boolean(combo.ctrl)) return false;
  if (e.metaKey !== Boolean(combo.meta)) return false;
  if (e.altKey !== Boolean(combo.alt)) return false;
  if (e.shiftKey !== Boolean(combo.shift)) return false;
  return true;
}

export function isSameKeyCombination(
  a: KeyCombination,
  b: KeyCombination
): boolean {
  return (
    a.code === b.code &&
    Boolean(a.ctrl) === Boolean(b.ctrl) &&
    Boolean(a.meta) === Boolean(b.meta) &&
    Boolean(a.alt) === Boolean(b.alt) &&
    Boolean(a.shift) === Boolean(b.shift)
  );
}

export function findShortcutConflict(
  bindings: ShortcutBindings,
  combo: KeyCombination,
  excludingAction?: ShortcutAction
): ShortcutAction | null {
  for (const action of SHORTCUT_ACTIONS) {
    if (action === excludingAction) continue;
    const existing = bindings[action];
    if (existing && isSameKeyCombination(existing, combo)) {
      return action;
    }
  }
  return null;
}

function isValidKeyCombination(val: unknown): val is KeyCombination {
  return (
    typeof val === "object" &&
    val !== null &&
    typeof (val as KeyCombination).code === "string" &&
    (val as KeyCombination).code.length > 0
  );
}

function loadShortcutBindings(): ShortcutBindings {
  const defaults = getDefaultShortcutBindings();
  try {
    const raw = localStorage.getItem(KEYBINDINGS_STORAGE_KEY);
    if (!raw) {
      localStorage.setItem(KEYBINDINGS_STORAGE_KEY, JSON.stringify(defaults));
      return defaults;
    }
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (!parsed || typeof parsed !== "object") {
      localStorage.setItem(KEYBINDINGS_STORAGE_KEY, JSON.stringify(defaults));
      return defaults;
    }
    // Migrate/overwrite if any of the 11 ShortcutAction keys is missing or invalid
    const hasAllKeys = SHORTCUT_ACTIONS.every(
      (action) =>
        Object.prototype.hasOwnProperty.call(parsed, action) &&
        (parsed[action] === null || isValidKeyCombination(parsed[action]))
    );
    if (!hasAllKeys) {
      localStorage.setItem(KEYBINDINGS_STORAGE_KEY, JSON.stringify(defaults));
      return defaults;
    }
    const result = {} as ShortcutBindings;
    for (const action of SHORTCUT_ACTIONS) {
      const val = parsed[action];
      result[action] = val === null ? null : {
        code: (val as KeyCombination).code,
        ctrl: Boolean((val as KeyCombination).ctrl),
        meta: Boolean((val as KeyCombination).meta),
        alt: Boolean((val as KeyCombination).alt),
        shift: Boolean((val as KeyCombination).shift),
      };
    }
    return result;
  } catch {
    return defaults;
  }
}

function persistShortcutBindings(bindings: ShortcutBindings): void {
  try {
    localStorage.setItem(KEYBINDINGS_STORAGE_KEY, JSON.stringify(bindings));
  } catch {
    // Ignore storage errors
  }
}

interface SettingsStore {
  settings: AppSettings;
  shortcutBindings: ShortcutBindings;
  eqPresets: EqualizerPreset[];
  playbackRate: number;
  reduceAnimations: boolean;
  lyricsSource: LyricsSourceMode;
  loaded: boolean;

  init: () => Promise<void>;
  saveSettings: (next: AppSettings) => Promise<void>;
  setTheme: (theme: ThemeMode) => Promise<void>;
  setAdaptiveAccent: (adaptiveAccent: boolean) => Promise<void>;
  setReduceAnimations: (enabled: boolean) => Promise<void>;
  setLyricsSource: (source: LyricsSourceMode) => Promise<void>;
  addFolder: (path: string) => Promise<void>;
  removeFolder: (path: string) => Promise<void>;
  updateEqualizer: (config: EqualizerConfig) => Promise<void>;
  applyEqPreset: (preset: EqualizerPreset) => Promise<void>;
  saveEqPreset: (name: string) => Promise<void>;
  deleteEqPreset: (id: string) => Promise<void>;
  updateCrossfade: (config: CrossfadeConfig) => Promise<void>;
  setPlaybackRate: (rate: number) => Promise<void>;
  setShortcutBinding: (action: ShortcutAction, combo: KeyCombination) => ShortcutAction | null;
  resetShortcutAction: (action: ShortcutAction) => void;
  resetAllShortcuts: () => void;
}

let settingsListenerRegistered = false;

export const useSettingsStore = create<SettingsStore>((set, get) => ({
  settings: DEFAULT_APP_SETTINGS,
  shortcutBindings: loadShortcutBindings(),
  eqPresets: BUILT_IN_EQ_PRESETS,
  playbackRate: loadPlaybackRate(),
  reduceAnimations: false,
  lyricsSource: "spicy",
  loaded: false,

  init: async () => {
    const localBindings = loadShortcutBindings();
    set({ shortcutBindings: localBindings });
    try {
      const [settings, eqPresets] = await Promise.all([
        api.getSettings(),
        api.getEqPresets(),
      ]);
      const playbackRate =
        typeof settings.playbackRate === "number"
          ? clampPlaybackRate(settings.playbackRate)
          : get().playbackRate;

      let shortcutBindings = localBindings;
      if (settings.shortcutBindings && typeof settings.shortcutBindings === "object") {
        const parsed = settings.shortcutBindings as Record<string, unknown>;
        const hasAllKeys = SHORTCUT_ACTIONS.every(
          (action) =>
            Object.prototype.hasOwnProperty.call(parsed, action) &&
            (parsed[action] === null || isValidKeyCombination(parsed[action]))
        );
        if (hasAllKeys) {
          const normalized = {} as ShortcutBindings;
          for (const action of SHORTCUT_ACTIONS) {
            const val = parsed[action];
            normalized[action] =
              val === null
                ? null
                : {
                    code: (val as KeyCombination).code,
                    ctrl: Boolean((val as KeyCombination).ctrl),
                    meta: Boolean((val as KeyCombination).meta),
                    alt: Boolean((val as KeyCombination).alt),
                    shift: Boolean((val as KeyCombination).shift),
                  };
          }
          shortcutBindings = normalized;
          persistShortcutBindings(shortcutBindings);
        }
      }

      if (settings.themePreset) {
        setStoredThemePresetId(settings.themePreset);
      }
      if (typeof settings.startupIntro === "boolean") {
        setStartupIntroEnabled(settings.startupIntro);
      }

      const reduceAnimations = Boolean(settings.reduceAnimations);
      const lyricsSource: LyricsSourceMode =
        settings.lyricsSource === "metadata" ? "metadata" : "spicy";
      set({
        settings,
        eqPresets,
        playbackRate,
        reduceAnimations,
        lyricsSource,
        shortcutBindings,
        loaded: true,
      });
    } catch {
      set({ loaded: true });
    }

    if (!settingsListenerRegistered) {
      settingsListenerRegistered = true;
      void api.onSettingsUpdated((incoming) => {
        if (incoming.themePreset) {
          setStoredThemePresetId(incoming.themePreset);
        }
        const nextRate =
          typeof incoming.playbackRate === "number"
            ? clampPlaybackRate(incoming.playbackRate)
            : get().playbackRate;
        set({
          settings: incoming,
          playbackRate: nextRate,
          reduceAnimations: Boolean(incoming.reduceAnimations),
          lyricsSource: incoming.lyricsSource === "metadata" ? "metadata" : "spicy",
        });
      });
    }
  },

  saveSettings: async (next) => {
    const nextLyricsSource: LyricsSourceMode =
      next.lyricsSource === "metadata" ? "metadata" : "spicy";
    set({
      settings: next,
      reduceAnimations: Boolean(next.reduceAnimations),
      lyricsSource: nextLyricsSource,
    });
    const saved = await api.saveSettings(next);
    set({
      settings: saved,
      reduceAnimations: Boolean(saved.reduceAnimations),
      lyricsSource: saved.lyricsSource === "metadata" ? "metadata" : "spicy",
    });
  },

  setTheme: async (theme) => {
    const next = { ...get().settings, theme };
    await get().saveSettings(next);
  },

  setAdaptiveAccent: async (adaptiveAccent) => {
    const next = { ...get().settings, adaptiveAccent };
    await get().saveSettings(next);
  },

  setReduceAnimations: async (reduceAnimations) => {
    const next = { ...get().settings, reduceAnimations };
    set({ reduceAnimations, settings: next });
    await get().saveSettings(next);
  },

  setLyricsSource: async (lyricsSource) => {
    const next = { ...get().settings, lyricsSource };
    set({ lyricsSource, settings: next });
    await get().saveSettings(next);
    const currentTrackId = usePlayerStore.getState().playback.currentTrackId;
    if (currentTrackId) {
      void usePlayerStore.getState().loadLyrics(currentTrackId);
    }
  },

  addFolder: async (path) => {
    const folders = await api.addFolder(path);
    set((s) => ({ settings: { ...s.settings, folders } }));
  },

  removeFolder: async (path) => {
    const folders = await api.removeFolder(path);
    set((s) => ({ settings: { ...s.settings, folders } }));
    await useLibraryStore.getState().refreshLibrary();
  },

  updateEqualizer: async (config) => {
    const next = { ...get().settings, equalizer: config };
    set({ settings: next });
    await api.setEqualizerConfig(config);
    await api.saveSettings(next);
  },

  applyEqPreset: async (preset) => {
    const config: EqualizerConfig = {
      enabled: true,
      preampDb: preset.preampDb,
      bands: [...preset.bands],
      presetName: preset.name,
    };
    await get().updateEqualizer(config);
  },

  saveEqPreset: async (name) => {
    const eq = get().settings.equalizer;
    const saved = await api.saveEqPreset({
      name,
      preampDb: eq.preampDb,
      bands: [...eq.bands],
    });
    const nextSettings: AppSettings = {
      ...get().settings,
      equalizer: { ...eq, presetName: saved.name },
    };
    set((s) => {
      const exists = s.eqPresets.some((p) => p.id === saved.id);
      return {
        eqPresets: exists
          ? s.eqPresets.map((p) => (p.id === saved.id ? saved : p))
          : [...s.eqPresets, saved],
        settings: nextSettings,
      };
    });
    await api.saveSettings(nextSettings);
  },

  deleteEqPreset: async (id) => {
    await api.deleteEqPreset(id);
    const deleted = get().eqPresets.find((p) => p.id === id);
    const currentEq = get().settings.equalizer;
    const clearPresetName =
      deleted && currentEq.presetName?.toLowerCase() === deleted.name.toLowerCase();
    const nextSettings: AppSettings = {
      ...get().settings,
      equalizer: {
        ...currentEq,
        presetName: clearPresetName ? null : currentEq.presetName,
      },
    };
    set((s) => ({
      eqPresets: s.eqPresets.filter((p) => p.id !== id),
      settings: nextSettings,
    }));
    if (clearPresetName) {
      await api.saveSettings(nextSettings);
    }
  },

  updateCrossfade: async (config) => {
    const next = { ...get().settings, crossfade: config };
    set({ settings: next });
    await api.setCrossfadeConfig(config);
    await api.saveSettings(next);
  },

  setPlaybackRate: async (rate) => {
    const clamped = clampPlaybackRate(rate);
    set((s) => ({
      playbackRate: clamped,
      settings: { ...s.settings, playbackRate: clamped },
    }));
    try {
      localStorage.setItem(PLAYBACK_RATE_STORAGE_KEY, String(clamped));
    } catch {
      // Ignore storage errors
    }
    try {
      await api.setPlaybackRate(clamped);
    } catch {
      // Ignore if backend engine unavailable
    }
  },

  setShortcutBinding: (action, combo) => {
    const current = get().shortcutBindings;
    const conflict = findShortcutConflict(current, combo, action);
    const next: ShortcutBindings = { ...current };
    if (conflict) {
      next[conflict] = null;
    }
    next[action] = {
      code: combo.code,
      ctrl: Boolean(combo.ctrl),
      meta: Boolean(combo.meta),
      alt: Boolean(combo.alt),
      shift: Boolean(combo.shift),
    };
    persistShortcutBindings(next);
    const nextSettings: AppSettings = { ...get().settings, shortcutBindings: next };
    set({ shortcutBindings: next, settings: nextSettings });
    void api.saveSettings(nextSettings).catch(() => {});
    return conflict;
  },

  resetShortcutAction: (action) => {
    const defaults = getDefaultShortcutBindings();
    const next: ShortcutBindings = {
      ...get().shortcutBindings,
      [action]: defaults[action],
    };
    persistShortcutBindings(next);
    const nextSettings: AppSettings = { ...get().settings, shortcutBindings: next };
    set({ shortcutBindings: next, settings: nextSettings });
    void api.saveSettings(nextSettings).catch(() => {});
  },

  resetAllShortcuts: () => {
    const defaults = getDefaultShortcutBindings();
    persistShortcutBindings(defaults);
    const nextSettings: AppSettings = { ...get().settings, shortcutBindings: defaults };
    set({ shortcutBindings: defaults, settings: nextSettings });
    void api.saveSettings(nextSettings).catch(() => {});
  },
}));
