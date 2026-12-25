import { QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../shared/api/context";
import { MockTransport } from "../../shared/api/mock";
import type { ToolInfo } from "../../shared/api/types";
import { dismissToast, useToasts } from "../../shared/lib/toast";
import { createQueryClient } from "../../shared/query/client";
import { qk } from "../../shared/query/keys";
import { useSetToolsEnabled } from "./api";

function useTestHarness() {
  const mutation = useSetToolsEnabled();
  const toasts = useToasts();
  return { mutation, toasts };
}

describe("useSetToolsEnabled", () => {
  afterEach(() => {
    const { result, unmount } = renderHook(() => useToasts());
    act(() => {
      for (const item of result.current) dismissToast(item.id);
    });
    unmount();
  });

  it("rolls back cached tools and emits a single critical toast when setToolEnabled fails", async () => {
    const api = new MockTransport();
    const initialTools: ToolInfo[] = [
      {
        name: "shell",
        description: "Run shell commands",
        source: "builtin",
        risk: "exec",
        enabled: true,
        available: true,
        parameters: {},
      },
    ];
    vi.spyOn(api, "tools").mockResolvedValue(initialTools);
    vi.spyOn(api, "setToolEnabled").mockRejectedValue(new Error("Engine unavailable"));

    const client = createQueryClient();
    client.setQueryData(qk.tools(), initialTools);

    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <ApiProvider api={api}>{children}</ApiProvider>
      </QueryClientProvider>
    );

    const { result } = renderHook(() => useTestHarness(), { wrapper });

    await act(async () => {
      result.current.mutation.mutate({ names: ["shell"], enabled: false });
    });

    await waitFor(() => expect(result.current.mutation.isError).toBe(true));

    expect(client.getQueryData<ToolInfo[]>(qk.tools())).toEqual(initialTools);
    expect(result.current.toasts).toHaveLength(1);
    expect(result.current.toasts[0]).toMatchObject({
      text: "Engine unavailable",
      tone: "crit",
    });
  });
});
