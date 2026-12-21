import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useApi } from "../../../shared/api/context";
import { t } from "../../../shared/i18n";
import { Button } from "../../../shared/ui";
import { useAgents } from "../../agents/api";

const harnessesKey = ["harnesses"] as const;

export function HarnessVersions() {
  const api = useApi();
  const client = useQueryClient();
  const list = useQuery({ queryKey: harnessesKey, queryFn: () => api.harnesses(), retry: false });
  const agents = useAgents();
  const [agentId, setAgentId] = useState("");
  const refresh = () => client.invalidateQueries({ queryKey: harnessesKey });
  const save = useMutation({
    mutationFn: (command: { agentId: string } | { id: string; version: number; active: number | null }) =>
      "agentId" in command
        ? api.importHarness(command.agentId)
        : api.activateHarness(command.id, command.version, command.active),
    onSettled: refresh,
    meta: { handled: true },
  });

  if (list.isError) return <p role="alert">{t("settings.h_archive_error")}</p>;
  const possible = (agents.data ?? []).filter((agent) => !list.data?.some((harness) => harness.agent_id === agent.id));
  const selected = possible.some((agent) => agent.id === agentId) ? agentId : (possible[0]?.id ?? "");

  const isImporting = save.isPending && save.variables != null && "agentId" in save.variables;
  const activeTarget = save.isPending && save.variables != null && "id" in save.variables ? save.variables : null;

  return (
    <div>
      <p className="set-hint">{t("settings.h_archive_hint")}</p>
      {list.data?.length === 0 && <p>{t("settings.h_none")}</p>}
      {save.isError && <p role="alert">{t("settings.h_archive_error")}</p>}
      {list.data?.map((harness) => (
        <fieldset key={harness.id}>
          <legend>
            {agents.data?.find((agent) => agent.id === harness.agent_id)?.name ??
              harness.domain ??
              harness.agent_id ??
              harness.id}
          </legend>
          <p role="status">
            {harness.active === null ? t("settings.h_no_active") : t("settings.h_active", { version: harness.active })}
          </p>
          <div className="set-bg-actions">
            {harness.versions
              .filter((version) => version !== harness.active)
              .map((version) => {
                const isActivating = activeTarget?.id === harness.id && activeTarget.version === version;
                return (
                  <Button
                    key={version}
                    pending={isActivating}
                    aria-disabled={save.isPending ? true : undefined}
                    onClick={() => {
                      if (!save.isPending) save.mutate({ id: harness.id, version, active: harness.active });
                    }}
                  >
                    {t("settings.h_activate", { version })}
                  </Button>
                );
              })}
          </div>
        </fieldset>
      ))}
      {list.isSuccess && selected && (
        <div className="set-bg-actions">
          <label>
            {t("settings.h_agent")}{" "}
            <select
              value={selected}
              aria-disabled={save.isPending || undefined}
              onChange={(event) => {
                if (!save.isPending) setAgentId(event.target.value);
              }}
            >
              {possible.map((agent) => (
                <option key={agent.id} value={agent.id}>
                  {agent.name}
                </option>
              ))}
            </select>
          </label>
          <Button
            pending={isImporting}
            aria-disabled={save.isPending ? true : undefined}
            onClick={() => {
              if (!save.isPending) save.mutate({ agentId: selected });
            }}
          >
            {t("settings.h_import")}
          </Button>
        </div>
      )}
    </div>
  );
}
