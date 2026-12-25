import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, HttpTransport } from "../../../shared/api/http";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, HarnessOrigin, HarnessSummary } from "../../../shared/api/types";
import { forceLocale } from "../../../shared/i18n";
import { renderIn } from "../../../test-utils/render";
import { HarnessVersions } from "./HarnessVersions";
import contract from "./harness-snapshot.contract.json";

afterEach(() => {
  forceLocale("it");
  vi.unstubAllGlobals();
});

const skillFile = (name: string) => `---\nname: ${name}\ndescription: Test skill\n---\nDo it.\n`;

/** Gives the demo's Coder harness an active version with these skills, named only where `namedIn` says. */
async function activateSkills(api: MockTransport, skills: string[], namedIn: "prompt.md" | "guardrail.md") {
  const files: Record<string, string> = { "prompt.md": "Base prompt." };
  files[namedIn] = `Use ${skills.map((name) => `\`${name}\``).join(" and ")}.`;
  for (const name of skills) files[`skills/${name}/SKILL.md`] = skillFile(name);
  const { version } = await api.saveHarnessVersion("hrn_coder", files, "manuale", {
    harness_id: "hrn_coder",
    version: 0,
  });
  const active = (await api.harnesses()).find((harness) => harness.id === "hrn_coder")?.active ?? null;
  await api.activateHarness("hrn_coder", version, active);
}

async function saveCoderSnapshot(api: MockTransport) {
  const view = renderIn(<HarnessVersions />, api);
  const card = (await screen.findByRole("heading", { name: /Coder/ })).closest(".hv-card") as HTMLElement;
  await view.user.click(within(card).getByRole("button", { name: /^(Save snapshot|Salva snapshot)$/ }));
  return { ...view, card };
}

const versionsOf = async (api: MockTransport, id: string) =>
  (await api.harnesses()).find((harness) => harness.id === id)?.versions;

/** The real HTTP transport with the reads answered locally: only the save goes through `fetch`. */
async function httpSnapshot(status: number, response: unknown) {
  const { "prompt.md": profilePrompt, ...parentFiles } = contract.snapshotRequest.files;
  const coder = (await new MockTransport().agents()).find((agent) => agent.id === "coder");
  if (!coder) throw new Error("demo agent missing");
  const api = new HttpTransport("http://h", "tok");
  vi.spyOn(api, "harnesses").mockResolvedValue([
    { id: "HARNESS_ID", scope: "agent", agent_id: "coder", domain: null, active: 1, versions: [0, 1] },
  ]);
  vi.spyOn(api, "agents").mockResolvedValue([{ ...coder, system_prompt: profilePrompt }]);
  vi.spyOn(api, "agentHarness").mockResolvedValue({ mode: "none" });
  vi.spyOn(api, "harnessVersion").mockResolvedValue({
    n: 1,
    files: { ...parentFiles, "prompt.md": "Old prompt.", "HARNESS.toml": "id = 1" },
  });
  const calls: { method: string | undefined; url: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    calls.push({ method: init.method, url, body: JSON.parse(String(init.body)) });
    return new Response(JSON.stringify(response), { status });
  });
  const view = await saveCoderSnapshot(api as unknown as MockTransport);
  await waitFor(() => expect(calls).toHaveLength(1));
  return { ...view, calls };
}

describe("HarnessVersions", () => {
  it("shows SkeletonLines while loading and ErrorState with a working Retry button on failure", async () => {
    forceLocale("en");
    const api = new MockTransport();
    let rejectFirst!: (reason: unknown) => void;
    const harnessesSpy = vi
      .spyOn(api, "harnesses")
      .mockImplementationOnce(
        () =>
          new Promise<HarnessSummary[]>((_, reject) => {
            rejectFirst = reject;
          }),
      )
      .mockResolvedValueOnce([
        { id: "hrn_demo", scope: "agent", agent_id: "operator", domain: null, active: 0, versions: [0] },
      ]);

    const { user } = renderIn(<HarnessVersions />, api);

    // Loading skeleton is visible while the request is pending.
    expect(screen.getByRole("status", { name: "Loading" })).toBeInTheDocument();

    rejectFirst(new ApiError(503, "Harness store temporarily unavailable"));

    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("Harness store temporarily unavailable")).toBeInTheDocument();

    await user.click(within(alert).getByRole("button", { name: "Try again" }));

    await waitFor(() => expect(harnessesSpy).toHaveBeenCalledTimes(2));
    expect(await screen.findByText("Active: v0")).toBeInTheDocument();
  });

  it("renders harness cards with scope, active version, binding badges, Save snapshot, and Inspect even when only v0 exists", async () => {
    forceLocale("en");
    const api = new MockTransport();
    renderIn(<HarnessVersions />, api);

    // Wait for both demo harnesses (operator bound own, coder unbound with only v0)
    const operatorHeading = await screen.findByRole("heading", { name: /Operatore/ });
    const operatorCard = operatorHeading.closest(".hv-card") as HTMLElement;
    expect(within(operatorCard).getByText("Agent")).toBeInTheDocument();
    expect(within(operatorCard).getByText("Active: v0")).toBeInTheDocument();
    expect(within(operatorCard).getByText("2 snapshots")).toBeInTheDocument();
    expect(await within(operatorCard).findByText("Live: Operatore (own)")).toBeInTheDocument();
    expect(within(operatorCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled();
    expect(within(operatorCard).getAllByRole("button", { name: "Inspect" })).toHaveLength(2);
    expect(within(operatorCard).getAllByRole("button", { name: "Activate" })).toHaveLength(1);

    const coderHeading = await screen.findByRole("heading", { name: /Coder/ });
    const coderCard = coderHeading.closest(".hv-card") as HTMLElement;
    expect(within(coderCard).getByText("Agent")).toBeInTheDocument();
    expect(within(coderCard).getByText("Active: v0")).toBeInTheDocument();
    expect(within(coderCard).getByText("1 snapshot")).toBeInTheDocument();
    expect(within(coderCard).getByText("Unbound · archive only")).toBeInTheDocument();
    expect(within(coderCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled();
    expect(within(coderCard).getByRole("button", { name: "Inspect" })).toBeEnabled();
    expect(within(coderCard).queryByRole("button", { name: "Activate" })).toBeNull();
  });

  it("opens Drawer on Inspect and renders all files returned by harnessVersion", async () => {
    forceLocale("en");
    const api = new MockTransport();
    vi.spyOn(api, "harnessVersion").mockResolvedValue({
      n: 1,
      files: {
        "prompt.md": "# Operator v1\nStrict local guardrails.",
        "rules/safety.md": "Never run destructive commands.",
      },
    });

    const { user } = renderIn(<HarnessVersions />, api);
    const operatorHeading = await screen.findByRole("heading", { name: /Operatore/ });
    const operatorCard = operatorHeading.closest(".hv-card") as HTMLElement;
    await within(operatorCard).findByText("Live: Operatore (own)");

    const inspectButtons = within(operatorCard).getAllByRole("button", { name: "Inspect" });
    await user.click(inspectButtons[1]);

    const drawer = await screen.findByRole("dialog", { name: "Operatore · Version v1" });
    expect(await within(drawer).findByText("prompt.md")).toBeInTheDocument();
    expect(within(drawer).getByText(/Strict local guardrails\./)).toBeInTheDocument();
    expect(within(drawer).getByText("rules/safety.md")).toBeInTheDocument();
    expect(within(drawer).getByText(/Never run destructive commands\./)).toBeInTheDocument();
    expect(
      within(drawer).getByText(/Live impact: Operatore \(own\) will use v1 on the next run\./),
    ).toBeInTheDocument();
    expect(within(drawer).getByRole("button", { name: "Activate v1" })).toBeInTheDocument();
  });

  it("saves a manual snapshot without HARNESS.toml and appends the new version without changing active", async () => {
    forceLocale("en");
    const api = new MockTransport();
    const saveSpy = vi.spyOn(api, "saveHarnessVersion");

    const { user } = renderIn(<HarnessVersions />, api);
    const coderHeading = await screen.findByRole("heading", { name: /Coder/ });
    const coderCard = coderHeading.closest(".hv-card") as HTMLElement;

    await user.click(within(coderCard).getByRole("button", { name: "Save snapshot" }));

    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    const [id, files, origin, parent] = saveSpy.mock.calls[0];
    expect(id).toBe("hrn_coder");
    expect(origin).toBe("manuale");
    expect(parent).toEqual({ harness_id: "hrn_coder", version: 0 });
    expect(Object.keys(files)).toEqual(["prompt.md"]);
    expect("HARNESS.toml" in files).toBe(false);

    // v1 is appended while Active remains v0.
    expect(await within(coderCard).findByText("2 snapshots")).toBeInTheDocument();
    expect(within(coderCard).getByText("Active: v0")).toBeInTheDocument();
    expect(within(coderCard).getByText("v1")).toBeInTheDocument();
  });

  it("discloses own and inherit live bindings in DecisionDialog, sends expected_active, and shows 409/403 inline while refreshing", async () => {
    forceLocale("en");
    const api = new MockTransport();
    vi.spyOn(api, "harnesses").mockResolvedValue([
      { id: "hrn_domain", scope: "domain", agent_id: null, domain: "legal", active: 0, versions: [0, 1] },
      { id: "hrn_unbound", scope: "agent", agent_id: "coder", domain: null, active: 0, versions: [0, 1] },
    ]);
    vi.spyOn(api, "agentHarness").mockImplementation(async (agentId) => {
      if (agentId === "operator") return { mode: "own", harness_id: "hrn_domain" };
      if (agentId === "browser") return { mode: "inherit", harness_id: "hrn_domain" };
      return { mode: "none" };
    });
    const activateSpy = vi
      .spyOn(api, "activateHarness")
      .mockRejectedValueOnce(new ApiError(409, "Active version conflict"))
      .mockRejectedValueOnce(new ApiError(403, "Owner scope required"));
    const listSpy = vi.spyOn(api, "harnesses");

    const { user } = renderIn(<HarnessVersions />, api);

    const domainHeading = await screen.findByRole("heading", { name: /legal/ });
    const domainCard = domainHeading.closest(".hv-card") as HTMLElement;
    await within(domainCard).findByText(/Live: Operatore \(own\), Navigatore \(inherit\)/);

    await user.click(within(domainCard).getByRole("button", { name: "Activate" }));

    const dialog = await screen.findByRole("dialog", { name: "Activate v1 for legal?" });
    expect(
      within(dialog).getByText(/Operatore \(own\): replaces system_prompt with the active version's prompt\.md\./),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText(/Navigatore \(inherit\): appends the domain method to the agent's prompt\./),
    ).toBeInTheDocument();

    const callsBefore = listSpy.mock.calls.length;
    await user.click(within(dialog).getByRole("button", { name: "Activate v1" }));

    expect(activateSpy).toHaveBeenCalledWith("hrn_domain", 1, 0);
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Active version conflict");
    await waitFor(() => expect(listSpy.mock.calls.length).toBeGreaterThan(callsBefore));

    // Confirm again to verify 403 error also renders inline.
    await user.click(within(dialog).getByRole("button", { name: "Activate v1" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Owner scope required");

    // Close and verify unbound harness discloses archive-only impact.
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    const unboundHeading = await screen.findByRole("heading", { name: /Coder/ });
    const unboundCard = unboundHeading.closest(".hv-card") as HTMLElement;
    await user.click(within(unboundCard).getByRole("button", { name: "Activate" }));

    const unboundDialog = await screen.findByRole("dialog", { name: "Activate v1 for Coder?" });
    expect(
      within(unboundDialog).getByText(
        /No live agents are bound to this harness\. Activating updates only the archive pointer/,
      ),
    ).toBeInTheDocument();
  });

  it("isolates pending mutation state per harness ID so sibling harnesses stay interactive", async () => {
    forceLocale("en");
    const api = new MockTransport();
    let resolveSave!: (value: { version: number }) => void;
    vi.spyOn(api, "saveHarnessVersion").mockImplementationOnce(
      () =>
        new Promise<{ version: number }>((resolve) => {
          resolveSave = resolve;
        }),
    );

    const { user } = renderIn(<HarnessVersions />, api);
    const operatorHeading = await screen.findByRole("heading", { name: /Operatore/ });
    const operatorCard = operatorHeading.closest(".hv-card") as HTMLElement;
    const coderHeading = await screen.findByRole("heading", { name: /Coder/ });
    const coderCard = coderHeading.closest(".hv-card") as HTMLElement;

    await user.click(within(operatorCard).getByRole("button", { name: "Save snapshot" }));

    // Operator's mutation buttons are disabled while in flight, but Coder's remain enabled.
    await waitFor(() => expect(within(operatorCard).getByRole("button", { name: "Save snapshot" })).toBeDisabled());
    expect(within(operatorCard).getByRole("button", { name: "Activate" })).toBeDisabled();
    expect(within(coderCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled();

    resolveSave({ version: 2 });
    await waitFor(() => expect(within(operatorCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled());
  });

  it("keeps the parent's other files and replaces only prompt.md in a manual snapshot", async () => {
    forceLocale("en");
    const api = new MockTransport();
    const coder = (await api.agents()).find((agent) => agent.id === "coder");
    const readSpy = vi.spyOn(api, "harnessVersion").mockResolvedValue({
      n: 0,
      files: { "prompt.md": "Old prompt.", "guardrail.md": "Never delete data.", "HARNESS.toml": "id = 1" },
    });
    const saveSpy = vi.spyOn(api, "saveHarnessVersion");

    const { user } = renderIn(<HarnessVersions />, api);
    const coderCard = (await screen.findByRole("heading", { name: /Coder/ })).closest(".hv-card") as HTMLElement;
    await user.click(within(coderCard).getByRole("button", { name: "Save snapshot" }));

    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    expect(readSpy).toHaveBeenCalledWith("hrn_coder", 0);
    const [, files, , parent] = saveSpy.mock.calls[0];
    expect(files).toEqual({ "prompt.md": coder?.system_prompt, "guardrail.md": "Never delete data." });
    expect(parent).toEqual({ harness_id: "hrn_coder", version: 0 });
  });

  it("does not save a snapshot when the parent files cannot be read, and shows the error", async () => {
    forceLocale("en");
    const api = new MockTransport();
    vi.spyOn(api, "harnessVersion").mockRejectedValue(new ApiError(500, "Version unreadable"));
    const saveSpy = vi.spyOn(api, "saveHarnessVersion");

    const { user } = renderIn(<HarnessVersions />, api);
    const coderCard = (await screen.findByRole("heading", { name: /Coder/ })).closest(".hv-card") as HTMLElement;
    await user.click(within(coderCard).getByRole("button", { name: "Save snapshot" }));

    const alert = await within(coderCard).findByRole("alert");
    expect(alert).toHaveTextContent("Version unreadable");
    expect(saveSpy).not.toHaveBeenCalled();
  });

  it("says that a snapshot takes the prompt from the agent's profile, in both languages", async () => {
    for (const [locale, text] of [
      ["en", /uses the prompt from the agent’s profile/],
      ["it", /usa il prompt del profilo dell’agente/],
    ] as const) {
      forceLocale(locale);
      const { unmount } = renderIn(<HarnessVersions />, new MockTransport());
      expect((await screen.findAllByText(text)).length).toBeGreaterThan(0);
      unmount();
    }
  });

  const never = <T,>() => new Promise<T>(() => {});
  const failure = () => Promise.reject(new ApiError(503, "Unavailable"));

  it.each([
    ["the agent list is loading", (api: MockTransport) => vi.spyOn(api, "agents").mockImplementation(never)],
    ["the agent list failed", (api: MockTransport) => vi.spyOn(api, "agents").mockImplementation(failure)],
    ["the bindings are loading", (api: MockTransport) => vi.spyOn(api, "agentHarness").mockImplementation(never)],
    ["the bindings failed", (api: MockTransport) => vi.spyOn(api, "agentHarness").mockImplementation(failure)],
  ])("reports the link as not verified while %s", async (_case, arrange) => {
    forceLocale("en");
    const api = new MockTransport();
    arrange(api);

    const { user } = renderIn(<HarnessVersions />, api);
    const card = (await screen.findByRole("heading", { name: /Operator/i })).closest(".hv-card") as HTMLElement;
    expect(await within(card).findByText("Link not verified")).toBeInTheDocument();
    expect(screen.queryByText("Unbound · archive only")).toBeNull();

    await user.click(within(card).getAllByRole("button", { name: "Inspect" })[1]);
    const drawer = await screen.findByRole("dialog", { name: /Version v1/ });
    expect(within(drawer).getByText(/Link not verified: activating may/)).toBeInTheDocument();
    expect(within(drawer).queryByText(/no live agents are bound/)).toBeNull();

    await user.click(within(drawer).getByRole("button", { name: "Activate v1" }));
    const dialog = await screen.findByRole("dialog", { name: /^Activate v1 for/ });
    expect(within(dialog).getByText(/Link not verified: activating may/)).toBeInTheDocument();
    expect(within(dialog).queryByText(/No live agents are bound/)).toBeNull();
  });

  it("still reports unbound when there are no agents at all", async () => {
    forceLocale("en");
    const api = new MockTransport();
    vi.spyOn(api, "agents").mockResolvedValue([]);

    renderIn(<HarnessVersions />, api);

    expect((await screen.findAllByText("Unbound · archive only")).length).toBeGreaterThan(0);
    expect(screen.queryByText("Link not verified")).toBeNull();
  });

  // Shared with `crates/aiw-server/src/tests_harness_store.rs`, which posts the same body to the real engine.
  it("sends the server the body of the shared contract", async () => {
    forceLocale("en");
    const { calls } = await httpSnapshot(200, { version: 2 });

    expect(calls[0]).toEqual({
      method: "POST",
      url: "http://h/api/harness/HARNESS_ID/versions",
      body: contract.snapshotRequest,
    });
  });

  it.each([
    ["it", /Snapshot non salvato\..*non nomina queste skill.*: riepilogo-qa\. Aggiungi/],
    ["en", /Snapshot not saved\..*does not name these skills.*: riepilogo-qa\. Add/],
  ] as const)("says in %s which skill the server found missing", async (locale, text) => {
    forceLocale(locale);
    const { card } = await httpSnapshot(400, contract.activationRefusal);

    expect(await within(card).findByRole("alert")).toHaveTextContent(text);
  });

  const refuseWith = async (...issues: { code: string; path: string }[]) => {
    const api = new MockTransport();
    const raw = `harness non valido: ${issues.map((issue) => `${issue.code}: ${issue.path}`).join(", ")}`;
    vi.spyOn(api, "saveHarnessVersion").mockRejectedValue(
      new ApiError(400, raw, "harness_invalid", { issues, limit: 6000 }),
    );
    const { card } = await saveCoderSnapshot(api);
    return within(card).findByRole("alert");
  };

  it.each([
    [
      "it",
      /Snapshot non salvato\. Questi file sembrano contenere .*un indirizzo email: prompt\.md\. Toglilo e riprova/,
    ],
    ["en", /Snapshot not saved\. These files seem to contain .*an email address: prompt\.md\. Remove it and try again/],
  ] as const)("says in %s which file holds a secret or personal data", async (locale, text) => {
    forceLocale(locale);
    const alert = await refuseWith({ code: "secret_found", path: "prompt.md" });

    expect(alert).toHaveTextContent(text);
    expect(alert).not.toHaveTextContent(/harness non valido|secret_found/);
  });

  it.each([
    ["it", /Snapshot non salvato\. Altri problemi da correggere nei file: /],
    ["en", /Snapshot not saved\. Other problems to fix in the files: /],
  ] as const)("names in %s the code and file of a problem with no sentence of its own", async (locale, text) => {
    forceLocale(locale);
    const alert = await refuseWith(
      { code: "tools_out_of_scope", path: "agenti/qa/AGENT.md" },
      { code: "hook_not_in_catalog", path: "hooks.json" },
    );

    expect(alert).toHaveTextContent(text);
    expect(alert).toHaveTextContent("tools_out_of_scope (agenti/qa/AGENT.md), hook_not_in_catalog (hooks.json).");
    expect(alert).not.toHaveTextContent("harness non valido");
  });

  it("says each problem once when a skill, a secret and another problem come together", async () => {
    forceLocale("en");
    const alert = await refuseWith(
      { code: "skill_too_long", path: "skills/note/SKILL.md" },
      { code: "secret_found", path: "prompt.md" },
      { code: "activation_missing", path: "skills/note/SKILL.md" },
    );

    expect(alert).toHaveTextContent(/does not name these skills.*: note\. .*email address: prompt\.md\. /);
    expect(alert).toHaveTextContent("skill_too_long (skills/note/SKILL.md).");
    expect(alert).not.toHaveTextContent(/harness non valido|secret_found|activation_missing/);
  });

  it("keeps the engine's text when the refusal lists no problem", async () => {
    forceLocale("en");
    expect(await refuseWith()).toHaveTextContent("harness non valido:");
  });

  it("refuses in the demo an origin the engine does not know", async () => {
    const api = new MockTransport();
    const before = await versionsOf(api, "hrn_coder");

    await expect(
      api.saveHarnessVersion("hrn_coder", { "prompt.md": "ok" }, "manual" as HarnessOrigin),
    ).rejects.toMatchObject({ status: 400, message: 'unknown origin: "manual"' });
    expect(await versionsOf(api, "hrn_coder")).toEqual(before);
  });

  it.each([
    ["it", ["riepilogo-qa"], /Snapshot non salvato\..*: riepilogo-qa\./],
    ["en", ["riepilogo-qa", "note-di-rilascio"], /Snapshot not saved\..*: note-di-rilascio, riepilogo-qa\./],
  ] as const)("saves nothing in %s when the profile prompt does not name %s", async (locale, skills, text) => {
    forceLocale(locale);
    const api = new MockTransport();
    await activateSkills(api, [...skills], "prompt.md");
    const before = await versionsOf(api, "hrn_coder");

    const { card } = await saveCoderSnapshot(api);

    expect(await within(card).findByRole("alert")).toHaveTextContent(text);
    expect(await versionsOf(api, "hrn_coder")).toEqual(before);
  });

  it("saves when a skill is named in guardrail.md rather than in the prompt", async () => {
    forceLocale("en");
    const api = new MockTransport();
    await activateSkills(api, ["riepilogo-qa"], "guardrail.md");
    const before = (await versionsOf(api, "hrn_coder")) ?? [];

    const { card } = await saveCoderSnapshot(api);

    await waitFor(async () => expect(await versionsOf(api, "hrn_coder")).toHaveLength(before.length + 1));
    expect(within(card).queryByRole("alert")).toBeNull();
  });

  it.each([
    ["it", /Snapshot non salvato\..*superano insieme i 6000 caratteri/],
    ["en", /Snapshot not saved\..*together exceed 6000 characters/],
  ] as const)("says in %s that the always-on files are too long", async (locale, text) => {
    forceLocale(locale);
    const api = new MockTransport();
    const coder = (await api.agents()).find((agent) => agent.id === "coder");
    if (!coder) throw new Error("demo agent missing");
    vi.spyOn(api, "agents").mockResolvedValue([{ ...coder, system_prompt: "a".repeat(6001) }]);
    const before = await versionsOf(api, "hrn_coder");

    const { card } = await saveCoderSnapshot(api);

    expect(await within(card).findByRole("alert")).toHaveTextContent(text);
    expect(await versionsOf(api, "hrn_coder")).toEqual(before);
  });

  it("counts characters like the engine, not UTF-16 units", async () => {
    const api = new MockTransport();

    await expect(api.saveHarnessVersion("hrn_coder", { "prompt.md": "😀".repeat(6000) }, "manuale")).resolves.toEqual(
      expect.objectContaining({ version: expect.any(Number) }),
    );
  });

  it("moves focus to the adjacent activate button when activating a version and off body when importing the last agent", async () => {
    const AGENT_A: AgentProfile = {
      id: "agent_a",
      name: "Agente Alfa",
      description: "Alfa",
      inference_profile: "default",
      system_prompt: "",
      tools: [],
      mode: "ask",
      sandbox: "workspace-write",
      max_turns: 8,
    };
    const AGENT_B: AgentProfile = {
      id: "agent_b",
      name: "Agente Beta",
      description: "Beta",
      inference_profile: "default",
      system_prompt: "",
      tools: [],
      mode: "ask",
      sandbox: "workspace-write",
      max_turns: 8,
    };
    const api = new MockTransport();
    let harnesses: HarnessSummary[] = [
      {
        id: "h_a",
        scope: "agent",
        agent_id: "agent_a",
        domain: null,
        active: 1,
        versions: [1, 2, 3],
      },
    ];
    api.agents = async () => [AGENT_A, AGENT_B];
    api.agentHarness = async () => ({ mode: "none", harness_id: null, domain: null });
    api.harnesses = async () => harnesses.map((h) => ({ ...h, versions: [...h.versions] }));
    api.activateHarness = async (id, version) => {
      harnesses = harnesses.map((h) => (h.id === id ? { ...h, active: version } : h));
      return harnesses.find((h) => h.id === id) ?? harnesses[0];
    };
    api.importHarness = async (agentId) => {
      const created: HarnessSummary = {
        id: `h_${agentId}`,
        scope: "agent",
        agent_id: agentId,
        domain: null,
        active: 1,
        versions: [1],
      };
      harnesses = [...harnesses, created];
      return created;
    };

    const { user } = renderIn(<HarnessVersions />, api);

    // Click Activate on v2, confirm in DecisionDialog -> focus stays in the activate buttons (not document.body)
    const v2Row = (await screen.findByText(/v2/)).closest("li") as HTMLElement;
    const activateV2 = within(v2Row).getByRole("button", { name: /^Attiva$/i });
    activateV2.focus();
    await user.keyboard("{Enter}");

    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: /Attiva.*2/i }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => {
      const v1Row = screen.getByText(/^v1$/).closest("li") as HTMLElement;
      expect(document.activeElement).toBe(within(v1Row).getByRole("button", { name: /^Attiva$/i }));
    });

    // Import the last available agent -> import block unmounts and focus moves off document.body
    const importBtn = screen.getByRole("button", { name: /Importa/i });
    importBtn.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("button", { name: /Importa/i })).toBeNull());
    expect(document.activeElement).not.toBe(document.body);
  });
});
