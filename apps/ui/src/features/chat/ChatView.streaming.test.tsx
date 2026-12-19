import { act, screen, waitFor, within } from "@testing-library/react";
import { memo, type ComponentProps } from "react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { AgEvent } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";

const renderCounts = vi.hoisted(() => ({
  SessionList: 0,
  ChatHeader: 0,
  InspectorBody: 0,
  Composer: 0,
}));

const actualRefs = vi.hoisted(() => ({
  SessionList: null as unknown,
  ChatHeader: null as unknown,
  InspectorBody: null as unknown,
  Composer: null as unknown,
}));

vi.mock("./components/SessionList", async () => {
  const actual = await vi.importActual<typeof import("./components/SessionList")>("./components/SessionList");
  actualRefs.SessionList = actual.SessionList;
  const Wrapped = memo(function SpiedSessionList(props: ComponentProps<typeof actual.SessionList>) {
    renderCounts.SessionList++;
    return <actual.SessionList {...props} />;
  });
  return { ...actual, SessionList: Wrapped };
});

vi.mock("./components/ChatHeader", async () => {
  const actual = await vi.importActual<typeof import("./components/ChatHeader")>("./components/ChatHeader");
  actualRefs.ChatHeader = actual.ChatHeader;
  const Wrapped = memo(function SpiedChatHeader(props: ComponentProps<typeof actual.ChatHeader>) {
    renderCounts.ChatHeader++;
    return <actual.ChatHeader {...props} />;
  });
  return { ...actual, ChatHeader: Wrapped };
});

vi.mock("./components/Inspector", async () => {
  const actual = await vi.importActual<typeof import("./components/Inspector")>("./components/Inspector");
  actualRefs.InspectorBody = actual.InspectorBody;
  const Wrapped = memo(function SpiedInspectorBody(props: ComponentProps<typeof actual.InspectorBody>) {
    renderCounts.InspectorBody++;
    return <actual.InspectorBody {...props} />;
  });
  return { ...actual, InspectorBody: Wrapped };
});

vi.mock("./components/Composer", async () => {
  const actual = await vi.importActual<typeof import("./components/Composer")>("./components/Composer");
  actualRefs.Composer = actual.Composer;
  const Wrapped = memo(function SpiedComposer(props: ComponentProps<typeof actual.Composer>) {
    renderCounts.Composer++;
    return <actual.Composer {...props} />;
  });
  return { ...actual, Composer: Wrapped };
});

describe("ChatView sibling memoization during streaming", () => {
  it("does not re-render SessionList, ChatHeader, InspectorBody, or Composer during steady-state text token streaming", async () => {
    const api = new MockTransport();
    let emit: ((e: AgEvent) => void) | null = null;
    api.activeRun = vi.fn(async (sid: string) => (sid === "ses_pdf" ? "run_live_memo" : null));
    api.subscribeRun = vi.fn((_runId: string, onEvent: (e: AgEvent) => void) => {
      emit = onEvent;
      return () => {
        if (emit === onEvent) emit = null;
        return true;
      };
    });

    await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    await waitFor(() => expect(emit).not.toBeNull());

    // Confirm all four real components are wrapped in React.memo.
    const memoSymbol = Symbol.for("react.memo");
    expect((actualRefs.SessionList as { $$typeof?: symbol })?.$$typeof).toBe(memoSymbol);
    expect((actualRefs.ChatHeader as { $$typeof?: symbol })?.$$typeof).toBe(memoSymbol);
    expect((actualRefs.InspectorBody as { $$typeof?: symbol })?.$$typeof).toBe(memoSymbol);
    expect((actualRefs.Composer as { $$typeof?: symbol })?.$$typeof).toBe(memoSymbol);

    // Start the streaming message and let React settle into steady-state streaming.
    act(() => {
      emit?.({ type: "TEXT_MESSAGE_START", messageId: "m_stream", role: "assistant" });
      emit?.({ type: "TEXT_MESSAGE_CONTENT", messageId: "m_stream", delta: "Start " });
    });
    const log = screen.getByRole("log", { name: "Conversazione" });
    await waitFor(() => expect(within(log).getByText(/Start/)).toBeInTheDocument());

    const before = { ...renderCounts };

    // Stream multiple frames of text tokens.
    for (let frame = 0; frame < 5; frame++) {
      act(() => {
        for (let t = 0; t < 10; t++) {
          emit?.({ type: "TEXT_MESSAGE_CONTENT", messageId: "m_stream", delta: `f${frame}t${t} ` });
        }
      });
      await waitFor(() => expect(within(log).getByText(new RegExp(`f${frame}t9`))).toBeInTheDocument());
    }

    expect(renderCounts.SessionList).toBe(before.SessionList);
    expect(renderCounts.ChatHeader).toBe(before.ChatHeader);
    expect(renderCounts.InspectorBody).toBe(before.InspectorBody);
    expect(renderCounts.Composer).toBe(before.Composer);
  });
});
