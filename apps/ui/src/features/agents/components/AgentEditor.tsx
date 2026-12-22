import { useMemo, useState } from "react";
import { Link } from "../../../app/router";
import { useUiMode } from "../../../app/useUiMode";
import type { AgentProfile } from "../../../shared/api/types";
import { t as tr, tNode as trNode } from "../../../shared/i18n";
import { setSelectedAgent } from "../../../shared/lib/selectedAgent";
import { useDraft } from "../../../shared/lib/useDraft";
import { useMediaQuery } from "../../../shared/lib/useMediaQuery";
import { useUnsavedGuard } from "../../../shared/lib/useUnsavedGuard";
import {
  BackLink,
  Button,
  DecisionDialog,
  EmptyState,
  FormSection,
  FormSections,
  Icon,
  Panel,
  Pill,
  QueryState,
  SaveBar,
  Skeleton,
  UnsavedChangesDialog,
} from "../../../shared/ui";
import { useCreateSession } from "../../chat/api";
import { useAgents, useAgentTools, useDeleteAgent, useProfiles, useRuntimeList, useSaveAgent } from "../api";
import {
  blankAgent,
  duplicateAgent,
  hasErrors,
  idForNew,
  isBuiltinAgent,
  NEW_AGENT,
  normalizeAgent,
  validateAgent,
} from "../model/agents";
import { buildCatalog } from "../model/tools";
import { BudgetSection } from "./BudgetSection";
import { IdentitySection } from "./IdentitySection";
import { KnowledgeSection } from "./KnowledgeSection";
import { ModelSection } from "./ModelSection";
import { OutputSection } from "./OutputSection";
import { RolesSection } from "./RolesSection";
import { RoutingSection } from "./RoutingSection";
import { SecuritySection } from "./SecuritySection";
import { ToolPicker } from "./ToolPicker";
/** The detail of `#/agents/:agentId`: a form in sections (identity, model, tools, response, security). */
export function AgentEditor({ agentId, from }: { agentId: string; from?: string }) {
  const agents = useAgents();
  const profiles = useProfiles();
  const tools = useAgentTools();
  const runtimes = useRuntimeList();
  const save = useSaveAgent();
  const createSession = useCreateSession();
  const [uiMode] = useUiMode();
  const del = useDeleteAgent();
  const isPhone = useMediaQuery("(max-width: 700px)");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const isNew = agentId === NEW_AGENT;
  const list = useMemo(() => agents.data ?? [], [agents.data]);
  const defaultProfile = profiles.data?.[0]?.id ?? "";

  // What the form starts from: the saved agent, a copy of another one, or a blank agent.
  const saved = useMemo<AgentProfile | undefined>(() => {
    if (!agents.data) return undefined;
    if (!isNew) return list.find((a) => a.id === agentId);
    const source = from ? list.find((a) => a.id === from) : undefined;
    return source ? duplicateAgent(source, list) : blankAgent(defaultProfile);
  }, [agents.data, list, agentId, isNew, from, defaultProfile]);

  const { draft, setDraft, dirty, reset } = useDraft<AgentProfile, AgentProfile>({
    saved,
    fromSaved: (a) => structuredClone(a),
    toSaved: (a) => a,
    normalize: normalizeAgent,
    scope: `${agentId}|${from ?? ""}`,
  });
  // The response-schema text can be invalid JSON, which the draft never holds: its error blocks saving, and a
  // discard remounts the field so that it shows the saved schema again.
  const [schemaError, setSchemaError] = useState<string | null>(null);
  const [schemaKey, setSchemaKey] = useState(0);
  const discard = () => {
    reset();
    setSchemaError(null);
    setSchemaKey((k) => k + 1);
  };
  const guard = useUnsavedGuard(dirty, { onDiscard: discard });
  const catalog = useMemo(() => buildCatalog(tools.data ?? []), [tools.data]);
  const issues = useMemo(
    () =>
      draft
        ? validateAgent(draft, {
            profileIds: (profiles.data ?? []).map((p) => p.id),
            profilesLoaded: !!profiles.data,
            otherNames: list.filter((a) => a.id !== draft.id).map((a) => a.name),
            knownTools: tools.data ? catalog.map((t) => t.name) : undefined,
          })
        : [],
    [draft, profiles.data, list, tools.data, catalog],
  );

  // A blank new form does not complain about what the user has not had the time to fill in.
  const shown = isNew && !dirty ? [] : issues;

  const submit = async (): Promise<boolean> => {
    if (!draft || hasErrors(issues) || schemaError) return false;
    try {
      const out = await save.mutateAsync(normalizeAgent(isNew ? { ...draft, id: idForNew(draft.name, list) } : draft));
      if (isNew) guard.go(`/agents/${encodeURIComponent(out.id)}`);
      return true;
    } catch {
      return false; // the central error toast already told why
    }
  };
  const remove = () =>
    del.mutate(agentId, {
      onSuccess: () => {
        setConfirmDelete(false);
        guard.go("/agents", { replace: true });
      },
    });

  const startChat = () => {
    createSession.mutate(
      { agent_id: agentId, isolation: "none" },
      {
        onSuccess: (s) => {
          setSelectedAgent(agentId);
          guard.go(`/chat/${encodeURIComponent(s.id)}`);
        },
      },
    );
  };

  if (agents.isPending)
    return (
      <Panel>
        <Skeleton height={220} />
      </Panel>
    );
  if (agents.isError && !agents.data) return <QueryState query={agents}>{() => null}</QueryState>;
  if (!draft || !saved) {
    return (
      <Panel>
        <EmptyState
          icon="agent"
          headingLevel={isPhone ? 1 : 3}
          title={tr("agents.agente_non_trovato")}
          description={tr("agents.questo_agente_non_esiste_piu")}
          action={
            <Link to="/agents" className="btn">
              {tr("agents.torna_agli_agenti")}
            </Link>
          }
        />
      </Panel>
    );
  }

  const builtin = !isNew && isBuiltinAgent(agentId);
  const change = (patch: Partial<AgentProfile>) => setDraft((d) => ({ ...d, ...patch }));
  return (
    <div className="stack stack-lg">
      <Panel
        headingLevel={isPhone ? 1 : 2}
        backAction={
          <BackLink
            to="/agents"
            label={uiMode === "simple" ? tr("nav.agents_simple") : tr("agents.agenti")}
            srSuffix={tr("agents.torna_agli_agenti")}
          />
        }
        title={
          <span className="agent-title">
            {draft.name.trim() || (isNew ? tr("agents.nuovo_agente") : tr("agents.senza_nome"))}
            {builtin && <Pill tone="neutral">{tr("agents.integrato")}</Pill>}
          </span>
        }
        actions={
          !isNew && (
            <div className="detail-actions">
              <Button variant="primary" icon="chat" pending={createSession.isPending} onClick={startChat}>
                {tr("agents.avvia_chat")}
              </Button>
              <Link to={`/agents/${NEW_AGENT}?from=${encodeURIComponent(agentId)}`} className="btn">
                <Icon name="copy" size={15} /> {tr("agents.duplica")}
              </Link>
              <Button
                variant="danger"
                icon="trash"
                disabled={builtin}
                onClick={() => setConfirmDelete(true)}
                aria-describedby={builtin ? "builtin-note" : undefined}
              >
                {tr("agents.elimina")}
              </Button>
            </div>
          )
        }
      >
        {builtin && (
          <p id="builtin-note" className="faint text-sm mb-3">
            {tr("agents.gli_agenti_integrati_si_possono")}
          </p>
        )}
        {from && isNew && <p className="faint text-sm mb-3">{tr("agents.copia_di_un_agente_esistente")}</p>}
        <FormSections headingLevel={isPhone ? 2 : 3}>
          <FormSection id="identity" title={tr("agents.identita")} hint={tr("agents.chi_e_e_come_si")}>
            <IdentitySection agent={draft} issues={shown} onChange={change} isNew={isNew} />
          </FormSection>
          <FormSection id="model" title={tr("agents.modello")} hint={tr("agents.quale_motore_risponde")}>
            <ModelSection
              agent={draft}
              profiles={profiles.data ?? []}
              runtimes={runtimes.data ?? []}
              issues={shown}
              onChange={change}
            />
          </FormSection>
          {uiMode === "developer" && (
            <FormSection
              id="roles"
              title={tr("agents.ruoli_dei_modelli")}
              hint={tr("agents.piu_modelli_nello_stesso_run")}
            >
              <RolesSection agent={draft} profiles={profiles.data ?? []} onChange={(next) => setDraft(() => next)} />
            </FormSection>
          )}
          {uiMode === "developer" && (
            <FormSection id="routing" title={tr("agents.router")} hint={tr("agents.piu_profili_scelti_da_quello")}>
              <RoutingSection
                agent={draft}
                savedAgent={isNew ? undefined : saved}
                profiles={profiles.data ?? []}
                onChange={change}
              />
            </FormSection>
          )}
          <FormSection id="tools" title={tr("agents.tool")} hint={tr("agents.cosa_puo_fare_oltre_a")}>
            <QueryState query={tools}>
              {() => (
                <ToolPicker
                  value={draft.tools}
                  onChange={(t) => change({ tools: t })}
                  catalog={catalog}
                  mode={draft.mode}
                  sandbox={draft.sandbox}
                />
              )}
            </QueryState>
          </FormSection>
          {uiMode === "developer" && (
            <FormSection
              id="knowledge"
              title={tr("agents.documenti")}
              hint={tr("agents.le_raccolte_che_puo_consultare")}
            >
              <KnowledgeSection agent={draft} onChange={(next) => setDraft(() => next)} />
            </FormSection>
          )}
          {uiMode === "developer" && (
            <FormSection id="output" title={tr("agents.risposta")} hint={tr("agents.il_formato_della_risposta_finale")}>
              <OutputSection
                key={`${agentId}|${from ?? ""}|${schemaKey}`}
                agent={draft}
                onChange={change}
                onError={setSchemaError}
              />
            </FormSection>
          )}
          {uiMode === "developer" && (
            <FormSection id="budget" title={tr("agents.budget")} hint={tr("agents.quanto_puo_consumare_un_run")}>
              <BudgetSection agent={draft} issues={shown} onChange={change} />
            </FormSection>
          )}
          <FormSection id="security" title={tr("agents.sicurezza")} hint={tr("agents.che_cosa_puo_fare_da")}>
            <SecuritySection agent={draft} issues={shown} simple={uiMode === "simple"} onChange={change} />
          </FormSection>
        </FormSections>
      </Panel>

      <SaveBar
        dirty={dirty}
        isNew={isNew}
        saving={save.isPending}
        canSave={!hasErrors(issues) && !schemaError}
        blocker={tr("agents.correggi_i_campi_evidenziati")}
        saveLabel={isNew ? tr("agents.crea_agente") : tr("agents.salva")}
        onSave={() => void submit()}
        onDiscard={discard}
      />

      <UnsavedChangesDialog
        guard={guard}
        subject={tr("agents.l_agente", { p: draft.name.trim() || "senza nome" })}
        onSave={submit}
        saving={save.isPending}
        canSave={!hasErrors(issues) && !schemaError}
      />
      {confirmDelete && (
        <DecisionDialog
          title={tr("agents.elimina_l_agente")}
          confirmLabel={tr("agents.elimina")}
          icon="trash"
          pending={del.isPending}
          error={del.error}
          onCancel={() => {
            setConfirmDelete(false);
            del.reset();
          }}
          onConfirm={remove}
        >
          <p>{trNode("agents.confirm_delete", { name: <b>{saved.name}</b> })}</p>
          <p className="faint text-sm">{tr("agents.se_un_workflow_lo_usa")}</p>
        </DecisionDialog>
      )}
    </div>
  );
}
