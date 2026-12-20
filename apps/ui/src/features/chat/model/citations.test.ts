import { describe, expect, it } from "vitest";
import type { AgEvent, ChatMessage } from "../../../shared/api/types";
import { parseCitationsEvent, parseKbSearchResult } from "./citations";
import { historyToItems } from "./history";
import { CITATIONS_EVENT, type Item } from "./items";
import { reduce } from "./reduce";
import { toolCategory } from "./tools";

describe("KB citations model", () => {
  it("categorises kb_search under search", () => {
    expect(toolCategory("kb_search").id).toBe("search");
  });

  it("parses a live aiw.citations custom event payload", () => {
    const parsed = parseCitationsEvent({
      toolCallId: "tc-1",
      query: "penale recesso",
      citations: [
        {
          index: 1,
          chunk_id: "c1",
          document_id: "d1",
          document_name: "contratto.pdf",
          collection_id: "col-1",
          collection_name: "Contratti",
          part: 3,
          score: 0.91,
          text: "Il recesso anticipato prevede 30 giorni di preavviso.",
        },
        { index: 2, document_name: "", text: "missing name ignored" },
      ],
    });
    expect(parsed).toEqual({
      toolCallId: "tc-1",
      citations: [
        {
          index: 1,
          chunk_id: "c1",
          document_id: "d1",
          document_name: "contratto.pdf",
          collection_id: "col-1",
          collection_name: "Contratti",
          part: 3,
          score: 0.91,
          text: "Il recesso anticipato prevede 30 giorni di preavviso.",
        },
      ],
    });
    expect(parseCitationsEvent({ citations: [] })).toBeNull();
  });

  it("parses stored kb_search tool output on reload without DB migration", () => {
    const raw = [
      "[1] [contratto.pdf · parte 3]",
      "Il recesso anticipato richiede 30 giorni di preavviso.",
      "",
      "[2] [manuale.md · parte 1]",
      "La procedura di chiusura va inviata via PEC.",
      "",
      "(Ricerca solo per parole chiave: nessun modello di embedding configurato.)",
    ].join("\n");
    const parsed = parseKbSearchResult(raw, JSON.stringify({ query: "recesso", collection: "Contratti" }));
    expect(parsed).toHaveLength(2);
    expect(parsed[0]).toMatchObject({
      index: 1,
      document_name: "contratto.pdf",
      collection_name: "Contratti",
      part: 3,
      text: "Il recesso anticipato richiede 30 giorni di preavviso.",
    });
    expect(parsed[1]).toMatchObject({
      index: 2,
      document_name: "manuale.md",
      collection_name: "Contratti",
      part: 1,
      text: "La procedura di chiusura va inviata via PEC.",
    });
  });

  it("attaches live aiw.citations to the tool item and assistant reply, and resets on the next user turn", () => {
    const events: AgEvent[] = [
      { type: "TOOL_CALL_START", toolCallId: "tc-kb", toolCallName: "kb_search" },
      { type: "TOOL_CALL_ARGS", toolCallId: "tc-kb", delta: '{"query":"recesso"}' },
      { type: "TOOL_CALL_END", toolCallId: "tc-kb" },
      {
        type: "TOOL_CALL_RESULT",
        messageId: "tr-kb",
        toolCallId: "tc-kb",
        content: "[1] [contratto.pdf · parte 2]\nPreavviso di 30 giorni.",
      },
      {
        type: "CUSTOM",
        name: CITATIONS_EVENT,
        value: {
          toolCallId: "tc-kb",
          query: "recesso",
          citations: [
            {
              index: 1,
              chunk_id: "c1",
              document_name: "contratto.pdf",
              collection_name: "Contratti",
              part: 2,
              text: "Preavviso di 30 giorni.",
            },
          ],
        },
      },
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Serve un preavviso di 30 giorni [1]." },
      { type: "TEXT_MESSAGE_END", messageId: "m1" },
    ];

    let items: Item[] = [{ id: "u1", kind: "user", text: "Qual è il preavviso?" }];
    for (const ev of events) items = reduce(items, ev);

    const tool = items.find((it) => it.kind === "tool");
    const reply = items.find((it) => it.kind === "text");
    expect(tool?.kind === "tool" ? tool.citations : undefined).toHaveLength(1);
    expect(reply?.kind === "text" ? reply.citations : undefined).toHaveLength(1);
    expect(reply?.kind === "text" ? reply.citations?.[0].collection_name : undefined).toBe("Contratti");

    // A subsequent turn without kb_search must NOT inherit citations from the previous turn.
    items = [...items, { id: "u2", kind: "user", text: "Grazie!" }];
    items = reduce(items, { type: "TEXT_MESSAGE_START", messageId: "m2", role: "assistant" });
    items = reduce(items, { type: "TEXT_MESSAGE_CONTENT", messageId: "m2", delta: "Prego!" });
    const secondReply = items.filter((it) => it.kind === "text")[1];
    expect(secondReply?.kind === "text" ? secondReply.citations : undefined).toBeUndefined();
  });

  it("reconstructs citations from persisted kb_search history on reload", () => {
    const history: ChatMessage[] = [
      { id: "m1", role: "user", content: "Qual è il preavviso?", created_at: "2026-12-16T10:00:00Z" },
      {
        id: "m2",
        role: "assistant",
        content: "",
        tool_calls: [{ id: "tc-1", name: "kb_search", arguments: '{"query":"preavviso","collection":"Contratti"}' }],
        created_at: "2026-12-16T10:00:01Z",
      },
      {
        id: "m3",
        role: "tool",
        tool_call_id: "tc-1",
        content: "[1] [contratto.pdf · parte 4]\nPreavviso minimo di 30 giorni.",
        created_at: "2026-12-16T10:00:02Z",
      },
      {
        id: "m4",
        role: "assistant",
        content: "Il preavviso minimo è di 30 giorni [1].",
        created_at: "2026-12-16T10:00:03Z",
      },
      { id: "m5", role: "user", content: "Altro?", created_at: "2026-12-16T10:00:04Z" },
      { id: "m6", role: "assistant", content: "Nessun'altra nota [1].", created_at: "2026-12-16T10:00:05Z" },
    ];

    const items = historyToItems(history);
    const replies = items.filter((it) => it.kind === "text");
    expect(replies).toHaveLength(2);
    expect(replies[0].kind === "text" ? replies[0].citations : undefined).toHaveLength(1);
    expect(replies[0].kind === "text" ? replies[0].citations?.[0] : undefined).toMatchObject({
      index: 1,
      document_name: "contratto.pdf",
      collection_name: "Contratti",
      part: 4,
    });
    // Turn without kb_search has no citations.
    expect(replies[1].kind === "text" ? replies[1].citations : undefined).toBeUndefined();
  });
});
