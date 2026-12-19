import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getLocale } from "../i18n";
import { blobToBase64 } from "../lib/base64";
import { ApiError, HttpTransport } from "./http";
import type { TransportCapabilities } from "./transport";
import type { AgEvent, BackgroundStatus, FoldersAdded, FoldersInfo, Transcript, WorkspaceEvent } from "./types";

interface IpcResponse {
  status: number;
  body: unknown;
}

/**
 * In-app IPC carrier. The Rust shell dispatches `aiw_request` through the very same
 * axum router used by `aiw serve` (tower `oneshot`, no socket), so routes and payloads
 * are identical to HTTP. Run events arrive as Tauri events instead of SSE.
 */
export class TauriTransport extends HttpTransport {
  override readonly kind = "tauri" as const;
  override readonly capabilities: TransportCapabilities = { demo: false, native: true, pairing: false };

  constructor() {
    super("", null);
  }

  protected override async req<T>(method: string, path: string, body?: unknown): Promise<T> {
    const res = await invoke<IpcResponse>("aiw_request", {
      method,
      path: `/api${path}`,
      body: body ?? null,
      locale: getLocale(),
    });
    if (res.status >= 400) {
      const b = res.body as { error?: unknown; code?: unknown; params?: unknown } | null;
      const msg = typeof b?.error === "string" ? b.error : `HTTP ${res.status}`;
      const code = typeof b?.code === "string" ? b.code : undefined;
      const params =
        b?.params && typeof b.params === "object" && !Array.isArray(b.params)
          ? (b.params as Record<string, unknown>)
          : undefined;
      throw new ApiError(res.status, msg, code, params);
    }
    return res.body as T;
  }

  /** The native side of the background checks (`aiw_background` in the shell; the desktop answers "not supported"). */
  private background = (action: "status" | "request_notifications" | "configure" | "check_now") =>
    invoke<BackgroundStatus>("aiw_background", { action });
  backgroundStatus = () => this.background("status");
  backgroundRequestNotifications = () => this.background("request_notifications");
  backgroundConfigure = () => this.background("configure");
  backgroundCheckNow = () => this.background("check_now");

  async openBrowser(): Promise<boolean> {
    return invoke<boolean>("aiw_browser_show");
  }

  /**
   * The folders of the computer handed to the agents (Mac App Store build). Only these two commands of the shell change
   * the list, and only from here: no route of the API does, so a model cannot widen its own access.
   */
  addFolders = (message: string, prompt: string) => invoke<FoldersAdded>("aiw_folders_add", { message, prompt });
  removeFolder = (id: string) => invoke<FoldersInfo>("aiw_folders_remove", { id });

  /** The IPC bridge carries JSON only: the audio travels as base64. */
  override async transcribe(wav: Blob, language?: string): Promise<Transcript> {
    return this.req<Transcript>("POST", "/voice/transcribe", {
      audio: await blobToBase64(wav),
      mime: wav.type || "audio/wav",
      language: language && language !== "auto" ? language : undefined,
    });
  }

  override subscribeRun(runId: string, onEvent: (e: AgEvent) => void): () => void {
    let unlisten: (() => void) | null = null;
    let closed = false;
    let lastSeq = -1;
    const deliver = (seq: number, ev: AgEvent) => {
      if (seq <= lastSeq) return; // replay and live stream can overlap
      lastSeq = seq;
      onEvent(ev);
    };
    const buffered: { seq: number; event: AgEvent }[] = [];
    let replayed = false;
    listen<{ run_id: string; seq: number; event: AgEvent }>("aiw://run-event", (msg) => {
      if (msg.payload.run_id !== runId) return;
      if (!replayed) buffered.push(msg.payload);
      else deliver(msg.payload.seq, msg.payload.event);
    }).then((fn) => {
      if (closed) fn();
      else unlisten = fn;
    });
    // Replay what happened before the listener was attached, then flush the live buffer.
    invoke<{ seq: number; event: AgEvent }[]>("aiw_run_events", { runId })
      .catch(() => [] as { seq: number; event: AgEvent }[])
      .then((evs) => {
        for (const e of evs) deliver(e.seq, e.event);
        replayed = true;
        for (const e of buffered.splice(0)) deliver(e.seq, e.event);
      });
    return () => {
      closed = true;
      unlisten?.();
    };
  }

  override subscribeWorkspaceEvents(
    onEvent: (event: WorkspaceEvent) => void,
    onStatus?: (connected: boolean) => void,
  ): () => void {
    let unlisten: (() => void) | null = null;
    let closed = false;
    listen<WorkspaceEvent>("aiw://workspace-event", (msg) => {
      if (!closed && msg.payload && typeof msg.payload.topic === "string") onEvent(msg.payload);
    })
      .then((fn) => {
        if (closed) {
          fn();
        } else {
          unlisten = fn;
          onStatus?.(true);
        }
      })
      .catch(() => {
        if (!closed) onStatus?.(false);
      });
    return () => {
      closed = true;
      unlisten?.();
      onStatus?.(false);
    };
  }
}
