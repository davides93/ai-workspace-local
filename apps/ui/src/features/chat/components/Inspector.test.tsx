import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, InferenceProfile, RunState, Session, SessionPatchInput } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import * as toastMod from "../../../shared/lib/toast";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { usePatchSession } from "../api";
import { InspectorBody } from "./Inspector";

const SESSION: Session = {
  id: "ses_1",
  agent_id: "operator",
  title: "Inspector test",
  created_at: "2026-12-14T10:00:00.000Z",
  updated_at: "2026-12-14T12:00:00.000Z",
  inference_overrides: { temperature: 0.4 },
};

const PROFILES: InferenceProfile[] = [
  {
    id: "local",
    name: "Local model",
    runtime_id: "llama",
    model: "qwen3-8b",
    params: { temperature: 0.7, context: 32768 },
  },
  {
    id: "fast",
    name: "Fast model",
    runtime_id: "llama",
    model: "qwen3-4b",
    params: { temperature: 0.5, context: 16384 },
  },
];

const AGENT: AgentProfile = {
  id: "operator",
  name: "Operator",
  description: "General assistant",
  inference_profile: "local",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 8,
};

const RUN_STATE: RunState = {
  todos: [],
  shared: {},
};

function PatchErrorHarness() {
  const patchSession = usePatchSession();
  return (
    <InspectorBody
      runState={RUN_STATE}
      agent={AGENT}
      profile={PROFILES[0]}
      profiles={PROFILES}
      session={SESSION}
      pending={[]}
      running={false}
      compactAt={0.8}
      onPatchSession={(patch) => patchSession.mutateAsync({ id: SESSION.id, patch })}
      onRespond={vi.fn()}
    />
  );
}

afterEach(() => {
  setLanguageSetting("it");
  vi.restoreAllMocks();
});

describe("InspectorBody session controls feedback", () => {
  it("shows saving state, disables controls during in-flight requests, and displays Saved confirmation for profile, mode, and reset", async () => {
    setLanguageSetting("en");
    let resolvePatch!: () => void;
    const onPatchSession = vi.fn(
      (_patch: SessionPatchInput) =>
        new Promise<void>((resolve) => {
          resolvePatch = resolve;
        }),
    );

    const { user } = renderIn(
      <InspectorBody
        runState={RUN_STATE}
        agent={AGENT}
        profile={PROFILES[0]}
        profiles={PROFILES}
        session={SESSION}
        pending={[]}
        running={false}
        compactAt={0.8}
        onPatchSession={onPatchSession}
        onRespond={vi.fn()}
      />,
      new MockTransport(),
    );

    // 1. Model profile change
    const modelSelect = screen.getByRole("combobox", { name: t("chat.profilo_modello") });
    await user.selectOptions(modelSelect, "fast");
    expect(modelSelect).toBeDisabled();
    expect(screen.getByTestId("inspector-save-status")).toHaveTextContent(t("chat.salvataggio_in_corso"));

    resolvePatch();
    await waitFor(() => expect(modelSelect).toBeEnabled());
    expect(screen.getByTestId("inspector-save-status")).toHaveTextContent(t("chat.salvato"));

    // 2. Approval mode change
    const modeSelect = screen.getByRole("combobox", { name: t("chat.approvazione") });
    await user.selectOptions(modeSelect, "auto");
    expect(modeSelect).toBeDisabled();
    expect(screen.getByTestId("inspector-save-status")).toHaveTextContent(t("chat.salvataggio_in_corso"));

    resolvePatch();
    await waitFor(() => expect(modeSelect).toBeEnabled());
    expect(screen.getByTestId("inspector-save-status")).toHaveTextContent(t("chat.salvato"));

    // 3. Reset to defaults
    const resetBtn = screen.getByRole("button", { name: t("chat.ripristina_predefiniti") });
    await user.click(resetBtn);
    expect(resetBtn).toBeDisabled();
    expect(screen.getByTestId("inspector-save-status")).toHaveTextContent(t("chat.salvataggio_in_corso"));

    resolvePatch();
    await waitFor(() => expect(resetBtn).toBeEnabled());
    expect(screen.getByTestId("inspector-save-status")).toHaveTextContent(t("chat.salvato"));
  });

  it("renders a single inline error alert and zero global toasts when usePatchSession rejects", async () => {
    setLanguageSetting("en");
    const toastSpy = vi.spyOn(toastMod, "toast");
    const api = new MockTransport();
    api.patchSession = vi.fn(() => Promise.reject(new Error("Patch failed on server")));

    const { user } = renderIn(<PatchErrorHarness />, api);

    const modeSelect = screen.getByRole("combobox", { name: t("chat.approvazione") });
    await user.selectOptions(modeSelect, "auto");

    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent("Patch failed on server");
    expect(alerts[0].id).toBeTruthy();
    expect(modeSelect).toHaveAttribute("aria-invalid", "true");
    expect(modeSelect).toHaveAttribute("aria-describedby", alerts[0].id);
    expect(toastSpy).not.toHaveBeenCalled();
  });
});
