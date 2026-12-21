import { useCallback, useEffect, useState, type FormEvent } from "react";
import { api } from "../../api/tauri";
import type { UnmountedSource } from "../../types/ipc";
import { DialogShell } from "./DialogShell";

interface UnlockDriveDialogProps {
  sources: UnmountedSource[];
  onSourcesChange: (remaining: UnmountedSource[]) => void;
  onUnlocked: () => void;
  onClose: () => void;
}

export function UnlockDriveDialog({
  sources,
  onSourcesChange,
  onUnlocked,
  onClose,
}: UnlockDriveDialogProps) {
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const current = sources[0] ?? null;
  const currentDevice = current?.device;
  const [lastSource, setLastSource] = useState<UnmountedSource | null>(current);

  useEffect(() => {
    if (current) {
      setLastSource(current);
    }
  }, [current]);

  useEffect(() => {
    if (!currentDevice) return;
    setPassword("");
    setError(null);
  }, [currentDevice]);

  const handleClose = useCallback(() => {
    if (submitting) return;
    onClose();
  }, [submitting, onClose]);

  const activeSource = current ?? lastSource;

  const displayName = activeSource
    ? activeSource.label?.trim() || activeSource.expectedMountpoint || activeSource.device
    : "";

  const handleMount = async (useSystemPrompt: boolean) => {
    if (!current || submitting) return;
    if (!useSystemPrompt && current.encrypted && !password) {
      setError("Please enter the drive passphrase.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      await api.unlockAndMountSource(
        current.device,
        useSystemPrompt ? "" : password,
        current.folderPath,
        useSystemPrompt
      );
      setPassword("");
      onUnlocked();
      const remaining = await api.getUnmountedSources().catch(() => []);
      onSourcesChange(remaining);
    } catch (err) {
      const msg =
        err instanceof Error
          ? err.message
          : typeof err === "string"
            ? err
            : "Failed to unlock or mount drive.";
      setError(msg);
    } finally {
      setSubmitting(false);
    }
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    void handleMount(false);
  };

  return (
    <DialogShell
      open={sources.length > 0}
      title={
        activeSource
          ? activeSource.encrypted
            ? "Unlock Encrypted Drive"
            : "Mount Music Drive"
          : ""
      }
      subtitle={
        activeSource
          ? "A configured library folder is located on an unmounted drive"
          : undefined
      }
      icon="folder"
      maxWidth="max-w-md"
      onClose={handleClose}
    >
      {activeSource && (
        <form onSubmit={handleSubmit} className="space-y-4">
          <div
            className="p-3.5 rounded-2xl space-y-1.5 text-xs"
            style={{
              backgroundColor: "var(--surface-2)",
              border: "1px solid var(--outline)",
            }}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-sm font-semibold truncate">{displayName}</span>
              <span
                className="px-2 py-0.5 rounded-md font-mono text-[11px] uppercase shrink-0"
                style={{
                  backgroundColor: "var(--accent-container)",
                  color: "var(--on-accent-container)",
                }}
              >
                {activeSource.encrypted ? "LUKS" : activeSource.fstype || "DRIVE"}
              </span>
            </div>
            <div className="font-mono opacity-80" style={{ color: "var(--text-secondary)" }}>
              Device: {activeSource.device}
            </div>
            <div
              className="truncate"
              style={{ color: "var(--text-secondary)" }}
              title={activeSource.folderPath}
            >
              Folder: {activeSource.folderPath}
            </div>
            {sources.length > 1 && (
              <div className="pt-1 font-medium" style={{ color: "var(--accent)" }}>
                +{sources.length - 1} more unmounted source(s)
              </div>
            )}
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="unlock-drive-password"
              className="block text-xs font-medium"
              style={{ color: "var(--text-secondary)" }}
            >
              {activeSource.encrypted ? "Encryption passphrase" : "System password (optional)"}
            </label>
            <div className="relative flex items-center">
              <input
                id="unlock-drive-password"
                type={showPassword ? "text" : "password"}
                value={password}
                onChange={(e) => {
                  setPassword(e.target.value);
                  setError(null);
                }}
                placeholder={
                  activeSource.encrypted
                    ? "Enter LUKS passphrase..."
                    : "Leave blank to try passwordless mount..."
                }
                autoFocus
                disabled={submitting}
                className="w-full pl-3.5 pr-16 py-2.5 rounded-xl text-sm outline-none disabled:opacity-50"
                style={{
                  backgroundColor: "var(--surface-0)",
                  border: "1px solid var(--outline-strong)",
                  color: "var(--text-primary)",
                }}
              />
              <button
                type="button"
                onClick={() => setShowPassword((v) => !v)}
                className="absolute right-2 px-2.5 py-1 rounded-lg text-xs font-medium cursor-pointer hover:bg-[var(--surface-variant)]"
                style={{ color: "var(--accent)" }}
              >
                {showPassword ? "Hide" : "Show"}
              </button>
            </div>
          </div>

          {error && (
            <div
              className="px-3.5 py-2.5 rounded-xl text-xs"
              style={{
                backgroundColor: "var(--danger-container)",
                border: "1px solid var(--danger)",
                color: "var(--danger)",
              }}
            >
              {error}
            </div>
          )}

          <div className="flex items-center justify-between gap-2 pt-1">
            <button
              type="button"
              disabled={submitting}
              onClick={() => void handleMount(true)}
              className="h-10 px-3.5 rounded-full text-xs font-medium cursor-pointer hover:bg-[var(--surface-variant)] disabled:opacity-45"
              style={{ color: "var(--text-secondary)" }}
            >
              Use System Prompt
            </button>

            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={submitting}
                onClick={handleClose}
                className="h-10 px-4 rounded-full text-sm font-medium cursor-pointer hover:bg-[var(--surface-variant)] disabled:opacity-45"
                style={{ border: "1px solid var(--outline-strong)" }}
              >
                Skip
              </button>
              <button
                type="submit"
                disabled={submitting}
                className="h-10 px-5 rounded-full text-sm font-medium cursor-pointer disabled:opacity-45 flex items-center gap-2"
                style={{
                  backgroundColor: "var(--accent)",
                  color: "var(--on-accent)",
                }}
              >
                {submitting && (
                  <span
                    className="w-4 h-4 rounded-full border-2 border-t-transparent animate-spin"
                    style={{
                      borderColor: "var(--on-accent)",
                      borderTopColor: "transparent",
                    }}
                  />
                )}
                <span>{activeSource.encrypted ? "Unlock & Mount" : "Mount Drive"}</span>
              </button>
            </div>
          </div>
        </form>
      )}
    </DialogShell>
  );
}
