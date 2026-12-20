import { ApiError } from "../http";
import {
  type ChatExportFile,
  type ChatExportFormat,
  type ChatImportFailure,
  type ChatImportReport,
  type ChatMessage,
  RUN_ERROR_MESSAGE,
  type Session,
} from "../types";

const PORTABLE_SCHEMA = "aiw.chat_export.v1";
const MAX_IMPORT_BYTES = 25 * 1024 * 1024;

function slugify(title: string): string {
  const slug = title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
  return slug || "chat";
}

function isRunError(m: ChatMessage): boolean {
  return m.role === "system" && m.name === RUN_ERROR_MESSAGE;
}

function roleLabel(role: string): string {
  if (role === "user") return "User";
  if (role === "assistant") return "Assistant";
  if (role === "tool") return "Tool";
  if (role === "system") return "System";
  return role;
}

function portableSession(session: Session, messages: ChatMessage[]) {
  return {
    id: session.id,
    title: session.title,
    agent_id: session.agent_id,
    created_at: session.created_at,
    updated_at: session.updated_at,
    ...(session.last_status ? { last_status: session.last_status } : {}),
    kind: session.kind ?? "user",
    ...(session.parent_id ? { parent_id: session.parent_id } : {}),
    ...(session.fork_message_id ? { fork_message_id: session.fork_message_id } : {}),
    ...(session.topic ? { topic: session.topic } : {}),
    ...(session.pinned_at ? { pinned_at: session.pinned_at } : {}),
    ...(session.archived_at ? { archived_at: session.archived_at } : {}),
    messages: structuredClone(messages),
  };
}

export function mockExportSession(session: Session, messages: ChatMessage[], format: ChatExportFormat): ChatExportFile {
  const slug = slugify(session.title);
  if (format === "json") {
    const doc = {
      schema: PORTABLE_SCHEMA,
      version: 1,
      exported_at: new Date().toISOString(),
      sessions: [portableSession(session, messages)],
    };
    return {
      file_name: `${slug}.json`,
      mime_type: "application/json",
      format: "json",
      content: JSON.stringify(doc, null, 2),
      session_count: 1,
    };
  }
  const visible = messages.filter((m) => !isRunError(m));
  if (format === "md") {
    const lines = [`# ${session.title}`, "", `- Created: ${session.created_at}`, `- Updated: ${session.updated_at}`];
    if (session.topic) lines.push(`- Topic: ${session.topic}`);
    lines.push("");
    for (const m of visible) {
      lines.push(`## ${roleLabel(m.role)}${m.created_at ? ` · ${m.created_at}` : ""}`, "");
      if (m.reasoning?.trim())
        lines.push("<details>", "<summary>Reasoning</summary>", "", m.reasoning.trim(), "", "</details>", "");
      if (m.content.trim()) lines.push(m.content.trim(), "");
    }
    return {
      file_name: `${slug}.md`,
      mime_type: "text/markdown",
      format: "md",
      content: `${lines.join("\n").trimEnd()}\n`,
      session_count: 1,
    };
  }
  const lines = [session.title, `Created: ${session.created_at}`, `Updated: ${session.updated_at}`];
  if (session.topic) lines.push(`Topic: ${session.topic}`);
  lines.push("=".repeat(48), "");
  for (const m of visible) {
    lines.push(`[${roleLabel(m.role)}]${m.created_at ? ` ${m.created_at}` : ""}`);
    if (m.reasoning?.trim()) lines.push(`Reasoning:\n${m.reasoning.trim()}`, "");
    if (m.content.trim()) lines.push(m.content.trim());
    lines.push("");
  }
  return {
    file_name: `${slug}.txt`,
    mime_type: "text/plain",
    format: "txt",
    content: `${lines.join("\n").trimEnd()}\n`,
    session_count: 1,
  };
}

export function mockExportAllSessions(
  all: Session[],
  messagesBySession: Record<string, ChatMessage[]>,
  includeArchived: boolean,
): ChatExportFile {
  const selected = all.filter((s) => {
    if (s.kind === "internal" || s.agent_id.startsWith("proactive:")) return false;
    if (!includeArchived && s.archived_at) return false;
    return true;
  });
  const doc = {
    schema: PORTABLE_SCHEMA,
    version: 1,
    exported_at: new Date().toISOString(),
    sessions: selected.map((s) => portableSession(s, messagesBySession[s.id] ?? [])),
  };
  const stamp = new Date().toISOString().replace(/[-:T]/g, "").slice(0, 15);
  return {
    file_name: `aiw-chats-${stamp}.json`,
    mime_type: "application/json",
    format: "json",
    content: JSON.stringify(doc, null, 2),
    session_count: selected.length,
  };
}

function unixToIso(ts: unknown): string | undefined {
  if (typeof ts === "string" && ts.trim()) {
    const parsed = Date.parse(ts);
    if (!Number.isNaN(parsed)) return ts.trim();
    const num = Number(ts);
    if (Number.isFinite(num) && num > 0) return unixToIso(num);
    return undefined;
  }
  if (typeof ts === "number" && Number.isFinite(ts) && ts > 0) {
    const ms = ts > 1_000_000_000_000 ? ts : ts * 1000;
    return new Date(ms).toISOString();
  }
  return undefined;
}

function normalizeRole(raw: unknown): ChatMessage["role"] {
  const s = String(raw ?? "").toLowerCase();
  if (s === "user" || s === "human") return "user";
  if (s === "tool" || s === "function") return "tool";
  if (s === "system" || s === "developer") return "system";
  return "assistant";
}

function extractText(val: unknown): string {
  if (typeof val === "string") return val;
  if (Array.isArray(val)) {
    return val
      .map((item) => {
        if (typeof item === "string") return item;
        if (item && typeof item === "object") {
          const rec = item as Record<string, unknown>;
          if (typeof rec.text === "string") return rec.text;
          if (typeof rec.content === "string") return rec.content;
        }
        return "";
      })
      .filter(Boolean)
      .join("\n");
  }
  if (val && typeof val === "object") {
    const rec = val as Record<string, unknown>;
    if (rec.parts !== undefined) return extractText(rec.parts);
    if (typeof rec.text === "string") return rec.text;
  }
  return "";
}

export function mockImportSessions(
  raw: string,
  agentId: string,
  nid: (prefix: string) => string,
  persist: (s: Session, msgs: ChatMessage[]) => void,
): ChatImportReport {
  if (raw.length > MAX_IMPORT_BYTES) {
    throw new ApiError(400, "il file supera il limite massimo di 25 MB per l'importazione delle chat");
  }
  if (!raw.trim()) throw new ApiError(400, "il file JSON è vuoto");
  let root: unknown;
  try {
    root = JSON.parse(raw);
  } catch (e) {
    throw new ApiError(400, `JSON non valido: ${e instanceof Error ? e.message : String(e)}`);
  }

  const nowIso = new Date().toISOString();
  const created: Session[] = [];
  const failures: ChatImportFailure[] = [];

  const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
  const isAiw =
    isObj(root) &&
    (root.schema === PORTABLE_SCHEMA ||
      (Array.isArray(root.sessions) && root.sessions.every((s) => isObj(s) && "title" in s && "messages" in s)));

  if (isAiw) {
    const arr = (root as Record<string, unknown>).sessions;
    if (!Array.isArray(arr)) throw new ApiError(400, "export portabile non valido: manca l'array `sessions`");
    const sidMap = new Map<string, string>();
    const midMap = new Map<string, string>();
    const parsedEntries: Array<{ idx: number; rec: Record<string, unknown>; newSid: string; newMids: string[] }> = [];
    for (let i = 0; i < arr.length; i++) {
      const item = arr[i];
      if (!isObj(item) || typeof item.title !== "string") {
        failures.push({ index: i, reason: "sessione portabile non valida" });
        continue;
      }
      const newSid = nid("ses");
      if (typeof item.id === "string") sidMap.set(item.id, newSid);
      const rawMsgs = Array.isArray(item.messages) ? item.messages : [];
      const newMids = rawMsgs.map((m) => {
        const mid = nid("msg");
        if (isObj(m) && typeof m.id === "string") midMap.set(m.id, mid);
        return mid;
      });
      parsedEntries.push({ idx: i, rec: item, newSid, newMids });
    }
    for (const entry of parsedEntries) {
      const { rec, newSid, newMids } = entry;
      const rawMsgs = Array.isArray(rec.messages) ? rec.messages : [];
      const msgs: ChatMessage[] = rawMsgs.filter(isObj).map((m, mi) => ({
        id: newMids[mi] ?? nid("msg"),
        role: normalizeRole(m.role),
        content: typeof m.content === "string" ? m.content : extractText(m.content),
        ...(typeof m.reasoning === "string" ? { reasoning: m.reasoning } : {}),
        ...(Array.isArray(m.tool_calls) ? { tool_calls: m.tool_calls as ChatMessage["tool_calls"] } : {}),
        ...(typeof m.tool_call_id === "string" ? { tool_call_id: m.tool_call_id } : {}),
        ...(typeof m.name === "string" ? { name: m.name } : {}),
        ...(Array.isArray(m.attachments) ? { attachments: m.attachments as ChatMessage["attachments"] } : {}),
        created_at: unixToIso(m.created_at) ?? nowIso,
      }));
      const parentId = typeof rec.parent_id === "string" ? sidMap.get(rec.parent_id) : undefined;
      const forkMsgId =
        parentId && typeof rec.fork_message_id === "string" ? midMap.get(rec.fork_message_id) : undefined;
      const s: Session = {
        id: newSid,
        title: String(rec.title).trim() || "Imported chat",
        agent_id: agentId,
        created_at: unixToIso(rec.created_at) ?? nowIso,
        updated_at: unixToIso(rec.updated_at) ?? nowIso,
        kind: "user",
        ...(typeof rec.last_status === "string" ? { last_status: rec.last_status as Session["last_status"] } : {}),
        ...(parentId ? { parent_id: parentId } : {}),
        ...(forkMsgId ? { fork_message_id: forkMsgId } : {}),
        ...(typeof rec.topic === "string" ? { topic: rec.topic } : {}),
        ...(typeof rec.pinned_at === "string" ? { pinned_at: rec.pinned_at } : {}),
        ...(typeof rec.archived_at === "string" ? { archived_at: rec.archived_at } : {}),
      };
      persist(s, msgs);
      created.push(s);
    }
    return { format: "aiw", imported: created.length, failed: failures.length, sessions: created, failures };
  }

  const items = Array.isArray(root) ? root : [root];
  if (items.length === 0) throw new ApiError(400, "il file JSON non contiene alcuna conversazione");

  const isChatGpt = items.some((x) => isObj(x) && isObj(x.mapping));
  const isOpenWebUi = items.some(
    (x) =>
      isObj(x) &&
      ((isObj(x.chat) && ("history" in x.chat || "messages" in x.chat)) ||
        (isObj(x.history) && "messages" in x.history) ||
        (Array.isArray(x.messages) && ("title" in x || "timestamp" in x || "id" in x))),
  );

  if (!isChatGpt && !isOpenWebUi) {
    throw new ApiError(
      400,
      "schema JSON non riconosciuto: supportati export portabili AI Workspace, ChatGPT (conversations.json) e Open WebUI",
    );
  }

  if (isChatGpt) {
    items.forEach((item, index) => {
      if (!isObj(item) || !isObj(item.mapping)) {
        failures.push({ index, reason: "manca il campo `mapping` nella conversazione ChatGPT" });
        return;
      }
      const mapping = item.mapping as Record<string, Record<string, unknown>>;
      const order: string[] = [];
      const curNode = typeof item.current_node === "string" && mapping[item.current_node] ? item.current_node : null;
      if (curNode) {
        let cur: string | null = curNode;
        const seen = new Set<string>();
        while (cur && !seen.has(cur)) {
          seen.add(cur);
          order.push(cur);
          const parent: unknown = mapping[cur]?.parent;
          cur = typeof parent === "string" && mapping[parent] ? parent : null;
        }
        order.reverse();
      } else {
        let cur = Object.keys(mapping).find((k) => !mapping[k]?.parent || !mapping[String(mapping[k].parent)]) ?? null;
        const seen = new Set<string>();
        while (cur && !seen.has(cur)) {
          seen.add(cur);
          order.push(cur);
          const ch = mapping[cur]?.children;
          cur =
            Array.isArray(ch) && ch.length > 0 && typeof ch[ch.length - 1] === "string"
              ? String(ch[ch.length - 1])
              : null;
        }
      }
      const msgs: ChatMessage[] = [];
      for (const id of order) {
        const msg = mapping[id]?.message;
        if (!isObj(msg)) continue;
        const author = isObj(msg.author) ? msg.author : {};
        const role = normalizeRole(author.role);
        const content = extractText(msg.content);
        if (!content.trim()) continue;
        msgs.push({ id: nid("msg"), role, content, created_at: unixToIso(msg.create_time) ?? nowIso });
      }
      const createdAt = unixToIso(item.create_time) ?? msgs[0]?.created_at ?? nowIso;
      const updatedAt = unixToIso(item.update_time) ?? msgs[msgs.length - 1]?.created_at ?? createdAt;
      const s: Session = {
        id: nid("ses"),
        title:
          (typeof item.title === "string" && item.title.trim()) || msgs[0]?.content.slice(0, 60) || "Imported chat",
        agent_id: agentId,
        created_at: createdAt,
        updated_at: updatedAt,
        kind: "user",
        ...(item.is_archived === true ? { archived_at: updatedAt } : {}),
      };
      persist(s, msgs);
      created.push(s);
    });
    return { format: "chatgpt", imported: created.length, failed: failures.length, sessions: created, failures };
  }

  items.forEach((item, index) => {
    if (!isObj(item)) {
      failures.push({ index, reason: "voce conversazione Open WebUI non è un oggetto JSON" });
      return;
    }
    const chatObj = isObj(item.chat) ? item.chat : item;
    const rawList: Record<string, unknown>[] = [];
    if (isObj(chatObj.history) && isObj(chatObj.history.messages)) {
      const map = chatObj.history.messages as Record<string, Record<string, unknown>>;
      const curId =
        typeof chatObj.history.currentId === "string" && map[chatObj.history.currentId]
          ? chatObj.history.currentId
          : null;
      if (curId) {
        let cur: string | null = curId;
        const seen = new Set<string>();
        while (cur && !seen.has(cur) && map[cur]) {
          seen.add(cur);
          rawList.push(map[cur]);
          const p: unknown = map[cur].parentId;
          cur = typeof p === "string" && map[p] ? p : null;
        }
        rawList.reverse();
      }
    }
    if (rawList.length === 0 && Array.isArray(chatObj.messages)) {
      for (const m of chatObj.messages) if (isObj(m)) rawList.push(m);
    }
    const msgs: ChatMessage[] = rawList
      .map((m): ChatMessage | null => {
        const content = extractText(m.content);
        if (!content.trim()) return null;
        return {
          id: nid("msg"),
          role: normalizeRole(m.role),
          content,
          created_at: unixToIso(m.timestamp ?? m.created_at) ?? nowIso,
        };
      })
      .filter((m): m is ChatMessage => m !== null);

    const createdAt = unixToIso(item.created_at ?? chatObj.timestamp) ?? msgs[0]?.created_at ?? nowIso;
    const updatedAt = unixToIso(item.updated_at) ?? msgs[msgs.length - 1]?.created_at ?? createdAt;
    const title =
      (typeof item.title === "string" && item.title.trim()) ||
      (typeof chatObj.title === "string" && chatObj.title.trim()) ||
      msgs[0]?.content.slice(0, 60) ||
      "Imported chat";
    const s: Session = {
      id: nid("ses"),
      title,
      agent_id: agentId,
      created_at: createdAt,
      updated_at: updatedAt,
      kind: "user",
      ...(item.pinned === true ? { pinned_at: updatedAt } : {}),
      ...(item.archived === true ? { archived_at: updatedAt } : {}),
    };
    persist(s, msgs);
    created.push(s);
  });
  return { format: "openwebui", imported: created.length, failed: failures.length, sessions: created, failures };
}
