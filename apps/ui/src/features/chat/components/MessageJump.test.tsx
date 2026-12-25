import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../../shared/api/context";
import type { Transport } from "../../../shared/api/transport";
import type { Item } from "../model/items";
import { ConversationLog } from "./ConversationLog";

describe("ConversationLog message jump", () => {
  it("tags message rows with data-message-id, skips data-cold on target row, scrolls it into view, and highlights it", () => {
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const api = { system: vi.fn().mockResolvedValue(null) } as unknown as Transport;

    // Build enough items so index 0 is normally marked cold (`coldBefore`).
    const items: Item[] = Array.from({ length: 80 }, (_, idx) =>
      idx % 2 === 0
        ? { kind: "user", id: `msg_${idx}`, text: `Domanda ${idx}` }
        : { kind: "text", id: `msg_${idx}`, text: `Risposta ${idx}`, streaming: false },
    );

    const { container } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <ConversationLog
            items={items}
            state={{ status: "ready" }}
            onRetry={vi.fn()}
            busy={false}
            onRespond={vi.fn()}
            onAction={vi.fn()}
            notice={null}
            empty={null}
            sessionKey="ses_long"
            targetMessageId="msg_1"
          />
        </ApiProvider>
      </QueryClientProvider>,
    );

    const targetRow = container.querySelector('[data-message-id="msg_1"]') as HTMLElement | null;
    expect(targetRow).not.toBeNull();
    expect(targetRow?.classList.contains("is-jump-highlight")).toBe(true);
    expect(targetRow?.querySelector(".ws-bubble")?.hasAttribute("data-cold")).toBe(false);
    expect(scrollIntoView).toHaveBeenCalledTimes(1);

    // Another early assistant row stays cold.
    const otherEarlyRow = container.querySelector('[data-message-id="msg_3"]') as HTMLElement | null;
    expect(otherEarlyRow?.querySelector(".ws-bubble")?.hasAttribute("data-cold")).toBe(true);
  });
});
