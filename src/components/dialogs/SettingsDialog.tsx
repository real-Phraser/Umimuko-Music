import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { AnimatePresence, motion } from "../../motion/react";
import { useEffect, useState } from "react";
import { api, isTauriRuntime } from "../../api/tauri";
import appIconUrl from "../../assets/branding/app-icon.png";
import githubIconUrl from "../../assets/branding/github.png";
import { SPRING_DIALOG, SPRING_PILL } from "../../motion/presets";
import { useLibraryStore, type SettingsTabId } from "../../store/useLibraryStore";
import { usePlayerStore } from "../../store/usePlayerStore";
import { useSettingsStore } from "../../store/useSettingsStore";
import {
  THEME_PRESETS,
  getStoredThemePresetId,
  setStoredThemePresetId,
} from "../../theme/ThemeProvider";
import type { ListeningStats } from "../../types/ipc";
import { ArtistNames } from "../../utils/libraryIndex";
import { Icon, type IconName } from "../Icon";
import { getAgentationEnabled, setAgentationEnabled } from "../DevAgentation";
import { getStartupIntroEnabled, setStartupIntroEnabled } from "../StartupIntro";
import { getShowRomanizedPref, setShowRomanizedPref } from "../lyrics/SpicyLyricsView";
import { KeybindingsTab } from "./KeybindingsTab";

const SETTINGS_TABS: Array<{ id: SettingsTabId; title: string; icon: IconName }> = [
  { id: "audio", title: "Audio Engine", icon: "levels" },
  { id: "library", title: "Library & Folders", icon: "folder" },
  { id: "lyrics", title: "Lyrics", icon: "lyrics" },
  { id: "appearance", title: "Appearance & System", icon: "settings" },
  { id: "keybindings", title: "Keybindings", icon: "keyboard" },
  { id: "stats", title: "Listening Stats", icon: "queue" },
  { id: "about", title: "About & Credits", icon: "info" },
];

function M3Switch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={() => onChange(!checked)}
      className="relative w-[52px] h-8 rounded-full border-2 transition-colors duration-150 cursor-pointer shrink-0"
      style={{
        backgroundColor: checked ? "var(--accent)" : "var(--surface-3)",
        borderColor: checked ? "transparent" : "var(--outline-strong)",
      }}
    >
      <span
        className="absolute top-1/2 -translate-y-1/2 rounded-full transition-all duration-150"
        style={{
          width: checked ? 24 : 16,
          height: checked ? 24 : 16,
          left: checked ? 22 : 6,
          backgroundColor: checked ? "var(--on-accent)" : "var(--text-secondary)",
        }}
      />
    </button>
  );
}

function SteppedSlider({
  min,
  max,
  step,
  value,
  onChange,
  ariaLabel,
}: {
  min: number;
  max: number;
  step: number;
  value: number;
  onChange: (next: number) => void;
  ariaLabel: string;
}) {
  const span = max - min;
  const pct = span > 0 ? Math.min(100, Math.max(0, ((value - min) / span) * 100)) : 0;
  const tickCount = Math.round(span / step) + 1;

  return (
    <div className="relative flex items-center h-8 group">
      <div
        className="absolute inset-x-0 h-1 rounded-full pointer-events-none"
        style={{
          background: `linear-gradient(90deg, var(--accent) ${pct}%, var(--surface-3) ${pct}%)`,
        }}
      />
      <div className="absolute inset-x-[3px] flex items-center justify-between pointer-events-none">
        {Array.from({ length: tickCount }, (_, i) => {
          const tickVal = min + i * step;
          const active = tickVal <= value + step * 0.01;
          return (
            <span
              key={i}
              className="w-[3px] h-[3px] rounded-full"
              style={{
                backgroundColor: active
                  ? "color-mix(in srgb, var(--on-accent) 75%, transparent)"
                  : "color-mix(in srgb, var(--text-secondary) 65%, transparent)",
              }}
            />
          );
        })}
      </div>
      <div
        className="absolute top-1/2 -translate-y-1/2 -translate-x-1/2 w-5 h-5 rounded-full pointer-events-none transition-transform duration-100 group-hover:scale-110"
        style={{
          left: `${pct}%`,
          backgroundColor: "var(--accent)",
          boxShadow: "0 1px 4px rgba(0, 0, 0, 0.35)",
        }}
      />
      <input
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-label={ariaLabel}
        onChange={(e) => onChange(Number(e.target.value))}
        className="opacity-0 absolute inset-0 w-full h-full cursor-pointer z-20"
      />
    </div>
  );
}

function TintedMaskIcon({
  src,
  alt,
  className,
}: {
  src: string;
  alt: string;
  className: string;
}) {
  return (
    <div
      role="img"
      aria-label={alt}
      className={className}
      style={{
        backgroundColor: "var(--accent)",
        WebkitMaskImage: `url(${src})`,
        maskImage: `url(${src})`,
        WebkitMaskSize: "contain",
        maskSize: "contain",
        WebkitMaskRepeat: "no-repeat",
        maskRepeat: "no-repeat",
        WebkitMaskPosition: "center",
        maskPosition: "center",
      }}
    />
  );
}

export function SettingsDialog() {
  const activeDialog = useLibraryStore((s) => s.activeDialog);
  const openDialog = useLibraryStore((s) => s.openDialog);
  const activeTab = useLibraryStore((s) => s.settingsTab);
  const setActiveTab = useLibraryStore((s) => s.setSettingsTab);
  const scanFolders = useLibraryStore((s) => s.scanFolders);
  const scanProgress = useLibraryStore((s) => s.scanProgress);
  const tracksCount = useLibraryStore((s) => s.tracks.length);
  const currentTrackId = usePlayerStore((s) => s.playback.currentTrackId);
  const refreshLyrics = usePlayerStore((s) => s.refreshLyrics);

  const settings = useSettingsStore((s) => s.settings);
  const playbackRate = useSettingsStore((s) => s.playbackRate);
  const saveSettings = useSettingsStore((s) => s.saveSettings);
  const addFolder = useSettingsStore((s) => s.addFolder);
  const removeFolder = useSettingsStore((s) => s.removeFolder);
  const updateEqualizer = useSettingsStore((s) => s.updateEqualizer);
  const updateCrossfade = useSettingsStore((s) => s.updateCrossfade);
  const setPlaybackRate = useSettingsStore((s) => s.setPlaybackRate);
  const reduceAnimations = useSettingsStore((s) => s.reduceAnimations);
  const setReduceAnimations = useSettingsStore((s) => s.setReduceAnimations);
  const lyricsSource = useSettingsStore((s) => s.lyricsSource);
  const setLyricsSource = useSettingsStore((s) => s.setLyricsSource);

  const [folderInput, setFolderInput] = useState("");
  const [apiKeyInput, setApiKeyInput] = useState(settings.spicyLyricsApiKey);
  const [showApiKey, setShowApiKey] = useState(false);
  const [keyStatusMsg, setKeyStatusMsg] = useState<string | null>(null);
  const [cacheStatusMsg, setCacheStatusMsg] = useState<string | null>(null);
  const [showRomanized, setShowRomanized] = useState(getShowRomanizedPref);
  const activeCurve: "equalPower" | "linear" =
    settings.crossfade.curve === "linear" ? "linear" : "equalPower";
  const [selectedPresetId, setSelectedPresetId] = useState<string>(
    () => settings.themePreset || getStoredThemePresetId()
  );
  const [introEnabled, setIntroEnabled] = useState<boolean>(
    () => settings.startupIntro ?? getStartupIntroEnabled()
  );
  const [agentationOn, setAgentationOn] = useState<boolean>(() =>
    getAgentationEnabled()
  );
  const [stats, setStats] = useState<ListeningStats | null>(null);

  useEffect(() => {
    setApiKeyInput(settings.spicyLyricsApiKey);
  }, [settings.spicyLyricsApiKey]);

  useEffect(() => {
    if (settings.themePreset) {
      setSelectedPresetId(settings.themePreset);
    }
  }, [settings.themePreset]);

  useEffect(() => {
    if (typeof settings.startupIntro === "boolean") {
      setIntroEnabled(settings.startupIntro);
    }
  }, [settings.startupIntro]);

  useEffect(() => {
    if (activeDialog === "settings" && activeTab === "stats") {
      void api.getListeningStats().then(setStats);
    }
  }, [activeDialog, activeTab]);

  useEffect(() => {
    if (activeDialog !== "settings") return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        openDialog(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeDialog, openDialog]);

  const isOpen = activeDialog === "settings";
  const currentTab = SETTINGS_TABS.find((t) => t.id === activeTab)!;
  const crossfadeSeconds = settings.crossfade.enabled
    ? settings.crossfade.durationMs / 1000
    : 0;
  const isGapless = !settings.crossfade.enabled || crossfadeSeconds <= 0.05;

  const handleBrowseFolder = async () => {
    if (isTauriRuntime()) {
      const selected = await openFileDialog({ directory: true, multiple: false });
      if (typeof selected === "string" && selected) {
        await addFolder(selected);
        await scanFolders();
      }
      return;
    }
    const trimmed = folderInput.trim();
    if (trimmed) {
      await addFolder(trimmed);
      setFolderInput("");
      await scanFolders();
    }
  };

  return (
    <AnimatePresence>
      {isOpen && (
        <motion.div
          key="settings-backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.16 }}
          className="fixed inset-0 z-50 flex items-center justify-center p-6 bg-black/55 backdrop-blur-[2px]"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) openDialog(null);
          }}
        >
          {/* SettingsDialog.kt: widthIn(min=780dp, max=960dp), fillMaxHeight(0.88f), RoundedCornerShape(24dp) */}
          <motion.div
            key="settings-modal"
            initial={{ opacity: 0, scale: 0.94, y: 10 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.95, y: 6 }}
            transition={SPRING_DIALOG}
            className="w-[min(960px,calc(100vw-48px))] md:min-w-[780px] h-[min(88vh,760px)] rounded-[24px] flex overflow-hidden adaptive-transition"
            style={{
              backgroundColor: "var(--surface-1)",
              color: "var(--text-primary)",
              border: "1px solid var(--outline)",
              boxShadow: "var(--shadow-elevated)",
            }}
          >
        {/* Left Sidebar Navigation (244px so "Appearance & System" fits without truncation) */}
        <aside
          className="w-[244px] shrink-0 flex flex-col p-4 gap-1.5 border-r"
          style={{
            backgroundColor: "color-mix(in srgb, var(--surface-2) 65%, var(--surface-1))",
            borderColor: "var(--outline)",
          }}
        >
          <div
            className="px-3 py-2 text-[11px] font-bold tracking-wider uppercase"
            style={{ color: "var(--accent)" }}
          >
            SETTINGS
          </div>

          {SETTINGS_TABS.map((tab) => {
            const selected = activeTab === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                onClick={() => setActiveTab(tab.id)}
                data-active={selected ? "true" : "false"}
                className="m3-nav-item group relative overflow-hidden w-full px-3.5 py-3 rounded-[14px] flex items-center gap-3 text-left text-sm cursor-pointer"
                style={{
                  fontWeight: selected ? 700 : 500,
                }}
              >
                {selected && (
                  <motion.span
                    layoutId="settings-tab-pill"
                    transition={SPRING_PILL}
                    className="absolute inset-0 rounded-[14px]"
                    style={{ backgroundColor: "var(--accent-container)" }}
                  />
                )}
                <Icon
                  name={tab.icon}
                  size={20}
                  className="relative z-10 transition-transform duration-200 group-hover:scale-[1.08]"
                  style={{
                    color: selected
                      ? "var(--on-accent-container)"
                      : "var(--text-secondary)",
                  }}
                />
                <span className="relative z-10 truncate">{tab.title}</span>
              </button>
            );
          })}

          <div className="flex-1" />

          <div
            className="px-3 text-[11px]"
            style={{ color: "var(--text-secondary)", opacity: 0.6 }}
          >
            Umimuko Music v0.26.1
          </div>
        </aside>

        {/* Tab Content Pane (padding = 28dp) */}
        <div className="flex-1 min-w-0 flex flex-col p-7">
          {/* Header */}
          <div className="flex items-center justify-between">
            <h2 className="text-2xl leading-8 font-bold">{currentTab.title}</h2>
            <button
              type="button"
              onClick={() => openDialog(null)}
              className="w-10 h-10 rounded-full flex items-center justify-center hover:bg-[var(--surface-variant)] cursor-pointer"
              style={{ color: "var(--text-primary)" }}
              title="Close"
              aria-label="Close settings"
            >
              <Icon name="close" size={22} />
            </button>
          </div>

          <div className="my-4 h-px" style={{ backgroundColor: "var(--outline)" }} />

          <div
            key={activeTab}
            className="flex-1 min-h-0 overflow-y-auto space-y-5 pr-1 page-motion-enter"
          >
            {activeTab === "audio" && (
              <>
                {/* 10-Band Equalizer Card */}
                <div
                  className="p-[18px] rounded-2xl flex items-center justify-between gap-4"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div>
                    <div className="text-base font-bold">10-Band Equalizer</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Active preset: {settings.equalizer.presetName || "Custom"}
                    </div>
                  </div>
                  <M3Switch
                    checked={settings.equalizer.enabled}
                    onChange={(enabled) =>
                      void updateEqualizer({ ...settings.equalizer, enabled })
                    }
                    label="Toggle 10-Band Equalizer"
                  />
                </div>

                {/* Playback Speed */}
                <div
                  className="p-[18px] rounded-2xl space-y-2"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div className="flex items-center justify-between">
                    <span className="text-base font-bold">Playback Speed</span>
                    <span
                      className="text-base font-bold tabular-nums"
                      style={{ color: "var(--accent)" }}
                    >
                      {playbackRate.toFixed(2)}x
                    </span>
                  </div>

                  <SteppedSlider
                    min={0.5}
                    max={2.0}
                    step={0.1}
                    value={playbackRate}
                    onChange={(nextRate) => void setPlaybackRate(nextRate)}
                    ariaLabel="Playback Speed"
                  />
                </div>

                {/* Crossfade & Gapless Transitions */}
                <div
                  className="p-[18px] rounded-2xl space-y-2.5"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div className="flex items-center justify-between">
                    <span className="text-base font-bold">
                      Crossfade &amp; Gapless Transitions
                    </span>
                    <span
                      className="text-base font-bold tabular-nums"
                      style={{ color: "var(--accent)" }}
                    >
                      {isGapless ? "Gapless Lookahead" : `${crossfadeSeconds.toFixed(1)}s`}
                    </span>
                  </div>

                  <SteppedSlider
                    min={0}
                    max={12}
                    step={0.5}
                    value={crossfadeSeconds}
                    onChange={(secs) => {
                      void updateCrossfade({
                        ...settings.crossfade,
                        enabled: secs > 0.05,
                        durationMs: Math.round(secs * 1000),
                        gapless: secs <= 0.05,
                        curve: activeCurve,
                      });
                    }}
                    ariaLabel="Crossfade Duration"
                  />

                  <div className="flex items-center gap-2 pt-1">
                    <span className="text-xs" style={{ color: "var(--text-secondary)" }}>
                      Transition curve:
                    </span>
                    {(
                      [
                        { id: "equalPower", label: "Equal-Power" },
                        { id: "linear", label: "Linear" },
                      ] as const
                    ).map((chip) => {
                      const selected = activeCurve === chip.id;
                      return (
                        <button
                          key={chip.id}
                          type="button"
                          onClick={() => {
                            void updateCrossfade({
                              ...settings.crossfade,
                              curve: chip.id,
                            });
                          }}
                          data-active={selected ? "true" : "false"}
                          className="m3-nav-item relative overflow-hidden h-8 px-3 rounded-lg text-sm font-medium cursor-pointer"
                          style={{
                            color: selected
                              ? "var(--on-accent-container)"
                              : "var(--text-secondary)",
                            border: selected
                              ? "1px solid transparent"
                              : "1px solid var(--outline-strong)",
                          }}
                        >
                          {selected && (
                            <motion.span
                              layoutId="settings-curve-pill"
                              transition={SPRING_PILL}
                              className="absolute inset-0 rounded-lg"
                              style={{ backgroundColor: "var(--accent-container)" }}
                            />
                          )}
                          <span className="relative z-10">{chip.label}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>
              </>
            )}

            {activeTab === "library" && (
              <>
                <div
                  className="p-[18px] rounded-2xl flex items-center justify-between gap-4"
                  style={{
                    backgroundColor: "color-mix(in srgb, var(--accent-container) 40%, transparent)",
                  }}
                >
                  <div>
                    <div className="text-base font-bold">Indexed Audio Files</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      {tracksCount} total songs in library
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => openDialog("duplicates", "settings")}
                    className="px-4 py-2 rounded-full text-xs font-semibold flex items-center gap-2 cursor-pointer shrink-0"
                    style={{
                      backgroundColor: "var(--accent-container)",
                      color: "var(--on-accent-container)",
                    }}
                  >
                    <Icon name="search" size={18} />
                    <span>Find Duplicates</span>
                  </button>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3">
                  <span className="text-base font-bold">Monitored Music Folders</span>
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      disabled={scanProgress.scanning}
                      onClick={() => void scanFolders()}
                      className="px-3.5 py-2 rounded-full text-xs font-semibold flex items-center gap-1.5 cursor-pointer disabled:opacity-45 hover:bg-[var(--surface-variant)]"
                      style={{
                        border: "1px solid var(--outline-strong)",
                        color: "var(--text-primary)",
                      }}
                    >
                      <Icon
                        name="refresh"
                        size={16}
                        className={scanProgress.scanning ? "animate-spin" : ""}
                      />
                      <span>{scanProgress.scanning ? "Scanning..." : "Rescan"}</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleBrowseFolder()}
                      className="px-4 py-2 rounded-full text-xs font-semibold flex items-center gap-1.5 cursor-pointer"
                      style={{
                        backgroundColor: "var(--accent)",
                        color: "var(--on-accent)",
                      }}
                    >
                      <Icon name="add" size={18} />
                      <span>Add Folder</span>
                    </button>
                  </div>
                </div>

                {!isTauriRuntime() && (
                  <div className="flex items-center gap-2">
                    <input
                      type="text"
                      value={folderInput}
                      onChange={(e) => setFolderInput(e.target.value)}
                      placeholder="/path/to/music..."
                      className="flex-1 px-4 py-2 rounded-full text-xs outline-none"
                      style={{
                        backgroundColor: "var(--surface-2)",
                        border: "1px solid var(--outline)",
                      }}
                    />
                  </div>
                )}

                {settings.folders.length === 0 ? (
                  <p className="text-sm" style={{ color: "var(--text-secondary)" }}>
                    No folders configured. Click &apos;Add Folder&apos; to add your music.
                  </p>
                ) : (
                  <div className="space-y-2">
                    {settings.folders.map((folder) => (
                      <div
                        key={folder}
                        className="px-3.5 py-3 rounded-xl flex items-center justify-between gap-3"
                        style={{ backgroundColor: "var(--surface-2)" }}
                      >
                        <span className="text-sm font-medium truncate">{folder}</span>
                        <button
                          type="button"
                          onClick={() => void removeFolder(folder)}
                          className="w-8 h-8 rounded-full flex items-center justify-center hover:bg-[var(--surface-variant)] cursor-pointer shrink-0"
                          style={{ color: "var(--danger)" }}
                          title="Remove folder"
                          aria-label={`Remove ${folder}`}
                        >
                          <Icon name="remove" size={20} />
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </>
            )}

            {activeTab === "lyrics" && (
              <>
                <div
                  className="p-[18px] rounded-2xl space-y-3"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div>
                    <div className="text-base font-bold">Lyrics Source</div>
                    <p className="text-xs mt-1" style={{ color: "var(--text-secondary)" }}>
                      {lyricsSource === "metadata"
                        ? "Uses embedded song metadata lyrics & local .lrc/.ttml files only"
                        : "Fetches word-synced lyrics from SpicyLyrics with local metadata fallback"}
                    </p>
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    {(
                      [
                        { id: "spicy", label: "SpicyLyrics" },
                        { id: "metadata", label: "Manual (Metadata)" },
                      ] as const
                    ).map((chip) => {
                      const selected = lyricsSource === chip.id;
                      return (
                        <button
                          key={chip.id}
                          type="button"
                          onClick={() => void setLyricsSource(chip.id)}
                          data-active={selected ? "true" : "false"}
                          className="m3-nav-item relative overflow-hidden h-9 px-3.5 rounded-lg text-sm font-medium cursor-pointer"
                          style={{
                            color: selected
                              ? "var(--on-accent-container)"
                              : "var(--text-secondary)",
                            border: selected
                              ? "1px solid transparent"
                              : "1px solid var(--outline-strong)",
                          }}
                        >
                          {selected && (
                            <motion.span
                              layoutId="settings-lyrics-source-pill"
                              transition={SPRING_PILL}
                              className="absolute inset-0 rounded-lg"
                              style={{ backgroundColor: "var(--accent-container)" }}
                            />
                          )}
                          <span className="relative z-10">{chip.label}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div
                  className="p-[18px] rounded-2xl space-y-3"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div className="flex items-center justify-between">
                    <span className="text-base font-bold">Spicy Lyrics API Key</span>
                    <span
                      className="text-xs font-semibold"
                      style={{
                        color: settings.spicyLyricsApiKey.trim()
                          ? "var(--accent)"
                          : "var(--text-secondary)",
                      }}
                    >
                      {settings.spicyLyricsApiKey.trim()
                        ? "Configured"
                        : "Not configured"}
                    </span>
                  </div>

                  <p className="text-xs" style={{ color: "var(--text-secondary)" }}>
                    Enter your Spicy Lyrics API key (sl_pk_... or sl_sk_...) to fetch
                    word-by-word syllable-synced lyrics.
                  </p>

                  <div className="text-xs flex items-center gap-1.5">
                    <span style={{ color: "var(--text-secondary)" }}>Get a key at</span>
                    <button
                      type="button"
                      onClick={() =>
                        void api.openExternalUrl("https://developers.spicylyrics.org/")
                      }
                      className="font-medium hover:underline cursor-pointer bg-transparent border-0 p-0"
                      style={{ color: "var(--accent)" }}
                    >
                      https://developers.spicylyrics.org/
                    </button>
                  </div>

                  <div className="relative flex items-center">
                    <input
                      type={showApiKey ? "text" : "password"}
                      value={apiKeyInput}
                      onChange={(e) => {
                        setApiKeyInput(e.target.value);
                        setKeyStatusMsg(null);
                      }}
                      placeholder="sl_pk_... or sl_sk_..."
                      className="w-full pl-3.5 pr-16 py-2.5 rounded-xl text-sm outline-none"
                      style={{
                        backgroundColor: "var(--surface-0)",
                        border: "1px solid var(--outline-strong)",
                      }}
                    />
                    <button
                      type="button"
                      onClick={() => setShowApiKey((v) => !v)}
                      className="absolute right-2 px-2.5 py-1 rounded-lg text-xs font-medium cursor-pointer hover:bg-[var(--surface-variant)]"
                      style={{ color: "var(--accent)" }}
                    >
                      {showApiKey ? "Hide" : "Show"}
                    </button>
                  </div>

                  <div className="flex items-center gap-2.5">
                    <button
                      type="button"
                      disabled={apiKeyInput.trim() === settings.spicyLyricsApiKey}
                      onClick={() => {
                        const trimmed = apiKeyInput.trim();
                        setApiKeyInput(trimmed);
                        void saveSettings({ ...settings, spicyLyricsApiKey: trimmed });
                        setKeyStatusMsg(trimmed ? "API key saved." : "API key cleared.");
                      }}
                      className="px-4 py-2 rounded-full text-xs font-semibold cursor-pointer disabled:opacity-45"
                      style={{
                        backgroundColor: "var(--accent)",
                        color: "var(--on-accent)",
                      }}
                    >
                      Save Key
                    </button>

                    {(settings.spicyLyricsApiKey || apiKeyInput) && (
                      <button
                        type="button"
                        onClick={() => {
                          setApiKeyInput("");
                          void saveSettings({ ...settings, spicyLyricsApiKey: "" });
                          setKeyStatusMsg("API key cleared.");
                        }}
                        className="px-4 py-2 rounded-full text-xs font-medium cursor-pointer"
                        style={{ border: "1px solid var(--outline-strong)" }}
                      >
                        Clear
                      </button>
                    )}

                    {keyStatusMsg && (
                      <span className="text-xs" style={{ color: "var(--accent)" }}>
                        {keyStatusMsg}
                      </span>
                    )}
                  </div>
                </div>

                <div
                  className="p-[18px] rounded-2xl flex items-center justify-between gap-4"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div className="min-w-0 flex-1">
                    <div className="text-base font-bold">Show Romanized Lyrics</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Display romanized pronunciation below non-Latin lyrics when available
                    </div>
                  </div>
                  <M3Switch
                    checked={showRomanized}
                    onChange={(next) => {
                      setShowRomanized(next);
                      setShowRomanizedPref(next);
                    }}
                    label="Show Romanized Lyrics"
                  />
                </div>

                <div
                  className="p-[18px] rounded-2xl flex items-center justify-between gap-4"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div className="min-w-0 flex-1">
                    <div className="text-base font-bold">Lyrics Cache</div>
                    <div
                      className="text-xs mt-0.5"
                      style={{
                        color: cacheStatusMsg ? "var(--accent)" : "var(--text-secondary)",
                      }}
                    >
                      {cacheStatusMsg ??
                        "Clear cached Spicy Lyrics data stored on disk and in memory"}
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => {
                      void api.clearLyricsCache().then(() => {
                        if (currentTrackId) {
                          void refreshLyrics(currentTrackId);
                        }
                        setCacheStatusMsg("Lyrics cache cleared.");
                      });
                    }}
                    className="px-4 py-2 rounded-full text-xs font-semibold cursor-pointer shrink-0"
                    style={{
                      backgroundColor: "var(--accent-container)",
                      color: "var(--on-accent-container)",
                    }}
                  >
                    Clear Lyrics Cache
                  </button>
                </div>
              </>
            )}

            {activeTab === "appearance" && (
              <>
                <div className="text-base font-bold">Curated Color Themes</div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  {THEME_PRESETS.map((preset) => {
                    const isSelected = selectedPresetId === preset.id;
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        onClick={() => {
                          setSelectedPresetId(preset.id);
                          setStoredThemePresetId(preset.id);
                          void saveSettings({
                            ...settings,
                            themePreset: preset.id,
                            theme: preset.id === "dynamic" ? settings.theme : preset.mode,
                            adaptiveAccent: preset.adaptive,
                          });
                        }}
                        className="p-3.5 rounded-2xl flex items-center gap-3 text-left cursor-pointer transition-colors"
                        style={{
                          backgroundColor: isSelected
                            ? "color-mix(in srgb, var(--surface-3) 70%, var(--surface-2))"
                            : "var(--surface-2)",
                          border: isSelected
                            ? "2px solid var(--accent)"
                            : "1px solid var(--outline-strong)",
                        }}
                      >
                        <div
                          className="w-[42px] h-[42px] rounded-full shrink-0 flex items-center justify-center border"
                          style={{
                            backgroundColor: preset.previewBackground,
                            borderColor: "var(--outline-strong)",
                          }}
                        >
                          <span
                            className="w-[18px] h-[18px] rounded-full"
                            style={{ backgroundColor: preset.previewAccent }}
                          />
                        </div>
                        <div className="min-w-0 flex-1">
                          <div
                            className="text-sm truncate"
                            style={{ fontWeight: isSelected ? 700 : 600 }}
                          >
                            {preset.displayName}
                          </div>
                          <div
                            className="text-xs leading-snug mt-0.5 line-clamp-2"
                            style={{ color: "var(--text-secondary)" }}
                          >
                            {preset.description}
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>

                <div className="h-px" style={{ backgroundColor: "var(--outline)" }} />

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">Follow System Dark/Light Mode</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Adapts automatically to macOS/Windows system theme
                    </div>
                  </div>
                  <M3Switch
                    checked={settings.theme === "system" && selectedPresetId === "dynamic"}
                    onChange={(follow) => {
                      setSelectedPresetId("dynamic");
                      setStoredThemePresetId("dynamic");
                      void saveSettings({
                        ...settings,
                        themePreset: "dynamic",
                        adaptiveAccent: true,
                        theme: follow ? "system" : "dark",
                      });
                    }}
                    label="Follow System Dark/Light Mode"
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">Startup Intro Animation</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Fluid greeting animation when the app launches
                    </div>
                  </div>
                  <M3Switch
                    checked={introEnabled}
                    onChange={(enabled) => {
                      setIntroEnabled(enabled);
                      setStartupIntroEnabled(enabled);
                      void saveSettings({ ...settings, startupIntro: enabled });
                    }}
                    label="Startup Intro Animation"
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="text-sm font-medium">Reduce Animations</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Minimizes motion effects, springs, and button ripples across the app
                    </div>
                  </div>
                  <M3Switch
                    checked={reduceAnimations}
                    onChange={(enabled) => void setReduceAnimations(enabled)}
                    label="Reduce Animations"
                  />
                </div>

                <div className="h-px" style={{ backgroundColor: "var(--outline)" }} />
                <div className="text-base font-bold">System Tray &amp; Window</div>

                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="text-sm font-medium">Minimize to System Tray</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Hides the window from dock/taskbar into the system tray when minimized
                    </div>
                  </div>
                  <M3Switch
                    checked={settings.minimizeToTray}
                    onChange={(minimizeToTray) =>
                      void saveSettings({ ...settings, minimizeToTray })
                    }
                    label="Minimize to System Tray"
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="text-sm font-medium">Close to System Tray</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Keeps the music player running in the background when the close button (X) is
                      clicked
                    </div>
                  </div>
                  <M3Switch
                    checked={settings.closeToTray ?? settings.showMiniPlayerOnClose}
                    onChange={(closeToTray) =>
                      void saveSettings({
                        ...settings,
                        closeToTray,
                        showMiniPlayerOnClose: closeToTray,
                      })
                    }
                    label="Close to System Tray"
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="text-sm font-medium">Open Now Playing in True Fullscreen</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Automatically takes over the entire screen (hiding titlebar and taskbar) when
                      opening Now Playing
                    </div>
                  </div>
                  <M3Switch
                    checked={Boolean(settings.fullPlayerOsFullscreen)}
                    onChange={(fullPlayerOsFullscreen) =>
                      void saveSettings({ ...settings, fullPlayerOsFullscreen })
                    }
                    label="Open Now Playing in True Fullscreen"
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="text-sm font-medium">Remember Mini Player Position</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Keeps the floating mini player where you dragged it during the session instead
                      of resetting to the bottom-right corner
                    </div>
                  </div>
                  <M3Switch
                    checked={Boolean(settings.rememberMiniPlayerPosition)}
                    onChange={(rememberMiniPlayerPosition) =>
                      void saveSettings({ ...settings, rememberMiniPlayerPosition })
                    }
                    label="Remember Mini Player Position"
                  />
                </div>

                <div className="h-px" style={{ backgroundColor: "var(--outline)" }} />
                <div className="text-base font-bold">Developer &amp; Diagnostics</div>

                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0 flex-1">
                    <div className="text-sm font-medium">Interactive UI Bug Reporter (Agentation)</div>
                    <div className="text-xs mt-0.5" style={{ color: "var(--text-secondary)" }}>
                      Shows a floating annotation toolbar to click any UI box or button and copy
                      structured feedback for AI agents
                    </div>
                  </div>
                  <M3Switch
                    checked={agentationOn}
                    onChange={(next) => {
                      setAgentationOn(next);
                      setAgentationEnabled(next);
                    }}
                    label="Interactive UI Bug Reporter (Agentation)"
                  />
                </div>
              </>
            )}

            {activeTab === "keybindings" && <KeybindingsTab />}

            {activeTab === "stats" && (
              <>
                <div className="grid grid-cols-2 gap-3">
                  <div
                    className="p-4 rounded-2xl"
                    style={{
                      backgroundColor: "color-mix(in srgb, var(--accent-container) 40%, transparent)",
                    }}
                  >
                    <div className="text-xs font-medium" style={{ color: "var(--text-secondary)" }}>
                      Total Plays
                    </div>
                    <div
                      className="text-[28px] leading-9 font-bold mt-0.5 tabular-nums"
                      style={{ color: "var(--accent)" }}
                    >
                      {stats?.totalPlays ?? 0}
                    </div>
                  </div>

                  <div
                    className="p-4 rounded-2xl"
                    style={{
                      backgroundColor: "color-mix(in srgb, var(--accent-container) 40%, transparent)",
                    }}
                  >
                    <div className="text-xs font-medium" style={{ color: "var(--text-secondary)" }}>
                      Time Listened
                    </div>
                    <div
                      className="text-[28px] leading-9 font-bold mt-0.5 tabular-nums"
                      style={{ color: "var(--accent)" }}
                    >
                      {((stats?.totalPlayTimeMs ?? 0) / 3_600_000).toFixed(1)} hrs
                    </div>
                  </div>
                </div>

                <div className="text-base font-bold pt-2">Top Played Tracks</div>

                {!stats || stats.topTracks.length === 0 ? (
                  <p className="text-sm" style={{ color: "var(--text-secondary)" }}>
                    No listening stats recorded yet. Play some tracks to see analytics!
                  </p>
                ) : (
                  <div className="space-y-2">
                    {stats.topTracks.slice(0, 5).map((item, idx) => (
                      <div
                        key={item.track.id}
                        className="p-3 rounded-xl flex items-center justify-between gap-3"
                        style={{ backgroundColor: "var(--surface-2)" }}
                      >
                        <span className="text-sm font-semibold truncate">
                          #{idx + 1} &nbsp;{item.track.title || "Unknown"}
                        </span>
                        <span
                          className="text-xs font-medium tabular-nums shrink-0"
                          style={{ color: "var(--accent)" }}
                        >
                          {item.playCount} plays
                        </span>
                      </div>
                    ))}
                  </div>
                )}

                <div className="text-base font-bold pt-1">Top Artists</div>
                <div className="space-y-2">
                  {(stats?.topArtists ?? []).slice(0, 5).map((item, idx) => (
                    <div
                      key={item.artist}
                      className="p-3 rounded-xl flex items-center justify-between gap-3"
                      style={{ backgroundColor: "var(--surface-2)" }}
                    >
                      <span className="text-sm font-semibold truncate">
                        #{idx + 1} &nbsp;{ArtistNames.format(item.artist, item.artist)}
                      </span>
                      <span
                        className="text-xs font-medium tabular-nums shrink-0"
                        style={{ color: "var(--accent)" }}
                      >
                        {item.playCount} plays
                      </span>
                    </div>
                  ))}
                </div>
              </>
            )}

            {activeTab === "about" && (
              <div className="flex flex-col items-center text-center gap-4 pt-2">
                <TintedMaskIcon
                  src={appIconUrl}
                  alt="Umimuko Music"
                  className="w-16 h-16 shrink-0"
                />
                <div className="space-y-1">
                  <h3 className="text-[28px] leading-9 font-bold">Umimuko Music</h3>
                  <p className="text-sm" style={{ color: "var(--text-secondary)" }}>
                    Version 0.26.1
                  </p>
                </div>

                <p className="text-sm max-w-md" style={{ color: "var(--text-secondary)" }}>
                  An ultra-fast, local-first audio player built with Rust, Tauri v2,
                  React, Symphonia, and SpicyLyrics.
                </p>

                <div className="w-full h-px my-2" style={{ backgroundColor: "var(--outline)" }} />

                <div className="space-y-1">
                  <div className="text-sm font-bold">Open Source Technologies</div>
                  <div className="text-xs" style={{ color: "var(--text-secondary)" }}>
                    Tauri v2 · Symphonia · Lofty · SQLite · React · Tailwind CSS
                  </div>
                </div>

                <button
                  type="button"
                  onClick={() =>
                    void api.openExternalUrl("https://github.com/real-Phraser/Umimuko-Music")
                  }
                  className="inline-flex items-center gap-2 text-sm font-medium hover:underline cursor-pointer bg-transparent border-0 p-0"
                  style={{ color: "var(--accent)" }}
                >
                  <TintedMaskIcon
                    src={githubIconUrl}
                    alt="GitHub"
                    className="w-[18px] h-[18px] shrink-0"
                  />
                  <span>github.com/real-Phraser/Umimuko-Music</span>
                </button>

                <p className="text-xs pt-2" style={{ color: "var(--text-secondary)" }}>
                  Crafted with care by Phraser &amp; Contributors
                </p>
              </div>
            )}
          </div>
        </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
