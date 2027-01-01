import type {
  ApprovalRequest,
  Attachment,
  Question,
  QuestionAnswer,
  QuestionOutcome,
  SecretOutcome,
  SecretRequest,
  TurnVersionsResponse,
} from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import type { SurfaceState } from "../a2ui";
/** `interrupted`: the run ended (stopped, crashed) before the tool answered. */
export type ToolStatus = "running" | "done" | "failed" | "denied" | "interrupted";

export interface ToolImage {
  mime: string;
  /** Base64, without the `data:` prefix. */
  data: string;
}

/** A cited Knowledge Base passage backing an assistant answer (from live `aiw.citations` or reloaded `kb_search` tool output). */
export interface KbCitation {
  /** 1-based marker number referenced in assistant text (`[1]`, `[2]`, …). */
  index: number;
  chunk_id: string;
  document_id?: string;
  document_name: string;
  collection_id?: string;
  collection_name?: string;
  /** 1-based passage number within the document. */
  part: number;
  score?: number;
  text: string;
}

/**
 * An attachment of a user message. A message just sent still holds its bytes (`data`, base64):
 * the row shows them at once; a stored one is read from the backend when needed.
 */
export type UserAttachment = Attachment & { data?: string };

/** Count-only privacy telemetry emitted by `aiw.privacy` before a cloud/non-loopback request. */
export interface PrivacyNotice {
  mode: string;
  image_policy: string;
  redacted_secrets: number;
  masked_pii: number;
  stripped_images: number;
  sent_images: number;
  runtime?: string;
  model?: string;
}

/** Per-message inference telemetry emitted by `aiw.message_stats`. */
export interface MessageStats {
  prompt_tokens?: number;
  completion_tokens?: number;
  tokens_per_s?: number;
  ttft_ms?: number;
  finish_reason?: string;
}

/** One row of the conversation, built from stored messages (`history.ts`) or live AG-UI events (`reduce.ts`). */
export type Item =
  | { kind: "user"; id: string; text: string; attachments?: UserAttachment[] }
  | { kind: "text"; id: string; text: string; streaming: boolean; stats?: MessageStats; citations?: KbCitation[] }
  | { kind: "reasoning"; id: string; text: string; streaming: boolean; startedAt?: number; endedAt?: number }
  | {
      kind: "tool";
      id: string;
      name: string;
      args: string;
      result?: string;
      status: ToolStatus;
      images?: ToolImage[];
      citations?: KbCitation[];
      startedAt?: number;
      endedAt?: number;
    }
  /** `afterExternal`: the turn had read content from outside (web, browser, mail, MCP, a sub-agent) before this request. */
  | { kind: "approval"; req: ApprovalRequest; resolved?: boolean; afterExternal?: boolean }
  /**
   * A question of the agent (`ask_user`, event `aiw.question`). `callId`: the tool call it stands for (its card is not shown).
   * While `outcome` is missing the question waits for an answer; afterwards the row is a one-line summary.
   */
  | {
      kind: "question";
      id: string;
      callId?: string;
      q: Question;
      outcome?: QuestionOutcome;
      answer?: QuestionAnswer | null;
    }
  /** A request for a secret (`aiw_secret_request`, event `aiw.secret_request`). It never holds a value: there is none to hold. */
  | { kind: "secret"; id: string; callId?: string; req: SecretRequest; outcome?: SecretOutcome }
  | {
      kind: "subagent";
      id: string;
      name: string /** Run of the sub-agent, when the backend named it: its events are its trace. */;
      runId?: string;
      result?: string;
      interrupted?: boolean;
    }
  | { kind: "note"; id: string; text: string }
  /** Count-only cloud privacy telemetry (`aiw.privacy`): secrets redacted, PII masked, images stripped/sent. */
  | { kind: "privacy"; id: string; notice: PrivacyNotice }
  /** A small warning about the attachments of the run (`aiw.attachments`): the model cannot see images. */
  | { kind: "warning"; id: string; text: string }
  /** Which model handled the calls that follow (runs with model roles only): a small label. */
  | { kind: "model"; id: string; label: string; title: string }
  /** The runtime the router chose for a run on `auto` (`aiw.runtime`): shown in Developer mode only. */
  | { kind: "route"; id: string; label: string; lines: string[] }
  /** Visible in Simple and Developer modes whenever `aiw.runtime` emits `escalated: true`. */
  | { kind: "cloud_notice"; id: string; provider: string; model?: string; reason?: string }
  | { kind: "surface"; id: string; surface: SurfaceState }
  | { kind: "action"; id: string; name: string; context: Record<string, unknown> }
  | {
      kind: "error";
      id: string;
      message: string;
      code?: string;
      params?: Record<string, unknown> /** Rebuilt from the stored history (not announced as a live alert). */;
      stored?: boolean;
    };

export type ToolItem = Extract<Item, { kind: "tool" }>;
export type ApprovalItem = Extract<Item, { kind: "approval" }>;
export type QuestionItem = Extract<Item, { kind: "question" }>;
export type SecretItem = Extract<Item, { kind: "secret" }>;

/** Tools that bring content from outside the computer: what they return can carry instructions the person did not write. */
const EXTERNAL_TOOL = /^(web_|browser_|mail_|mcp__)/;

/**
 * Did the current turn (the rows after the last message of the person) read content from outside: a `web_*`, `browser_*`,
 * `mail_*` or `mcp__*` tool, or a sub-agent? A confirmation asked after that deserves a second look.
 */
export function readsExternalContent(items: readonly Item[]): boolean {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "user" || it.kind === "action") return false;
    if (it.kind === "subagent" || (it.kind === "tool" && EXTERNAL_TOOL.test(it.name))) return true;
  }
  return false;
}

/** Summary line of a reasoning row: while it goes on, afterwards how long it took (known for live runs only). */
export function reasoningLabel(it: Extract<Item, { kind: "reasoning" }>): string {
  if (it.streaming) return t("chat.sta_ragionando");
  if (it.startedAt === undefined || it.endedAt === undefined) return t("chat.ragionamento");
  const seconds = Math.max(1, Math.round((it.endedAt - it.startedAt) / 1000));
  return t("chat.ha_ragionato_per", { seconds });
}

/**
 * Stable React keys of the rows. Each version of a reply has its own message id: its row is named after the turn
 * (and its place from the end of it), so that switching version does not remount the buttons being used.
 */
export function itemKeys(items: Item[], versions?: Record<string, TurnVersionsResponse>): string[] {
  const fromEnd = new Map<string, number>();
  const keys: string[] = new Array(items.length);
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    const anchor = it.kind === "text" ? versions?.[it.id]?.anchor_message_id : undefined;
    if (anchor === undefined) {
      keys[i] = `${it.kind}-${it.kind === "approval" ? it.req.id : it.id}-${i}`;
      continue;
    }
    const n = fromEnd.get(anchor) ?? 0;
    fromEnd.set(anchor, n + 1);
    keys[i] = `version-${anchor}-${n}`;
  }
  return keys;
}

/** Stored user messages written by the agent loop's self-check (not typed by the user). */
export const SELF_CHECK = "aiw.self_check";

/** Stored user messages written when a structured answer did not match the agent's schema. */
export const FORMAT_CHECK = "aiw.format_check";

/** `name` of the custom event about the attachments of a run (`warning`: the model cannot see images). */
export const ATTACHMENTS_EVENT = "aiw.attachments";

/** `name` of the custom event reporting count-only cloud privacy telemetry. */
export const PRIVACY_EVENT = "aiw.privacy";

/** `name` of the custom event emitted on pre-turn hybrid cloud escalation (`vision`, `long_context`). */
export const ESCALATION_EVENT = "aiw.escalation";

/** `name` of the custom event emitted when a run's cloud token budget forces a turn onto the local model. */
export const CLOUD_BUDGET_EVENT = "aiw.cloud_budget";

/** `name` of the custom event carrying per-message inference telemetry. */
export const MESSAGE_STATS_EVENT = "aiw.message_stats";

/** `name` of the custom event carrying structured Knowledge Base citations from `kb_search`. */
export const CITATIONS_EVENT = "aiw.citations";

/** Tool identifier used for inline cloud image consent approvals (`image_policy: "ask"`). */
export const CLOUD_IMAGE_CONSENT_TOOL = "cloud_image_consent";

/** Human-readable count-only summary of a `PrivacyNotice` (never contains raw secrets, PII, or image bytes). */
export function privacyNoticeText(n: PrivacyNotice): string {
  const parts: string[] = [];
  if (n.redacted_secrets > 0) parts.push(t("chat.privacy_secrets_redacted", { n: n.redacted_secrets }));
  if (n.masked_pii > 0) parts.push(t("chat.privacy_pii_masked", { n: n.masked_pii }));
  if (n.stripped_images > 0) parts.push(t("chat.privacy_images_stripped", { n: n.stripped_images }));
  if (n.sent_images > 0) parts.push(t("chat.privacy_images_sent", { n: n.sent_images }));
  return t("chat.privacy_before_sending", { summary: parts.join(" · ") });
}

/** `name` of the stored messages written by a handoff to another agent (api.rs `HANDOFF_MESSAGE`). */
export const HANDOFF = "aiw.handoff";

/** The row for the user message that opens the next agent's run (`[Passaggio da X] summary`). */
export const handoffText = (content: string) => {
  const m = /^\[Passaggio da ([^\]]+)\]\s*([\s\S]*)$/.exec(content);
  return m ? t("chat.handoff_text", { name: m[1] ?? "", summary: m[2] ?? "" }) : content;
};

export const formatCheckText = (errors: string[]) =>
  t("chat.controllo_del_formato_la_risposta", {
    errors: errors.slice(0, 3).join("; ") + (errors.length > 3 ? "; …" : ""),
  });

export const selfCheckText = (failed: string[]) =>
  t(failed.length === 1 ? "chat.self_check_one" : "chat.self_check_many", { list: failed.join(", ") });

/** `name` of the stored user messages that hand the final check's objection back to the model (crates/aiw-agent `CHECK_NAME`). */
export const CHECK = "aiw.check";

const ROLE_LABEL: Record<string, string> = {
  get plan() {
    return t("chat.pianifica");
  },
  get act() {
    return t("chat.esegue");
  },
  get check() {
    return t("chat.verifica");
  },
  get summarize() {
    return t("chat.riassume");
  },
};

/** The small label of a call in a run with model roles: «Pianifica · qwen3-8b». */
export function modelLabel(role: string | null | undefined, model: string | undefined): string {
  const r = role ? ROLE_LABEL[role] : undefined;
  return [r, model].filter(Boolean).join(" · ") || t("chat.modello");
}

/** The note for the result of the final check. */
export const checkText = (passed: boolean, note?: string | null) =>
  passed
    ? t("chat.verifica_finale_tutto_a_posto")
    : t("chat.final_check_failed", { note: note ?? t("chat.qualcosa_non_torna") });

/** The note for a run that uses one model although the agent asks for roles (a model does not fit, or the engine holds one at a time). */
export const rolesNoteText = (notes: string[]) => notes.join(" ");
