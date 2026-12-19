import { useSyncExternalStore } from "react";

export type ToastTone = "crit";
export interface ToastItem {
  id: number;
  text: string;
  tone?: ToastTone;
}

interface ToastTimer {
  timer: ReturnType<typeof setTimeout> | null;
  remaining: number;
  startedAt: number | null;
  paused: boolean;
}

const DEFAULT_DURATION_MS = 3800;

let items: ToastItem[] = [];
const timers = new Map<number, ToastTimer>();
const listeners = new Set<() => void>();
let seq = 0;

function emit() {
  for (const l of listeners) l();
}

function scheduleDismiss(id: number, entry: ToastTimer) {
  if (entry.remaining <= 0) {
    dismissToast(id);
    return;
  }
  entry.startedAt = Date.now();
  entry.timer = setTimeout(() => dismissToast(id), entry.remaining);
}

/** Shows a transient message. Critical alerts (`tone: "crit"`) stay open until dismissed. */
export function toast(text: string, tone?: ToastTone): void {
  const id = ++seq;
  items = [...items, { id, text, tone }];
  emit();
  if (tone !== "crit") {
    const entry: ToastTimer = {
      timer: null,
      remaining: DEFAULT_DURATION_MS,
      startedAt: null,
      paused: false,
    };
    timers.set(id, entry);
    scheduleDismiss(id, entry);
  }
}

/** Pauses auto-dismiss for a non-critical toast, preserving its remaining duration. */
export function pauseToast(id: number): void {
  const entry = timers.get(id);
  if (!entry || entry.paused) return;
  if (entry.timer !== null) {
    clearTimeout(entry.timer);
    entry.timer = null;
  }
  const elapsed = entry.startedAt !== null ? Date.now() - entry.startedAt : 0;
  entry.remaining = Math.max(0, entry.remaining - elapsed);
  entry.startedAt = null;
  entry.paused = true;
}

/** Resumes auto-dismiss for a previously paused toast with its remaining duration. */
export function resumeToast(id: number): void {
  const entry = timers.get(id);
  if (!entry || !entry.paused) return;
  entry.paused = false;
  scheduleDismiss(id, entry);
}

export function dismissToast(id: number): void {
  const entry = timers.get(id);
  if (entry) {
    if (entry.timer !== null) clearTimeout(entry.timer);
    timers.delete(id);
  }
  const next = items.filter((t) => t.id !== id);
  if (next.length === items.length) return;
  items = next;
  emit();
}

function subscribe(l: () => void) {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
}

export function useToasts(): ToastItem[] {
  return useSyncExternalStore(
    subscribe,
    () => items,
    () => items,
  );
}
