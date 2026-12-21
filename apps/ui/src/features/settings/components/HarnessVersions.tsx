import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useApi } from "../../../shared/api/context";
import { t } from "../../../shared/i18n";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { Button, LiveAlert, LiveStatus } from "../../../shared/ui";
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

  const errorText = list.isError || save.isError ? t("settings.h_archive_error") : "";
  const errorAnnouncement = useLiveAnnouncement(errorText, { delay: 0 });
  const activeSummary = (list.data ?? [])
    .map((harness) => {
      const label =
        agents.data?.find((agent) => agent.id === harness.agent_id)?.name ??
        harness.domain ??
        harness.agent_id ??
        harness.id;
      const versionText =
        harness.active === null ? t("settings.h_no_active") : t("settings.h_active", { version: harness.active });
      return `${label}: ${versionText}`;
    })
    .join(". ");
  const activeAnnouncement = useLiveAnnouncement(activeSummary, { delay: 0, enabled: list.isSuccess });

  const possible = (agents.data ?? []).filter((agent) => !list.data?.some((harness) => harness.agent_id === agent.id));
  const selected = possible.some((agent) => agent.id === agentId) ? agentId : (possible[0]?.id ?? "");

  return (
    <div>
      <LiveAlert message={errorAnnouncement.message} />
      <LiveStatus message={activeAnnouncement.message} />
      {list.isError ? (
        <p>{t("settings.h_archive_error")}</p>
      ) : (
        <>
          <p className="set-hint">{t("settings.h_archive_hint")}</p>
          {list.data?.length === 0 && <p>{t("settings.h_none")}</p>}
          {save.isError && <p>{t("settings.h_archive_error")}</p>}
          {list.data?.map((harness) => (
            <fieldset key={harness.id} disabled={save.isPending}>
              <legend>
                {agents.data?.find((agent) => agent.id === harness.agent_id)?.name ??
                  harness.domain ??
                  harness.agent_id ??
                  harness.id}
              </legend>
              <p>
                {harness.active === null
                  ? t("settings.h_no_active")
                  : t("settings.h_active", { version: harness.active })}
              </p>
              <div className="set-bg-actions">
                {harness.versions
                  .filter((version) => version !== harness.active)
                  .map((version) => (
                    <Button
                      key={version}
                      onClick={() => save.mutate({ id: harness.id, version, active: harness.active })}
                    >
                      {t("settings.h_activate", { version })}
                    </Button>
                  ))}
              </div>
            </fieldset>
          ))}
          {list.isSuccess && selected && (
            <div className="set-bg-actions">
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
              <Button disabled={save.isPending} onClick={() => save.mutate({ agentId: selected })}>
                {t("settings.h_import")}
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
