import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { McpElicitation, McpPromptInfo } from "../../shared/api/types";
import { renderIn } from "../../test-utils/render";
import { McpElicitationCenter } from "./McpElicitationCenter";
import { McpPromptPicker } from "./McpPromptPicker";

describe("McpPromptPicker accessibility", () => {
  const prompts: McpPromptInfo[] = [
    {
      server_id: "srv1",
      server: "GitHub",
      name: "summarize_pr",
      description: "Summarize a pull request",
      arguments: [
        { name: "repo", description: "Repository slug", required: true },
        { name: "branch", description: "Optional branch", required: false },
      ],
    },
  ];

  it("exposes required state, hides decorative asterisk, links field error, and falls back to FieldError for server errors", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "mcpPromptGet").mockRejectedValue(new Error("Server unreachable"));
    const { user } = renderIn(<McpPromptPicker prompts={prompts} onInsert={vi.fn()} onClose={vi.fn()} />, api);

    const repoInput = document.getElementById("mcp-arg-repo")!;
    const branchInput = document.getElementById("mcp-arg-branch")!;
    const repoLabel = document.querySelector('label[for="mcp-arg-repo"]')!;

    expect(repoInput).toBeRequired();
    expect(repoInput).toHaveAttribute("aria-required", "true");
    expect(repoLabel.querySelector("span[aria-hidden='true']")?.textContent?.trim()).toBe("*");
    expect(branchInput).not.toBeRequired();
    expect(branchInput).not.toHaveAttribute("aria-required");

    // Submitting with missing required argument links error directly to the repo Field.
    await user.click(screen.getByRole("button", { name: /Inserisci nel messaggio/i }));
    const fieldAlert = screen.getByRole("alert");
    expect(fieldAlert.id).toBeTruthy();
    expect(repoInput).toHaveAttribute("aria-invalid", "true");
    expect(repoInput.getAttribute("aria-describedby") ?? "").toContain(fieldAlert.id);

    // Filling repo clears field error; server failure renders in form-level FieldError.
    await user.type(repoInput, "org/repo");
    expect(repoInput).not.toHaveAttribute("aria-invalid");
    await user.click(screen.getByRole("button", { name: /Inserisci nel messaggio/i }));

    const serverAlert = await screen.findByRole("alert");
    expect(serverAlert).toHaveTextContent("Server unreachable");
    expect(serverAlert.id).toBeTruthy();
  });
});

describe("McpElicitationCenter accessibility", () => {
  const elicitation: McpElicitation = {
    id: "eli_1",
    run_id: "run_1",
    server: "Docs",
    message: "Please provide details",
    schema: {
      type: "object",
      properties: {
        nome: { type: "string", title: "Nome", description: "Your name" },
        eta: { type: "integer", title: "Età" },
        ok: { type: "boolean", title: "Conferma" },
      },
      required: ["nome"],
    },
  };

  it("sets required/aria-required with aria-hidden asterisk and binds field errors to failing inputs", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "mcpElicitations").mockResolvedValue([elicitation]);
    const { user } = renderIn(<McpElicitationCenter />, api);

    const nomeInput = await screen.findByRole("textbox", { name: "Nome" });
    const etaInput = screen.getByRole("textbox", { name: "Età" });
    const nomeLabel = document.querySelector(`label[for="${nomeInput.id}"]`)!;

    expect(nomeInput).toBeRequired();
    expect(nomeInput).toHaveAttribute("aria-required", "true");
    expect(nomeLabel.querySelector("span[aria-hidden='true']")?.textContent?.trim()).toBe("*");
    expect(etaInput).not.toBeRequired();

    // Missing required field binds error to nome.
    await user.click(screen.getByRole("button", { name: /Invia/i }));
    const nomeAlert = screen.getByRole("alert");
    expect(nomeInput).toHaveAttribute("aria-invalid", "true");
    expect(nomeInput.getAttribute("aria-describedby") ?? "").toContain(nomeAlert.id);

    // Fixing nome and entering an invalid integer binds error to eta.
    await user.type(nomeInput, "Ada");
    expect(nomeInput).not.toHaveAttribute("aria-invalid");
    await user.type(etaInput, "3.5");
    await user.click(screen.getByRole("button", { name: /Invia/i }));

    const etaAlert = screen.getByRole("alert");
    expect(etaInput).toHaveAttribute("aria-invalid", "true");
    expect(etaInput.getAttribute("aria-describedby") ?? "").toContain(etaAlert.id);
    expect(nomeInput).not.toHaveAttribute("aria-invalid");
  });
});
