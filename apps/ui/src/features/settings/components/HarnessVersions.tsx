import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";
import { useApi } from "../../../shared/api/context";
import type { HarnessSummary } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { useDismissFocus } from "../../../shared/lib/useDismissFocus";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";
import { Button } from "../../../shared/ui";
import { useAgents } from "../../agents/api";

const harnessesKey = ["harnesses"] as const;

function HarnessFieldset({
  harness,
  label,
  disabled,
  onActivate,
}: {
  harness: HarnessSummary;
  label: string;
  disabled: boolean;
  onActivate: (version: number) => void;
}) {
  const inactiveVersions = harness.versions.filter((version) => version !== harness.active);
  const { listRef, fallbackRef, markRemoved } = useListRemovalFocus<HTMLDivElement, HTMLParagraphElement>(
    inactiveVersions.length,
    {
      selector: "[data-harness-activate]",
      changeKey: harness.active,
    },
  );

  return (
    <fieldset disabled={disabled}>
      <legend>{label}</legend>
      <p ref={fallbackRef} tabIndex={-1} role="status">
        {harness.active === null ? t("settings.h_no_active") : t("settings.h_active", { version: harness.active })}
      </p>
      <div ref={listRef} className="set-bg-actions">
        {inactiveVersions.map((version, idx) => (
          <Button
            key={version}
            data-harness-activate=""
            onClick={() => {
              markRemoved(idx);
              onActivate(version);
            }}
          >
            {t("settings.h_activate", { version })}
          </Button>
        ))}
      </div>
    </fieldset>
  );
}

export function HarnessVersions() {
  const api = useApi();
  const client = useQueryClient();
  const list = useQuery({ queryKey: harnessesKey, queryFn: () => api.harnesses(), retry: false });
  const agents = useAgents();
  const [agentId, setAgentId] = useState("");
  const rootRef = useRef<HTMLDivElement>(null);
  const refresh = () => client.invalidateQueries({ queryKey: harnessesKey });
  const save = useMutation({
    mutationFn: (command: { agentId: string } | { id: string; version: number; active: number | null }) =>
      "agentId" in command
        ? api.importHarness(command.agentId)
        : api.activateHarness(command.id, command.version, command.active),
    onSettled: refresh,
    meta: { handled: true },
  });

  const possible = (agents.data ?? []).filter((agent) => !list.data?.some((harness) => harness.agent_id === agent.id));
  const selected = possible.some((agent) => agent.id === agentId) ? agentId : (possible[0]?.id ?? "");
  const showImport = list.isSuccess && Boolean(selected);

  const focusAfterImport = useCallback(() => {
    const root = rootRef.current;
    if (!root) return;
    const target = root.querySelector<HTMLElement>("[data-harness-activate], [role='status'][tabindex='-1']");
    if (target) {
      target.focus({ preventScroll: true });
      return;
    }
    root.focus({ preventScroll: true });
  }, []);

  const { regionRef: importRef, markDismissed: markImportDismissed } = useDismissFocus<HTMLDivElement>({
    active: showImport,
    onFallback: focusAfterImport,
  });

  if (list.isError) return <p role="alert">{t("settings.h_archive_error")}</p>;

  return (
    <div ref={rootRef} tabIndex={-1}>
      <p className="set-hint">{t("settings.h_archive_hint")}</p>
      {list.data?.length === 0 && <p>{t("settings.h_none")}</p>}
      {save.isError && <p role="alert">{t("settings.h_archive_error")}</p>}
      {list.data?.map((harness) => (
        <HarnessFieldset
          key={harness.id}
          harness={harness}
          label={
            agents.data?.find((agent) => agent.id === harness.agent_id)?.name ??
            harness.domain ??
            harness.agent_id ??
            harness.id
          }
          disabled={save.isPending}
          onActivate={(version) => save.mutate({ id: harness.id, version, active: harness.active })}
        />
      ))}
      {showImport && (
        <div ref={importRef} className="set-bg-actions">
          <label>
            {t("settings.h_agent")}{" "}
            <select value={selected} onChange={(event) => setAgentId(event.target.value)} disabled={save.isPending}>
              {possible.map((agent) => (
                <option key={agent.id} value={agent.id}>
                  {agent.name}
                </option>
              ))}
            </select>
          </label>
          <Button
            disabled={save.isPending}
            onClick={() => {
              if (possible.length === 1) markImportDismissed();
              save.mutate({ agentId: selected });
            }}
          >
            {t("settings.h_import")}
          </Button>
        </div>
      )}
    </div>
  );
}
