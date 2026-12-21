import { useMemo, useState } from "react";
import { Link, parseHash, setQuery, useQueryParams } from "../../../app/router";
import { SECRET_MASK, type WorkflowDef } from "../../../shared/api/types";
import { t as tr, tNode as trNode } from "../../../shared/i18n";
import { slugify, uniqueSlug } from "../../../shared/lib/slug";
import { useDraft } from "../../../shared/lib/useDraft";
import { useMediaQuery } from "../../../shared/lib/useMediaQuery";
import { useUnsavedGuard } from "../../../shared/lib/useUnsavedGuard";
import {
  BackLink,
  Button,
  DecisionDialog,
  EmptyState,
  Icon,
  Panel,
  QueryState,
  SaveBar,
  Skeleton,
  TabPanel,
  Tabs,
  Toggle,
  UnsavedChangesDialog,
} from "../../../shared/ui";
import {
  useAgentChoices,
  useDeleteWorkflow,
  useProfileChoices,
  useRunWorkflow,
  useSaveWorkflow,
  useTeamChoices,
  useToolChoices,
  useWorkflowRuns,
  useWorkflows,
} from "../api";
import {
  blankWorkflow,
  copyOf,
  defFromPlain,
  hasErrors,
  type KeyedDraft,
  keyDraft,
  type PlainDraft,
  plainFromDef,
  previewJson,
  unkeyDraft,
  validateDraft,
} from "../model/draft";
import { AdvancedJson } from "./AdvancedJson";
import { EditorTab } from "./EditorTab";
import { RunDialog } from "./RunDialog";
import { RunDrawer } from "./RunDrawer";
import { RunsPanel } from "./RunsPanel";

type DetailTab = "editor" | "runs" | "advanced";
export const NEW_WORKFLOW = "new";
export type RevealedWebhookSecret = { id: string; secret: string };

/** Moving between the tabs, the run drawer or the same workflow keeps the form; anything else leaves it. */
const keepsForm = (from: string, to: string): boolean => {
  const a = parseHash(from);
  const b = parseHash(to);
  return a.path === b.path && a.query.from === b.query.from;
};

/** The enabled switch is saved at once from the list, so the form neither shows nor compares it. */
const withoutEnabled = (p: PlainDraft): PlainDraft => ({ ...p, enabled: false });

/** The detail of `#/workflows/:workflowId`: visual editor, runs and the JSON of the definition. */
export function WorkflowEditor({
  workflowId,
  from,
  revealedSecret = null,
  onRevealSecret,
}: {
  workflowId: string;
  from?: string;
  revealedSecret?: RevealedWebhookSecret | null;
  onRevealSecret?: (secret: RevealedWebhookSecret | null) => void;
}) {
  const wfs = useWorkflows();
  const runs = useWorkflowRuns();
  const agents = useAgentChoices();
  const teams = useTeamChoices();
  const profiles = useProfileChoices();
  const tools = useToolChoices();
  const save = useSaveWorkflow();
  const toggle = useSaveWorkflow({ silent: true });
  const del = useDeleteWorkflow();
  const run = useRunWorkflow();
  const query = useQueryParams();
  const isPhone = useMediaQuery("(max-width: 700px)");
  const isNew = workflowId === NEW_WORKFLOW;
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [runDialog, setRunDialog] = useState(false);
  const list = useMemo(() => wfs.data ?? [], [wfs.data]);
  const tab: DetailTab = isNew
    ? query.tab === "advanced"
      ? "advanced"
      : "editor"
    : query.tab === "runs" || query.tab === "advanced"
      ? query.tab
      : "editor";

  const saved = useMemo<WorkflowDef | undefined>(() => {
    if (!wfs.data) return undefined;
    if (!isNew) return list.find((w) => w.id === workflowId);
    const source = from ? list.find((w) => w.id === from) : undefined;
    const id = uniqueSlug(
      slugify(source ? tr("workflows.copy_slug", { name: source.name }) : "workflow", "workflow"),
      list.map((w) => w.id),
    );
    const plain = source
      ? copyOf(
          plainFromDef(source),
          id,
          list.map((w) => w.name),
        )
      : blankWorkflow(id, { agent: agents.data?.[0]?.id });
    return defFromPlain(plain);
  }, [wfs.data, list, workflowId, isNew, from, agents.data]);
  const savedPlain = useMemo(() => (saved ? plainFromDef(saved) : undefined), [saved]);

  const { draft, setDraft, dirty, reset } = useDraft<PlainDraft, KeyedDraft>({
    saved: savedPlain,
    fromSaved: keyDraft,
    toSaved: unkeyDraft,
    normalize: withoutEnabled,
    scope: `${workflowId}|${from ?? ""}`,
  });
  const guard = useUnsavedGuard(dirty, { onDiscard: reset, keep: keepsForm });
  const plain = useMemo(() => (draft ? unkeyDraft(draft) : null), [draft]);
  // A new workflow takes its id from its name when it is created; the JSON views show that id.
  const liveId =
    isNew && plain
      ? uniqueSlug(
          slugify(plain.name, "workflow"),
          list.map((w) => w.id),
        )
      : (plain?.id ?? "");
  const issues = useMemo(
    () =>
      plain
        ? validateDraft(plain, {
            agents: (agents.data ?? []).map((a) => a.id),
            teams: (teams.data ?? []).map((t) => t.id),
            profiles: (profiles.data ?? []).map((p) => p.id),
            tools: (tools.data ?? []).map((t) => t.name),
            toolSchemas: Object.fromEntries((tools.data ?? []).map((t) => [t.name, t.parameters])),
            workflows: list.map((w) => w.id),
            selfId: isNew ? liveId : workflowId,
          })
        : [],
    [plain, agents.data, teams.data, profiles.data, tools.data, list, isNew, liveId, workflowId],
  );
  const catalog = useMemo(
    () => ({
      agents: agents.data ?? [],
      teams: teams.data ?? [],
      profiles: profiles.data ?? [],
      tools: tools.data ?? [],
      workflows: list.filter((w) => w.id !== workflowId).map((w) => ({ id: w.id, name: w.name })),
    }),
    [agents.data, teams.data, profiles.data, tools.data, list, workflowId],
  );

  const secret = saved?.trigger.kind === "webhook" ? (saved.trigger.secret ?? "") : "";
  const shownSecret = revealedSecret && saved && revealedSecret.id === saved.id ? revealedSecret.secret : secret;
  const wfRuns = useMemo(() => (runs.data ?? []).filter((r) => r.workflow_id === workflowId), [runs.data, workflowId]);
  const openRun = wfRuns.find((r) => r.id === query.run);

  // A blank new form does not complain about what the user has not had the time to fill in.
  const shown = isNew && !dirty ? issues.filter((i) => i.level === "warn") : issues;

  const submit = async (): Promise<boolean> => {
    if (!plain || !saved || hasErrors(issues)) return false;
    const id = isNew ? liveId : saved.id;
    try {
      const out = await save.mutateAsync(
        defFromPlain({ ...plain, id, enabled: isNew ? false : saved.enabled }, secret),
      );
      if (out.trigger.kind === "webhook" && out.trigger.secret && out.trigger.secret !== SECRET_MASK) {
        onRevealSecret?.({ id: out.id, secret: out.trigger.secret });
      }
      if (isNew) guard.go(`/workflows/${encodeURIComponent(out.id)}`);
      return true;
    } catch {
      return false; // the central error toast already told why
    }
  };
  const startRun = (inputs: Record<string, unknown>) =>
    run.mutate(
      { id: workflowId, inputs },
      {
        onSuccess: (r) => {
          setRunDialog(false);
          setQuery({ tab: "runs", run: r.id }, { replace: false });
        },
      },
    );

  if (wfs.isPending)
    return (
      <Panel>
        <Skeleton height={220} />
      </Panel>
    );
  if (wfs.isError && !wfs.data) return <QueryState query={wfs}>{() => null}</QueryState>;
  if (!draft || !plain || !saved) {
    return (
      <Panel>
        <EmptyState
          icon="flow"
          headingLevel={isPhone ? 1 : 3}
          title={tr("workflows.workflow_non_trovato")}
          description={tr("workflows.questo_workflow_non_esiste_piu")}
          action={
            <Link to="/workflows" className="btn">
              {tr("workflows.torna_ai_workflow")}
            </Link>
          }
        />
      </Panel>
    );
  }

  const runNow = () => (Object.keys(saved.inputs).length > 0 ? setRunDialog(true) : startRun({}));
  const changeTab = (t: DetailTab) => setQuery({ tab: t === "editor" ? undefined : t, run: undefined });
  return (
    <div className="stack stack-lg">
      <Panel
        headingLevel={isPhone ? 1 : 2}
        backAction={
          <BackLink to="/workflows" label={tr("workflows.workflow")} srSuffix={tr("workflows.back_to_workflows")} />
        }
        title={
          <span className="wf-title">
            {plain.name.trim() || (isNew ? tr("workflows.nuovo_workflow") : tr("workflows.senza_nome"))}
          </span>
        }
        actions={
          !isNew && (
            <div className="detail-actions">
              <label className="wf-enable check-inline text-sm">
                <Toggle
                  label={saved.enabled ? tr("workflows.disattiva_il_workflow") : tr("workflows.attiva_il_workflow")}
                  checked={saved.enabled}
                  disabled={toggle.isPending}
                  onChange={(enabled) => toggle.mutate({ ...saved, enabled })}
                />
                {saved.enabled ? tr("workflows.attivo") : tr("workflows.disattivato_2")}
              </label>
              <Link to={`/workflows/new?from=${encodeURIComponent(saved.id)}`} className="btn">
                <Icon name="copy" size={15} /> {tr("workflows.duplica")}
              </Link>
              <Button variant="danger" icon="trash" onClick={() => setConfirmDelete(true)}>
                {tr("workflows.elimina")}
              </Button>
              <Button
                variant="primary"
                icon="play"
                pending={run.isPending}
                pendingLabel={tr("workflows.running")}
                onClick={runNow}
                disabled={dirty}
                title={dirty ? tr("workflows.save_before_run") : undefined}
              >
                {tr("workflows.esegui_ora")}
              </Button>
            </div>
          )
        }
      >
        {dirty && !isNew && <p className="faint text-sm mb-3">{tr("workflows.esegui_ora_usa_la_versione")}</p>}
        <Tabs
          idPrefix="wfd"
          label={tr("workflows.sezioni_del_workflow")}
          value={tab}
          onChange={changeTab}
          tabs={[
            { id: "editor", label: tr("workflows.editor") },
            ...(isNew ? [] : [{ id: "runs" as const, label: tr("workflows.esecuzioni"), count: wfRuns.length }]),
            { id: "advanced", label: tr("workflows.avanzato") },
          ]}
        />
        <TabPanel idPrefix="wfd" id={tab}>
          {tab === "editor" && (
            <EditorTab
              headingLevel={isPhone ? 2 : 3}
              draft={draft}
              setDraft={setDraft}
              issues={shown}
              catalog={catalog}
              workflowId={isNew ? "" : saved.id}
              savedSecret={shownSecret}
              enabled={saved.enabled}
              lastRun={wfRuns[0]}
              json={previewJson({ ...plain, id: liveId })}
            />
          )}
          {tab === "runs" && (
            <RunsPanel
              runs={wfRuns}
              selectedId={openRun?.id}
              onOpen={(id) => setQuery({ run: id }, { replace: false })}
              onRun={runNow}
              runDisabled={dirty}
              runPending={run.isPending}
            />
          )}
          {tab === "advanced" && (
            <AdvancedJson
              plain={{ ...plain, id: liveId }}
              workflowId={liveId}
              onApply={(d) => setDraft(keyDraft({ ...d, id: plain.id }))}
            />
          )}
        </TabPanel>
      </Panel>

      {tab !== "runs" && (
        <SaveBar
          dirty={dirty}
          isNew={isNew}
          saving={save.isPending}
          canSave={!hasErrors(issues)}
          blocker={tr("workflows.correggi_gli_errori_indicati_nei")}
          saveLabel={isNew ? tr("workflows.crea_workflow") : tr("workflows.salva")}
          onSave={() => void submit()}
          onDiscard={reset}
        />
      )}

      <UnsavedChangesDialog
        guard={guard}
        subject={tr("workflows.il_workflow", { name: plain.name.trim() || tr("workflows.unnamed_inline") })}
        onSave={submit}
        saving={save.isPending}
        canSave={!hasErrors(issues)}
      />
      {runDialog && (
        <RunDialog workflow={saved} pending={run.isPending} onRun={startRun} onClose={() => setRunDialog(false)} />
      )}
      {openRun && <RunDrawer run={openRun} workflow={saved} onClose={() => setQuery({ run: undefined })} />}
      {confirmDelete && (
        <DecisionDialog
          title={tr("workflows.elimina_il_workflow")}
          confirmLabel={tr("workflows.elimina")}
          icon="trash"
          pending={del.isPending}
          error={del.error}
          onCancel={() => {
            setConfirmDelete(false);
            del.reset();
          }}
          onConfirm={() =>
            del.mutate(saved.id, {
              onSuccess: () => {
                setConfirmDelete(false);
                guard.go("/workflows", { replace: true });
              },
            })
          }
        >
          <p>{trNode("workflows.confirm_delete", { name: <b>{saved.name}</b> })}</p>
        </DecisionDialog>
      )}
    </div>
  );
}
