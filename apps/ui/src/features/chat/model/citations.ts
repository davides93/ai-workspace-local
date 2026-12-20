import type { Item, KbCitation } from "./items";

/** Parses a live `aiw.citations` custom AG-UI event payload. */
export function parseCitationsEvent(value: unknown): { toolCallId?: string; citations: KbCitation[] } | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  if (!Array.isArray(v.citations)) return null;
  const citations: KbCitation[] = [];
  for (let i = 0; i < v.citations.length; i++) {
    const raw = v.citations[i];
    if (!raw || typeof raw !== "object") continue;
    const r = raw as Record<string, unknown>;
    const document_name = typeof r.document_name === "string" ? r.document_name.trim() : "";
    const text = typeof r.text === "string" ? r.text.trim() : "";
    if (!document_name || !text) continue;
    const index =
      typeof r.index === "number" && Number.isFinite(r.index) && r.index >= 1
        ? Math.floor(r.index)
        : citations.length + 1;
    const part = typeof r.part === "number" && Number.isFinite(r.part) && r.part >= 1 ? Math.floor(r.part) : 1;
    const chunk_id = typeof r.chunk_id === "string" && r.chunk_id.trim() ? r.chunk_id.trim() : `cite-${index}-${part}`;
    citations.push({
      index,
      chunk_id,
      ...(typeof r.document_id === "string" && r.document_id ? { document_id: r.document_id } : {}),
      document_name,
      ...(typeof r.collection_id === "string" && r.collection_id ? { collection_id: r.collection_id } : {}),
      ...(typeof r.collection_name === "string" && r.collection_name ? { collection_name: r.collection_name } : {}),
      part,
      ...(typeof r.score === "number" && Number.isFinite(r.score) ? { score: r.score } : {}),
      text,
    });
  }
  if (citations.length === 0) return null;
  const toolCallId = typeof v.toolCallId === "string" && v.toolCallId ? v.toolCallId : undefined;
  return { ...(toolCallId ? { toolCallId } : {}), citations };
}

/**
 * Fallback parser for stored `kb_search` tool results (`render_tool_hits` in `crates/aiw-engine/src/kb.rs`).
 * Reconstructs structured citations on session reload without requiring a database schema migration.
 */
export function parseKbSearchResult(content: string, argsJson?: string): KbCitation[] {
  if (!content) return [];
  let collectionFallback: string | undefined;
  if (argsJson) {
    try {
      const parsed = JSON.parse(argsJson) as { collection?: unknown };
      if (typeof parsed.collection === "string" && parsed.collection.trim()) {
        collectionFallback = parsed.collection.trim();
      }
    } catch {
      /* ignore malformed tool args */
    }
  }
  const normalized = content.replace(/\r\n/g, "\n");
  const headerRe = /^\[(\d+)\]\s+\[(.+?)\s+·\s+(?:parte|part)\s+(\d+)\]\s*$/gm;
  const matches: Array<{ index: number; document_name: string; part: number; start: number; bodyStart: number }> = [];
  for (let m = headerRe.exec(normalized); m !== null; m = headerRe.exec(normalized)) {
    matches.push({
      index: Number(m[1]),
      document_name: m[2].trim(),
      part: Number(m[3]),
      start: m.index,
      bodyStart: m.index + m[0].length,
    });
  }
  if (matches.length === 0) return [];
  const citations: KbCitation[] = [];
  for (let i = 0; i < matches.length; i++) {
    const cur = matches[i];
    const end = i + 1 < matches.length ? matches[i + 1].start : normalized.length;
    let body = normalized.slice(cur.bodyStart, end).trim();
    // Strip trailing keyword-only note appended by render_tool_hits.
    body = body.replace(/\n*\(Ricerca solo per parole chiave:[\s\S]*?\)\s*$/, "").trim();
    if (!cur.document_name || !body) continue;
    citations.push({
      index: cur.index,
      chunk_id: `hist-${cur.index}-${cur.document_name}-${cur.part}`,
      document_name: cur.document_name,
      ...(collectionFallback ? { collection_name: collectionFallback } : {}),
      part: cur.part,
      text: body,
    });
  }
  return citations;
}

/**
 * Finds the most recent `kb_search` citations emitted in the current turn (scanning backward until the
 * previous user message or A2UI action). Returns `undefined` when no KB hits exist for this turn.
 */
export function latestTurnCitations(items: readonly Item[]): KbCitation[] | undefined {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "user" || it.kind === "action") return undefined;
    if (it.kind === "tool" && it.citations && it.citations.length > 0) return it.citations;
  }
  return undefined;
}
