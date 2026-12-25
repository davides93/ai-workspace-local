import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { runtimes as mockRuntimes } from "../../shared/api/mock/fixtures";
import type { AgEvent } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";

const initialLlama = mockRuntimes.find((r) => r.id === "llama-server");
const initialLlamaStatus = initialLlama?.status ?? "running";
const initialLlamaModels = [...(initialLlama?.loaded_models ?? [])];
const initialLlamaManaged = initialLlama?.managed;

afterEach(() => {
  if (initialLlama) {
    initialLlama.status = initialLlamaStatus;
    initialLlama.loaded_models = [...initialLlamaModels];
    initialLlama.managed = initialLlamaManaged;
  }
});

describe("ChatHeader one-click local model eject", () => {
  it("shows Eject and Auto-unload in Simple mode, calls unload on click, and updates badge to unloaded", async () => {
    const user = userEvent.setup();
    const api = new MockTransport();
    const spy = vi.spyOn(api, "runtimeAction");

    await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    const ejectBtn = await screen.findByTestId("chat-eject-btn", undefined, { timeout: 5000 });
    expect(ejectBtn).toBeEnabled();
    expect(screen.getByTestId("chat-auto-unload")).toHaveTextContent("60m");

    await user.click(ejectBtn);

    await waitFor(() => expect(spy).toHaveBeenCalledWith("llama-server", "unload", undefined));
    await waitFor(() => expect(screen.queryByTestId("chat-eject-btn")).not.toBeInTheDocument());
    expect(screen.getByText(/Locale · scaricato/)).toBeInTheDocument();
    expect(await screen.findByText(/scaricato dalla memoria/i, { selector: ".toast-text" })).toBeInTheDocument();
  });

  it("shows Eject in Developer mode and disables it while a reply is streaming", async () => {
    const api = new MockTransport();
    let emit: ((e: AgEvent) => void) | null = null;
    api.activeRun = vi.fn(async (sid: string) => (sid === "ses_pdf" ? "run_eject_busy" : null));
    api.subscribeRun = vi.fn((_runId: string, onEvent: (e: AgEvent) => void) => {
      emit = onEvent;
      return () => {
        if (emit === onEvent) emit = null;
        return true;
      };
    });

    await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    await waitFor(() => expect(emit).not.toBeNull(), { timeout: 5000 });

    const ejectBtn = await screen.findByTestId("chat-eject-btn", undefined, { timeout: 5000 });
    expect(ejectBtn).toBeDisabled();
    expect(ejectBtn).toHaveAttribute("title", expect.stringMatching(/Attendi/));
  });

  it("offers neither Eject nor auto-unload for a server AIW did not start", async () => {
    const api = new MockTransport();
    // Ollama or LM Studio already open: `unload` does nothing there and the models listed stay installed.
    if (initialLlama) Object.assign(initialLlama, { managed: false });

    await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    expect(await screen.findByText(/^Locale$/, undefined, { timeout: 5000 })).toBeInTheDocument();
    expect(screen.queryByTestId("chat-eject-btn")).not.toBeInTheDocument();
    expect(screen.queryByTestId("chat-auto-unload")).not.toBeInTheDocument();
  });
});
