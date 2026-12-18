import { Suspense, lazy, useEffect, useState } from "react";

export const AGENTATION_STORAGE_KEY = "umimuko_agentation_enabled";
const AGENTATION_EVENT = "umimuko:agentation-changed";

export const AGENTATION_DOM_SELECTOR =
  "[data-agentation-root], [data-agentation-portal], [data-agentation-toolbar], [data-feedback-toolbar], [data-annotation-popup], [data-agentation-settings-panel]";

export function isAgentationElement(node: EventTarget | null): boolean {
  return node instanceof Element && Boolean(node.closest(AGENTATION_DOM_SELECTOR));
}

export function getAgentationEnabled(): boolean {
  try {
    const raw = localStorage.getItem(AGENTATION_STORAGE_KEY);
    if (raw === "true") return true;
    if (raw === "false") return false;
  } catch {
    // Ignore storage errors
  }
  return Boolean(import.meta.env.DEV);
}

export function setAgentationEnabled(enabled: boolean): void {
  try {
    localStorage.setItem(AGENTATION_STORAGE_KEY, String(enabled));
  } catch {
    // Ignore storage errors
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(AGENTATION_EVENT, { detail: enabled }));
  }
}

const LazyAgentation = lazy(() =>
  import("agentation").then((mod) => ({ default: mod.Agentation }))
);

export function DevAgentation() {
  const [enabled, setEnabled] = useState<boolean>(() => getAgentationEnabled());

  useEffect(() => {
    const onChanged = () => setEnabled(getAgentationEnabled());
    window.addEventListener(AGENTATION_EVENT, onChanged);
    window.addEventListener("storage", onChanged);
    return () => {
      window.removeEventListener(AGENTATION_EVENT, onChanged);
      window.removeEventListener("storage", onChanged);
    };
  }, []);

  if (!enabled) return null;

  return (
    <Suspense fallback={null}>
      <LazyAgentation appName="Umimuko Music" copyToClipboard />
    </Suspense>
  );
}
