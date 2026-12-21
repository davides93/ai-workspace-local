import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useApi } from "../../../shared/api/context";
import type { AgentHarnessBinding, AgentProfile, HarnessSummary } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { toast } from "../../../shared/lib/toast";
import {
  Button,
  CodeBlock,
  DecisionDialog,
  Drawer,
  EmptyState,
  ErrorState,
  Field,
  Icon,
  Panel,
  Pill,
  QueryState,
  Select,
  SkeletonLines,
} from "../../../shared/ui";
import { useAgents } from "../../agents/api";

const harnessesKey = ["harnesses"] as const;

interface BoundAgent {
  agentId: string;
  agentName: string;
  mode: "own" | "inherit";
}

interface VersionTarget {
  harness: HarnessSummary;
  version: number;
}

function langFromPath(path: string): string | undefined {
  const lower = path.toLowerCase();
  if (lower.endsWith(".md")) return "markdown";
  if (lower.endsWith(".toml")) return "toml";
  if (lower.endsWith(".json")) return "json";
  if (lower.endsWith(".yaml") || lower.endsWith(".yml")) return "yaml";
  if (lower.endsWith(".ts") || lower.endsWith(".tsx")) return "typescript";
  if (lower.endsWith(".js") || lower.endsWith(".jsx")) return "javascript";
  if (lower.endsWith(".sh")) return "bash";
  return undefined;
}

function harnessDisplayName(harness: HarnessSummary, agents: AgentProfile[] | undefined): string {
  return (
    agents?.find((agent) => agent.id === harness.agent_id)?.name ?? harness.domain ?? harness.agent_id ?? harness.id
  );
}

function formatBoundAgents(bound: BoundAgent[]): string {
  return bound.map((entry) => `${entry.agentName} (${entry.mode})`).join(", ");
}

function VersionInspectorDrawer({
  target,
  name,
  bound,
  busy,
  onClose,
  onActivate,
}: {
  target: VersionTarget;
  name: string;
  bound: BoundAgent[];
  busy: boolean;
  onClose: () => void;
  onActivate: () => void;
}) {
  const api = useApi();
  const { harness, version } = target;
  const filesQuery = useQuery({
    queryKey: ["harness-version", harness.id, version] as const,
    queryFn: () => api.harnessVersion(harness.id, version),
    retry: false,
  });

  const isActive = harness.active === version;
  const impactText =
    bound.length > 0
      ? t("settings.h_drawer_impact_live", { agents: formatBoundAgents(bound), version })
      : t("settings.h_drawer_impact_unbound");

  return (
    <Drawer
      title={t("settings.h_drawer_title", { name, version })}
      subtitle={isActive ? t("settings.h_active", { version }) : undefined}
      onClose={onClose}
      footer={
        <div className="hv-drawer-foot">
          <p className="hv-drawer-impact">{impactText}</p>
          <div className="hv-drawer-actions">
            <Button onClick={onClose}>{t("ui.annulla")}</Button>
            {!isActive && (
              <Button variant="primary" disabled={busy} onClick={onActivate}>
                {t("settings.h_activate", { version })}
              </Button>
            )}
          </div>
        </div>
      }
    >
      <QueryState
        query={filesQuery}
        skeleton={<SkeletonLines lines={5} />}
        isEmpty={(data) => Object.keys(data.files).length === 0}
        empty={<EmptyState icon="file" title={t("settings.h_no_files")} />}
      >
        {(data) => (
          <div className="hv-files">
            {Object.entries(data.files).map(([path, content]) => (
              <CodeBlock key={path} title={path} code={content} lang={langFromPath(path)} />
            ))}
          </div>
        )}
      </QueryState>
    </Drawer>
  );
}

export function HarnessVersions() {
  const api = useApi();
  const client = useQueryClient();
  const list = useQuery({ queryKey: harnessesKey, queryFn: () => api.harnesses(), retry: false });
  const agents = useAgents();

  const agentList = agents.data ?? [];
  const agentIdsKey = agentList.map((a) => a.id).join(",");
  const bindingsQuery = useQuery({
    queryKey: ["agent-harnesses", agentIdsKey] as const,
    enabled: agentList.length > 0,
    retry: false,
    queryFn: async (): Promise<Record<string, AgentHarnessBinding>> => {
      const entries = await Promise.all(
        agentList.map(async (agent): Promise<[string, AgentHarnessBinding]> => {
          if (agent.harness !== undefined) return [agent.id, agent.harness];
          try {
            const binding = await api.agentHarness(agent.id);
            return [agent.id, binding];
          } catch {
            return [agent.id, { mode: "none" }];
          }
        }),
      );
      return Object.fromEntries(entries);
    },
  });

  const bindingsByHarness = useMemo(() => {
    const map = new Map<string, BoundAgent[]>();
    for (const agent of agentList) {
      const binding = bindingsQuery.data?.[agent.id] ?? agent.harness;
      if (!binding || binding.mode === "none" || !binding.harness_id) continue;
      const current = map.get(binding.harness_id) ?? [];
      current.push({ agentId: agent.id, agentName: agent.name, mode: binding.mode });
      map.set(binding.harness_id, current);
    }
    return map;
  }, [agentList, bindingsQuery.data]);

  const [agentId, setAgentId] = useState("");
  const [pendingIds, setPendingIds] = useState<Set<string>>(() => new Set());
  const [importing, setImporting] = useState(false);
  const [cardErrors, setCardErrors] = useState<Record<string, unknown>>({});
  const [importError, setImportError] = useState<unknown>(null);
  const [inspected, setInspected] = useState<VersionTarget | null>(null);
  const [confirmActivate, setConfirmActivate] = useState<VersionTarget | null>(null);
  const [activateError, setActivateError] = useState<unknown>(null);

  const refresh = () => client.invalidateQueries({ queryKey: harnessesKey });

  const setHarnessPending = (id: string, busy: boolean) => {
    setPendingIds((prev) => {
      const next = new Set(prev);
      if (busy) next.add(id);
      else next.delete(id);
      return next;
    });
  };

  const handleSaveSnapshot = async (harness: HarnessSummary) => {
    const agent = agentList.find((item) => item.id === harness.agent_id);
    if (!agent) return;
    setHarnessPending(harness.id, true);
    setCardErrors((prev) => {
      const next = { ...prev };
      delete next[harness.id];
      return next;
    });
    try {
      const parent = harness.active !== null ? { harness_id: harness.id, version: harness.active } : undefined;
      const result = await api.saveHarnessVersion(harness.id, { "prompt.md": agent.system_prompt }, "manual", parent);
      toast(t("settings.h_snapshot_saved", { version: result.version }));
      await refresh();
    } catch (err) {
      setCardErrors((prev) => ({ ...prev, [harness.id]: err }));
    } finally {
      setHarnessPending(harness.id, false);
    }
  };

  const handleConfirmActivate = async () => {
    if (!confirmActivate) return;
    const { harness, version } = confirmActivate;
    setHarnessPending(harness.id, true);
    setActivateError(null);
    try {
      await api.activateHarness(harness.id, version, harness.active);
      setConfirmActivate(null);
      setInspected(null);
      await refresh();
    } catch (err) {
      setActivateError(err);
      void refresh();
    } finally {
      setHarnessPending(harness.id, false);
    }
  };

  const handleImport = async () => {
    if (!selected) return;
    setImporting(true);
    setImportError(null);
    try {
      await api.importHarness(selected);
      await refresh();
    } catch (err) {
      setImportError(err);
    } finally {
      setImporting(false);
    }
  };

  const possible = agentList.filter((agent) => !list.data?.some((harness) => harness.agent_id === agent.id));
  const selected = possible.some((agent) => agent.id === agentId) ? agentId : (possible[0]?.id ?? "");

  const inspectedLiveHarness = inspected
    ? (list.data?.find((item) => item.id === inspected.harness.id) ?? inspected.harness)
    : null;
  const confirmBound = confirmActivate ? (bindingsByHarness.get(confirmActivate.harness.id) ?? []) : [];

  return (
    <div className="hv-root">
      <p className="set-note">
        <Icon name="info" size={16} />
        <span>{t("settings.h_archive_hint")}</span>
      </p>

      <QueryState query={list} skeleton={<SkeletonLines lines={4} />}>
        {(harnesses) => (
          <>
            {harnesses.length === 0 ? (
              <EmptyState icon="archive" title={t("settings.h_none")} description={t("settings.h_empty_desc")} />
            ) : (
              <div className="hv-cards">
                {harnesses.map((harness) => {
                  const name = harnessDisplayName(harness, agents.data);
                  const bound = bindingsByHarness.get(harness.id) ?? [];
                  const isPending = pendingIds.has(harness.id);
                  const canSaveSnapshot = Boolean(agentList.find((item) => item.id === harness.agent_id));
                  const snapshotLabel =
                    harness.versions.length === 1
                      ? t("settings.h_snapshots_one")
                      : t("settings.h_snapshots_many", { count: harness.versions.length });
                  const cardError = cardErrors[harness.id];

                  return (
                    <Panel
                      key={harness.id}
                      className="hv-card"
                      headingLevel={3}
                      title={
                        <div className="hv-card-title">
                          <span>{name}</span>
                          <Pill tone="neutral">
                            {harness.scope === "domain" ? t("settings.h_scope_domain") : t("settings.h_scope_agent")}
                          </Pill>
                          <Pill tone={harness.active !== null ? "ok" : "neutral"}>
                            {harness.active === null
                              ? t("settings.h_no_active")
                              : t("settings.h_active", { version: harness.active })}
                          </Pill>
                          <span className="hv-snap-count">{snapshotLabel}</span>
                          <Pill tone={bound.length > 0 ? "warn" : "neutral"}>
                            {bound.length > 0
                              ? t("settings.h_live_bound", { agents: formatBoundAgents(bound) })
                              : t("settings.h_unbound")}
                          </Pill>
                        </div>
                      }
                      actions={
                        <Button
                          size="sm"
                          disabled={isPending || !canSaveSnapshot}
                          onClick={() => void handleSaveSnapshot(harness)}
                        >
                          {t("settings.h_save_snapshot")}
                        </Button>
                      }
                    >
                      {cardError !== undefined && cardError !== null && (
                        <ErrorState
                          error={cardError}
                          onRetry={() => void handleSaveSnapshot(harness)}
                          retrying={isPending}
                        />
                      )}
                      <ul className="hv-versions">
                        {harness.versions.map((version) => {
                          const isActive = version === harness.active;
                          return (
                            <li key={version} className={isActive ? "hv-ver is-active" : "hv-ver"}>
                              <span className="hv-ver-name mono">
                                {isActive
                                  ? t("settings.h_version_active", { version })
                                  : t("settings.h_version_label", { version })}
                              </span>
                              <div className="hv-ver-actions">
                                <Button size="sm" onClick={() => setInspected({ harness, version })}>
                                  {t("settings.h_inspect")}
                                </Button>
                                {!isActive && (
                                  <Button
                                    size="sm"
                                    variant="primary"
                                    disabled={isPending}
                                    onClick={() => {
                                      setActivateError(null);
                                      setConfirmActivate({ harness, version });
                                    }}
                                  >
                                    {t("settings.h_activate_short")}
                                  </Button>
                                )}
                              </div>
                            </li>
                          );
                        })}
                      </ul>
                    </Panel>
                  );
                })}
              </div>
            )}

            {selected && (
              <div className="hv-import">
                {importError !== undefined && importError !== null && (
                  <ErrorState error={importError} onRetry={() => void handleImport()} retrying={importing} />
                )}
                <div className="hv-import-row">
                  <Field label={t("settings.h_agent")}>
                    <Select value={selected} onChange={(event) => setAgentId(event.target.value)} disabled={importing}>
                      {possible.map((agent) => (
                        <option key={agent.id} value={agent.id}>
                          {agent.name}
                        </option>
                      ))}
                    </Select>
                  </Field>
                  <Button icon="file" disabled={importing} onClick={() => void handleImport()}>
                    {t("settings.h_import")}
                  </Button>
                </div>
              </div>
            )}
          </>
        )}
      </QueryState>

      {inspected && inspectedLiveHarness && (
        <VersionInspectorDrawer
          target={{ harness: inspectedLiveHarness, version: inspected.version }}
          name={harnessDisplayName(inspectedLiveHarness, agents.data)}
          bound={bindingsByHarness.get(inspectedLiveHarness.id) ?? []}
          busy={pendingIds.has(inspectedLiveHarness.id)}
          onClose={() => setInspected(null)}
          onActivate={() => {
            setActivateError(null);
            setConfirmActivate({ harness: inspectedLiveHarness, version: inspected.version });
          }}
        />
      )}

      {confirmActivate && (
        <DecisionDialog
          title={t("settings.h_confirm_title", {
            version: confirmActivate.version,
            name: harnessDisplayName(confirmActivate.harness, agents.data),
          })}
          confirmLabel={t("settings.h_activate", { version: confirmActivate.version })}
          tone={confirmBound.length > 0 ? "danger" : "primary"}
          pending={pendingIds.has(confirmActivate.harness.id)}
          error={activateError}
          onConfirm={() => void handleConfirmActivate()}
          onCancel={() => {
            setConfirmActivate(null);
            setActivateError(null);
          }}
        >
          {confirmBound.length > 0 ? (
            <div className="hv-confirm-body">
              <p>{t("settings.h_confirm_live_intro")}</p>
              <ul className="hv-confirm-list">
                {confirmBound.map((entry) => (
                  <li key={`${entry.agentId}-${entry.mode}`}>
                    {entry.mode === "own"
                      ? t("settings.h_confirm_mode_own", { agent: entry.agentName })
                      : t("settings.h_confirm_mode_inherit", { agent: entry.agentName })}
                  </li>
                ))}
              </ul>
            </div>
          ) : (
            <p>{t("settings.h_confirm_unbound")}</p>
          )}
        </DecisionDialog>
      )}
    </div>
  );
}
