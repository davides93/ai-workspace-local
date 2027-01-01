import { formatRouteExclusion } from "../../../shared/api/errors";
import { type AgEvent, type AiwImage, type ApprovalRequest, CLOUD_NOTICE_MESSAGE } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import {
  asQuestionOutcome,
  asSecretOutcome,
  parseQuestion,
  parseQuestionResult,
  parseSecret,
  parseSecretResult,
  QUESTION_EVENT,
  QUESTION_RESOLVED_EVENT,
  SECRET_EVENT,
  SECRET_RESOLVED_EVENT,
  SECRET_TOOL,
  toAnswer,
  toolOfQuestion,
} from "../../ask/model";
import { type A2uiMessage, applyA2ui } from "../a2ui";
import { latestTurnCitations, parseCitationsEvent } from "./citations";
import {
  ATTACHMENTS_EVENT,
  CHECK,
  CITATIONS_EVENT,
  CLOUD_BUDGET_EVENT,
  checkText,
  ESCALATION_EVENT,
  FORMAT_CHECK,
  formatCheckText,
  HANDOFF,
  type Item,
  MESSAGE_STATS_EVENT,
  type MessageStats,
  modelLabel,
  PRIVACY_EVENT,
  type PrivacyNotice,
  readsExternalContent,
  rolesNoteText,
  SELF_CHECK,
  selfCheckText,
  type ToolImage,
} from "./items";
import { resultStatus } from "./tools";

type Of<K extends Item["kind"]> = Extract<Item, { kind: K }>;

/** Index of the row of `kind` with this id, searching from the end (the live rows are the last ones). */
function indexOf(items: Item[], kind: Item["kind"], id: string): number {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === kind && "id" in it && it.id === id) return i;
  }
  return -1;
}

interface ReduceState {
  items: Item[];
  cloned: boolean;
}

function ensureCloned(state: ReduceState): Item[] {
  if (!state.cloned) {
    state.items = state.items.slice();
    state.cloned = true;
  }
  return state.items;
}

function append(state: ReduceState, ...added: Item[]): void {
  ensureCloned(state).push(...added);
}

function replaceAt(state: ReduceState, i: number, item: Item): void {
  ensureCloned(state)[i] = item;
}

function updateInState<K extends "text" | "reasoning" | "tool" | "subagent">(
  state: ReduceState,
  kind: K,
  id: string,
  fn: (it: Of<K>) => Of<K>,
): void {
  const i = indexOf(state.items, kind, id);
  if (i < 0) return;
  const cur = state.items[i] as Of<K>;
  const next = fn(cur);
  if (next !== cur) replaceAt(state, i, next);
}

/** A well-formed cloud escalation notice payload (`aiw.escalation` live event or persisted `aiw.cloud_notice` system message). */
export function parseCloudNotice(value: unknown): { provider: string; model?: string; reason?: string } | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  const str = (k: string): string | undefined =>
    typeof v[k] === "string" && v[k].trim().length > 0 ? v[k].trim() : undefined;
  const provider = str("provider") ?? str("name") ?? str("runtime");
  if (!provider) return null;
  const model = str("model");
  const fallbackNote =
    v.fallback && typeof v.fallback === "object" && typeof (v.fallback as Record<string, unknown>).note === "string"
      ? ((v.fallback as Record<string, unknown>).note as string).trim() || undefined
      : undefined;
  const reason = str("escalation_reason") ?? str("reason") ?? fallbackNote;
  return {
    provider,
    ...(model ? { model } : {}),
    ...(reason ? { reason } : {}),
  };
}

/**
 * Formats a cloud token budget fallback notice (`aiw.cloud_budget` live event or persisted system message).
 * Uses localized copy when `used` and `limit` are present, falling back to `message` otherwise.
 */
export function parseCloudBudgetNotice(value: unknown): string | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  const nonNegInt = (k: string): number | undefined =>
    typeof v[k] === "number" && Number.isFinite(v[k]) && (v[k] as number) >= 0 ? Math.floor(v[k] as number) : undefined;
  const str = (k: string): string | undefined =>
    typeof v[k] === "string" && v[k].trim().length > 0 ? v[k].trim() : undefined;
  const used = nonNegInt("used");
  const limit = nonNegInt("limit");
  const role = str("role");
  const message = str("message");
  if (used !== undefined && limit !== undefined) {
    return role
      ? tr("chat.cloud_budget_fallback_role", { used, limit, role })
      : tr("chat.cloud_budget_fallback", { used, limit });
  }
  return message ?? null;
}

/** A well-formed `aiw.privacy` custom event (count-only telemetry, never raw secrets/PII/image bytes). */
export function parsePrivacyEvent(value: unknown): PrivacyNotice | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  const num = (k: string) => (typeof v[k] === "number" && Number.isFinite(v[k]) && v[k] > 0 ? Math.floor(v[k]) : 0);
  const redacted_secrets = num("redacted_secrets");
  const masked_pii = num("masked_pii");
  const stripped_images = num("stripped_images");
  const sent_images = num("sent_images");
  if (redacted_secrets === 0 && masked_pii === 0 && stripped_images === 0 && sent_images === 0) return null;
  return {
    mode: typeof v.mode === "string" ? v.mode : "mask",
    image_policy: typeof v.image_policy === "string" ? v.image_policy : "ask",
    redacted_secrets,
    masked_pii,
    stripped_images,
    sent_images,
    ...(typeof v.runtime === "string" && v.runtime ? { runtime: v.runtime } : {}),
    ...(typeof v.model === "string" && v.model ? { model: v.model } : {}),
  };
}

/** A well-formed `aiw.message_stats` custom event carrying per-message inference telemetry. */
export function parseMessageStatsEvent(value: unknown): { messageId: string; stats: MessageStats } | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  if (typeof v.message_id !== "string" || !v.message_id) return null;
  const nonNeg = (k: string): number | undefined =>
    typeof v[k] === "number" && Number.isFinite(v[k]) && (v[k] as number) >= 0 ? (v[k] as number) : undefined;
  const stats: MessageStats = {};
  const prompt = nonNeg("prompt_tokens");
  if (prompt !== undefined) stats.prompt_tokens = Math.floor(prompt);
  const completion = nonNeg("completion_tokens");
  if (completion !== undefined) stats.completion_tokens = Math.floor(completion);
  const tps = nonNeg("tokens_per_s");
  if (tps !== undefined && tps > 0) stats.tokens_per_s = tps;
  const ttft = nonNeg("ttft_ms");
  if (ttft !== undefined) stats.ttft_ms = Math.round(ttft);
  if (typeof v.finish_reason === "string" && v.finish_reason.trim()) stats.finish_reason = v.finish_reason.trim();
  if (Object.keys(stats).length === 0) return null;
  return { messageId: v.message_id, stats };
}

/** A well-formed `aiw.image` custom event: `{ toolCallId, mime, data }` with `data` as base64 (no `data:` prefix). */
export function parseImageEvent(value: unknown): { toolCallId: string; image: ToolImage } | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Partial<AiwImage>;
  if (typeof v.toolCallId !== "string" || typeof v.mime !== "string" || typeof v.data !== "string") return null;
  if (!/^image\/[a-z0-9.+-]+$/i.test(v.mime)) return null;
  // Tolerate a full data URL: keep only the payload.
  const data = v.data.startsWith("data:") ? v.data.slice(v.data.indexOf(",") + 1) : v.data;
  if (!data || !/^[A-Za-z0-9+/_=-]+$/.test(data.slice(0, 256))) return null;
  return { toolCallId: v.toolCallId, image: { mime: v.mime, data } };
}

function settleInState(state: ReduceState): void {
  const items = state.items;
  for (let i = 0; i < items.length; i++) {
    const it = items[i];
    if ((it.kind === "text" || it.kind === "reasoning") && it.streaming) {
      replaceAt(state, i, { ...it, streaming: false });
    } else if (it.kind === "tool" && it.status === "running") {
      replaceAt(state, i, { ...it, status: "interrupted" });
    } else if (it.kind === "subagent" && it.result === undefined && !it.interrupted) {
      replaceAt(state, i, { ...it, interrupted: true });
    } else if (it.kind === "approval" && it.resolved === undefined) {
      replaceAt(state, i, { ...it, resolved: false });
    } else if ((it.kind === "question" || it.kind === "secret") && it.outcome === undefined) {
      // Nobody can answer a question or provide a secret of a run that is over.
      replaceAt(state, i, { ...it, outcome: "cancelled" });
    }
  }
}

/**
 * The run is over (finished, failed or stopped): nothing is streaming, running or waiting any more.
 * Returns the same array when there is nothing to settle.
 */
export function settle(items: Item[]): Item[] {
  const state: ReduceState = { items, cloned: false };
  settleInState(state);
  return state.items;
}

function applyEvent(state: ReduceState, e: AgEvent): void {
  switch (e.type) {
    case "TEXT_MESSAGE_START": {
      const citations = latestTurnCitations(state.items);
      append(state, { kind: "text", id: e.messageId, text: "", streaming: true, ...(citations ? { citations } : {}) });
      return;
    }
    case "TEXT_MESSAGE_CONTENT":
      if (indexOf(state.items, "text", e.messageId) < 0) {
        const citations = latestTurnCitations(state.items);
        append(state, {
          kind: "text",
          id: e.messageId,
          text: e.delta,
          streaming: true,
          ...(citations ? { citations } : {}),
        });
      } else {
        updateInState(state, "text", e.messageId, (it) => ({ ...it, text: it.text + e.delta }));
      }
      return;
    case "TEXT_MESSAGE_END":
      updateInState(state, "text", e.messageId, (it) => ({ ...it, streaming: false }));
      return;
    case "REASONING_START":
      append(state, { kind: "reasoning", id: e.messageId, text: "", streaming: true, startedAt: e.timestamp });
      return;
    case "REASONING_MESSAGE_CONTENT":
      updateInState(state, "reasoning", e.messageId, (it) => ({ ...it, text: it.text + e.delta }));
      return;
    case "REASONING_END":
      updateInState(state, "reasoning", e.messageId, (it) => ({ ...it, streaming: false, endedAt: e.timestamp }));
      return;
    case "TOOL_CALL_START":
      append(state, {
        kind: "tool",
        id: e.toolCallId,
        name: e.toolCallName,
        args: "",
        status: "running",
        startedAt: e.timestamp,
      });
      return;
    case "TOOL_CALL_ARGS":
      updateInState(state, "tool", e.toolCallId, (it) => ({ ...it, args: it.args + e.delta }));
      return;
    case "TOOL_CALL_RESULT":
      if (!closeAskInState(state, e.toolCallId, e.content)) {
        updateInState(state, "tool", e.toolCallId, (it) => ({
          ...it,
          result: e.content,
          status: resultStatus(e.content),
          endedAt: e.timestamp,
        }));
      }
      return;
    case "SUBAGENT_STARTED":
      append(state, { kind: "subagent", id: e.subagentId, name: e.name, ...(e.runId ? { runId: e.runId } : {}) });
      return;
    case "SUBAGENT_FINISHED":
      updateInState(state, "subagent", e.subagentId, (it) => ({ ...it, result: e.result ?? "completato" }));
      return;
    case "CUSTOM":
      applyCustom(state, e.name, e.value);
      return;
    case "RUN_FINISHED":
      settleInState(state);
      return;
    case "RUN_ERROR":
      settleInState(state);
      append(state, {
        kind: "error",
        id: `err-${state.items.length}`,
        message: e.message,
        code: e.code,
        ...(e.params ? { params: e.params } : {}),
      });
      return;
    default:
      return;
  }
}

/** Folds one AG-UI event into the conversation rows (pure: returns a new array). */
export function reduce(items: Item[], e: AgEvent): Item[] {
  const state: ReduceState = { items, cloned: false };
  applyEvent(state, e);
  return state.items;
}

/** Folds a batch of AG-UI events into the conversation rows, cloning `items` at most once. */
export function reduceBatch(items: Item[], events: readonly AgEvent[]): Item[] {
  if (events.length === 0) return items;
  const state: ReduceState = { items, cloned: false };
  for (let i = 0; i < events.length; i++) {
    applyEvent(state, events[i]);
  }
  return state.items;
}

interface RuntimeEvent {
  runtime?: string;
  name?: string;
  model?: string;
  context?: number;
  remote?: boolean;
  escalated?: boolean;
  escalation_reason?: string | null;
  reason?: string;
  alternatives?: { name?: string; runtime?: string; reason?: string }[];
  excluded?: {
    name?: string;
    runtime?: string;
    reason?: string;
    reason_code?: string;
    reason_params?: Record<string, unknown>;
  }[];
  fallback?: { from?: string; note?: string } | null;
}

function runtimeRows(length: number, value: unknown): Item[] {
  const v = (value ?? {}) as RuntimeEvent;
  const name = v.name ?? v.runtime ?? "runtime";
  const routeRow: Item = {
    kind: "route",
    id: `rr-${length}`,
    label: t(v.fallback?.note ? "chat.runtime" : "chat.runtime_automatico", { name }),
    lines: routeLines(v),
  };
  if (v.escalated) {
    const reason =
      (typeof v.escalation_reason === "string" && v.escalation_reason.trim()) ||
      (typeof v.fallback?.note === "string" && v.fallback.note.trim()) ||
      (typeof v.reason === "string" && v.reason.trim()) ||
      undefined;
    const notice: Item = {
      kind: "cloud_notice",
      id: `cn-${length}`,
      provider: name,
      model: v.model || undefined,
      reason,
    };
    return [notice, routeRow];
  }
  if (v.fallback?.note) {
    return [{ kind: "note", id: `rt-${length}`, text: `${v.fallback.note}.` }, routeRow];
  }
  return [routeRow];
}

function routeLines(v: RuntimeEvent): string[] {
  const lines = [
    v.reason ? tr("chat.perche", { reason: v.reason }) : "",
    v.model
      ? tr(v.context ? "chat.model_with_context" : "chat.model_line", { model: v.model, context: v.context ?? "" })
      : "",
  ];
  for (const a of v.alternatives ?? [])
    lines.push(tr("chat.alternativa", { name: a.name ?? a.runtime ?? "", reason: a.reason ?? "" }));
  for (const x of v.excluded ?? [])
    lines.push(tr("chat.escluso", { name: x.name ?? x.runtime ?? "", reason: formatRouteExclusion(x) }));
  return lines.filter((l) => l !== "");
}

/**
 * The row of a question or a request for a secret takes the place of the card of the tool call that asked it (the event
 * carries no call id: the call is the first one of that tool, in this turn, still running: the ones before it already have
 * their row). Without such a call the row is added at the end.
 */
function openAskInState(state: ReduceState, tool: string, row: (callId: string | undefined) => Item): void {
  const items = state.items;
  let turn = 0;
  for (let i = items.length - 1; i >= 0; i--) {
    if (items[i].kind === "user" || items[i].kind === "action") {
      turn = i + 1;
      break;
    }
  }
  for (let i = turn; i < items.length; i++) {
    const it = items[i];
    if (it.kind === "tool" && it.name === tool && it.status === "running") {
      replaceAt(state, i, row(it.id));
      return;
    }
  }
  append(state, row(undefined));
}

/**
 * The result of the `ask_user` or `aiw_secret_request` call closes its row when the event that closes it was missed.
 * Returns `false` when no open row stands for this call (the normal tool card takes the result).
 */
function closeAskInState(state: ReduceState, callId: string, content: string): boolean {
  const items = state.items;
  const i = items.findIndex((x) => (x.kind === "question" || x.kind === "secret") && x.callId === callId);
  if (i < 0) return false;
  const it = items[i];
  if ((it.kind !== "question" && it.kind !== "secret") || it.outcome !== undefined) return true;
  if (it.kind === "question") {
    const r = parseQuestionResult(content);
    replaceAt(state, i, { ...it, outcome: r?.outcome ?? "cancelled", answer: r?.answer ?? null });
  } else {
    replaceAt(state, i, { ...it, outcome: parseSecretResult(content) ?? "cancelled" });
  }
  return true;
}

function applyCustom(state: ReduceState, name: string, value: unknown): void {
  const items = state.items;
  switch (name) {
    case "a2ui": {
      const v = value as { surfaceId: string; messages: A2uiMessage[] };
      const i = items.findIndex((x) => x.kind === "surface" && x.id === v.surfaceId);
      if (i >= 0) {
        const it = items[i] as Of<"surface">;
        const surface = applyA2ui(it.surface, v.messages);
        if (!surface) return;
        replaceAt(state, i, { ...it, surface });
        return;
      }
      const surface = applyA2ui(null, v.messages);
      if (surface) append(state, { kind: "surface", id: v.surfaceId, surface });
      return;
    }
    case SELF_CHECK:
      append(state, {
        kind: "note",
        id: `sc-${items.length}`,
        text: selfCheckText((value as { failed?: string[] }).failed ?? []),
      });
      return;
    case "aiw.model": {
      const v = value as { role?: string | null; model?: string; runtime?: string };
      const label = modelLabel(v.role, v.model);
      // Only when it changes within this turn: a run of calls by the same model gets one label.
      for (let i = items.length - 1; i >= 0; i--) {
        const x = items[i];
        if (x.kind === "user") break;
        if (x.kind === "model") {
          if (x.label === label) return;
          break;
        }
      }
      append(state, {
        kind: "model",
        id: `md-${items.length}`,
        label,
        title: [v.runtime, v.model].filter(Boolean).join(" · "),
      });
      return;
    }
    case "aiw.runtime":
      append(state, ...runtimeRows(items.length, value));
      return;
    case ESCALATION_EVENT:
    case CLOUD_NOTICE_MESSAGE: {
      const notice = parseCloudNotice(value);
      if (!notice) return;
      append(state, { kind: "cloud_notice", id: `cn-${items.length}`, ...notice });
      return;
    }
    case CLOUD_BUDGET_EVENT: {
      const text = parseCloudBudgetNotice(value);
      if (!text) return;
      const last = items[items.length - 1];
      if (last?.kind === "note" && last.text === text) return;
      append(state, { kind: "note", id: `cb-${items.length}`, text });
      return;
    }
    case "aiw.roles": {
      const notes = (value as { notes?: string[] }).notes ?? [];
      if (notes.length > 0) append(state, { kind: "note", id: `rl-${items.length}`, text: rolesNoteText(notes) });
      return;
    }
    case CHECK: {
      const v = value as { passed?: boolean; note?: string | null };
      append(state, { kind: "note", id: `ck-${items.length}`, text: checkText(v.passed !== false, v.note) });
      return;
    }
    case FORMAT_CHECK:
      append(state, {
        kind: "note",
        id: `fc-${items.length}`,
        text: formatCheckText((value as { errors?: string[] }).errors ?? []),
      });
      return;
    case HANDOFF: {
      const v = value as { to?: string; to_name?: string };
      append(state, {
        kind: "note",
        id: `ho-${items.length}`,
        text: tr("chat.la_conversazione_passa_a", { name: v.to_name ?? v.to ?? tr("chat.un_altro_agente") }),
      });
      return;
    }
    case "aiw.budget_exceeded": {
      const reason = (value as { reason?: string }).reason;
      append(state, {
        kind: "note",
        id: `bx-${items.length}`,
        text: tr(reason ? "chat.budget_exhausted_reason" : "chat.budget_del_run_esaurito_l", { reason: reason ?? "" }),
      });
      return;
    }
    case ATTACHMENTS_EVENT: {
      const warning = (value as { warning?: unknown } | null)?.warning;
      if (typeof warning === "string" && warning)
        append(state, { kind: "warning", id: `aw-${items.length}`, text: warning });
      return;
    }
    case PRIVACY_EVENT: {
      const notice = parsePrivacyEvent(value);
      if (!notice) return;
      append(state, { kind: "privacy", id: `pv-${items.length}`, notice });
      return;
    }
    case MESSAGE_STATS_EVENT: {
      const parsed = parseMessageStatsEvent(value);
      if (!parsed) return;
      updateInState(state, "text", parsed.messageId, (it) => ({ ...it, stats: parsed.stats }));
      return;
    }
    case "aiw.format_error":
      append(state, { kind: "note", id: `fe-${items.length}`, text: tr("chat.la_risposta_non_rispetta_lo") });
      return;
    case "aiw.approval_request": {
      const req = value as ApprovalRequest;
      if (!req?.id || items.some((x) => x.kind === "approval" && x.req.id === req.id)) return;
      append(state, {
        kind: "approval",
        req,
        ...(readsExternalContent(items) ? { afterExternal: true } : {}),
      });
      return;
    }
    case QUESTION_EVENT: {
      const q = parseQuestion(value);
      // The same question again (the events of a run replayed on re-attach): the row is already there.
      if (!q || items.some((x) => x.kind === "question" && x.id === q.id)) return;
      openAskInState(state, toolOfQuestion(q), (callId) => ({
        kind: "question",
        id: q.id,
        ...(callId ? { callId } : {}),
        q,
      }));
      return;
    }
    case QUESTION_RESOLVED_EVENT: {
      const v = (value ?? {}) as { id?: string; outcome?: string; answer?: unknown };
      for (let i = 0; i < items.length; i++) {
        const x = items[i];
        if (x.kind === "question" && x.id === v.id && x.outcome === undefined) {
          replaceAt(state, i, {
            ...x,
            outcome: asQuestionOutcome(v.outcome) ?? "cancelled",
            answer: toAnswer(v.answer),
          });
        }
      }
      return;
    }
    case SECRET_EVENT: {
      const req = parseSecret(value);
      if (!req || items.some((x) => x.kind === "secret" && x.id === req.id)) return;
      openAskInState(state, SECRET_TOOL, (callId) => ({
        kind: "secret",
        id: req.id,
        ...(callId ? { callId } : {}),
        req,
      }));
      return;
    }
    case SECRET_RESOLVED_EVENT: {
      const v = (value ?? {}) as { id?: string; outcome?: string };
      for (let i = 0; i < items.length; i++) {
        const x = items[i];
        if (x.kind === "secret" && x.id === v.id && x.outcome === undefined) {
          replaceAt(state, i, { ...x, outcome: asSecretOutcome(v.outcome) ?? "cancelled" });
        }
      }
      return;
    }
    case "aiw.approval_resolved": {
      const v = value as { id: string; allowed: boolean };
      for (let i = 0; i < items.length; i++) {
        const x = items[i];
        if (x.kind === "approval" && x.req.id === v.id) {
          replaceAt(state, i, { ...x, resolved: v.allowed });
        }
      }
      return;
    }
    case CITATIONS_EVENT: {
      const ev = parseCitationsEvent(value);
      if (!ev) return;
      if (ev.toolCallId && indexOf(items, "tool", ev.toolCallId) >= 0) {
        updateInState(state, "tool", ev.toolCallId, (it) => ({ ...it, citations: ev.citations }));
        return;
      }
      for (let i = items.length - 1; i >= 0; i--) {
        const it = items[i];
        if (it.kind === "user" || it.kind === "action") break;
        if (it.kind === "tool" && it.name === "kb_search") {
          replaceAt(state, i, { ...it, citations: ev.citations });
          return;
        }
      }
      return;
    }
    case "aiw.image": {
      // Screenshot of a browser or computer-use tool: shown inside the card of that tool call.
      const ev = parseImageEvent(value);
      if (!ev) return;
      updateInState(state, "tool", ev.toolCallId, (it) =>
        it.images?.some((x) => x.data === ev.image.data) ? it : { ...it, images: [...(it.images ?? []), ev.image] },
      );
      return;
    }
    default:
      return;
  }
}
