import { useMemo, useState } from "react";
import type { EvalGraderSpec, EvalSuite, EvalTask } from "../../../shared/api/types";
import { t, t as tr, tNode as trNode } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { recordToRows, rowsToRecord } from "../../../shared/lib/kvRows";
import { useMediaQuery } from "../../../shared/lib/useMediaQuery";
import { useUnsavedGuard } from "../../../shared/lib/useUnsavedGuard";
import {
  Button,
  DecisionDialog,
  EmptyState,
  Field,
  Icon,
  Input,
  KeyValueEditor,
  Panel,
  RowControls,
  Segmented,
  Select,
  Textarea,
  UnsavedChangesDialog,
} from "../../../shared/ui";
import { useAgentChoices, useProfileChoices } from "../../workflows/api";
import { useDeleteEvalSuite, useSaveEvalSuite } from "../api";
import {
  blankGrader,
  blankSuite,
  blankTask,
  EVAL_GRADER_KINDS,
  type EvalGraderKind,
  type EvalIssue,
  MAX_EVAL_TIMEOUT_S,
  parseSuiteText,
  suiteText,
  validateSuite,
} from "../model/evals";
import { OptimizeDialog } from "./OptimizeDialog";
import { RunDialog } from "./RunDialog";

export const NEW_SUITE = "new";
type EditorMode = "visual" | "json";

const GRADER_LABEL_KEYS: Record<EvalGraderKind, Parameters<typeof tr>[0]> = {
  file_exists: "evals.grader_file_exists",
  file_contains: "evals.grader_file_contains",
  output_matches: "evals.grader_output_matches",
  json_schema: "evals.grader_json_schema",
  command: "evals.grader_command",
  judge: "evals.grader_judge",
};

/** Free id for a new suite: `nuova-suite`, `nuova-suite-2`… */
function freeId(suites: EvalSuite[]): string {
  let id = "nuova-suite";
  for (let n = 2; suites.some((s) => s.id === id); n++) id = `nuova-suite-${n}`;
  return id;
}

function moveItem<T>(list: readonly T[], index: number, delta: -1 | 1): T[] {
  const next = index + delta;
  if (next < 0 || next >= list.length) return [...list];
  const out = [...list];
  [out[index], out[next]] = [out[next], out[index]];
  return out;
}

function issueAt(issues: readonly EvalIssue[], path: string): string | undefined {
  return issues.find((i) => i.path === path)?.message;
}

/** The open suite: Visual editor with typed grader forms and optional JSON fallback, plus run/optimize/delete. */
export function SuiteDetail({ suiteId, suites }: { suiteId: string; suites: EvalSuite[] }) {
  const isPhone = useMediaQuery("(max-width: 700px)");
  const isNew = suiteId === NEW_SUITE;
  const saved = isNew ? undefined : suites.find((s) => s.id === suiteId);
  const initial = isNew ? suiteText(blankSuite(freeId(suites))) : saved ? suiteText(saved) : "";
  const [text, setText] = useState(initial);
  const [mode, setMode] = useState<EditorMode>(() => (parseSuiteText(initial).suite ? "visual" : "json"));
  const [localError, setLocalError] = useState<string | undefined>();
  const [schemaBuffers, setSchemaBuffers] = useState<Record<string, { raw: string; error?: string }>>({});
  const save = useSaveEvalSuite();
  const remove = useDeleteEvalSuite();
  const agents = useAgentChoices();
  const profiles = useProfileChoices();
  const [running, setRunning] = useState(false);
  const [optimizing, setOptimizing] = useState(false);
  const [deleting, setDeleting] = useState(false);

  const agentList = useMemo(() => agents.data ?? [], [agents.data]);
  const profileList = useMemo(() => profiles.data ?? [], [profiles.data]);
  const validationCtx = useMemo(
    () => ({ agents: agentList.map((a) => a.id), profiles: profileList.map((p) => p.id) }),
    [agentList, profileList],
  );
  const dirty = (isNew || !!saved) && text !== initial;
  const parsed = useMemo(() => parseSuiteText(text), [text]);
  const issues = useMemo(
    () => (parsed.suite ? validateSuite(parsed.suite, validationCtx) : []),
    [parsed.suite, validationCtx],
  );
  const reset = () => {
    setText(initial);
    setSchemaBuffers({});
    setLocalError(undefined);
    save.reset();
  };
  const guard = useUnsavedGuard(dirty, { onDiscard: reset });

  if (!isNew && !saved) {
    return (
      <EmptyState
        icon="check"
        headingLevel={isPhone ? 1 : 3}
        title={tr("evals.suite_non_trovata")}
        description={tr("evals.potrebbe_essere_stata_eliminata_da")}
      />
    );
  }

  const shown = parsed.suite ?? saved;
  const hasSchemaBufferError = Object.values(schemaBuffers).some((b) => !!b.error);

  const updateSuite = (fn: (s: EvalSuite) => EvalSuite) => {
    const base = parsed.suite;
    if (!base) return;
    const next = fn(base);
    setText(suiteText(next));
    setLocalError(undefined);
    save.reset();
  };

  const updateTask = (ti: number, fn: (task: EvalTask) => EvalTask) => {
    updateSuite((s) => ({
      ...s,
      tasks: (s.tasks ?? []).map((task, i) => (i === ti ? fn(task) : task)),
    }));
  };

  const updateGrader = (ti: number, gi: number, fn: (g: EvalGraderSpec) => EvalGraderSpec) => {
    updateTask(ti, (task) => ({
      ...task,
      graders: (task.graders ?? []).map((g, i) => (i === gi ? fn(g) : g)),
    }));
  };

  const switchMode = (nextMode: EditorMode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setMode("json");
      setLocalError(undefined);
      return;
    }
    const check = parseSuiteText(text);
    if (!check.suite) {
      setLocalError(check.error);
      return;
    }
    setSchemaBuffers({});
    setLocalError(undefined);
    setMode("visual");
  };

  const submit = async (opts?: { navigateAfter?: boolean }): Promise<boolean> => {
    if (!parsed.suite) {
      setLocalError(parsed.error);
      return false;
    }
    const bufferErr = Object.values(schemaBuffers).find((b) => b.error)?.error;
    if (bufferErr) {
      setLocalError(bufferErr);
      return false;
    }
    if (issues.length > 0) {
      setLocalError(issues[0].message);
      return false;
    }
    setLocalError(undefined);
    try {
      const s = await save.mutateAsync(parsed.suite);
      setText(suiteText(s));
      setSchemaBuffers({});
      if (opts?.navigateAfter !== false) {
        guard.go(`/evals/suites?suite=${encodeURIComponent(s.id)}`, { replace: true });
      }
      return true;
    } catch {
      return false;
    }
  };

  const error = localError ?? (save.isError ? errorMessage(save.error) : undefined);

  return (
    <div className="stack stack-lg ev-detail">
      <Panel
        headingLevel={isPhone ? 1 : 2}
        title={saved?.name ?? tr("evals.nuova_suite")}
        icon="check"
        actions={
          <>
            {saved && (
              <Button
                variant="primary"
                icon="play"
                onClick={() => setRunning(true)}
                disabled={dirty}
                title={dirty ? t("evals.salva_le_modifiche_prima_di") : undefined}
              >
                {tr("evals.esegui_2")}
              </Button>
            )}
            {saved && (
              <Button
                icon="sparkle"
                onClick={() => setOptimizing(true)}
                disabled={dirty}
                title={dirty ? t("evals.salva_le_modifiche_prima_di_2") : t("evals.prova_varianti_del_prompt_di")}
              >
                {tr("evals.ottimizza_il_prompt")}
              </Button>
            )}
            {saved && (
              <Button variant="ghost" icon="trash" onClick={() => setDeleting(true)}>
                {tr("evals.elimina")}
              </Button>
            )}
          </>
        }
      >
        {saved?.description && <p className="muted text-sm">{saved.description}</p>}
        <ol className="ev-tasks" aria-label={tr("evals.task_della_suite")}>
          {(shown?.tasks ?? []).map((task, idx) => (
            <li key={`${task.id}-${idx}`}>
              <b className="mono text-sm">{task.id}</b>
              <span className="faint text-xs">
                {Array.isArray(task.graders) ? task.graders.map((g) => g.kind).join(", ") : ""}
              </span>
            </li>
          ))}
        </ol>
      </Panel>

      <Panel
        title={mode === "visual" ? tr("evals.definizione") : tr("evals.definizione_json")}
        icon="file"
        actions={
          <Segmented
            label={tr("ui.mode_editor")}
            value={mode}
            onChange={switchMode}
            options={[
              { id: "visual", label: tr("ui.mode_visual") },
              { id: "json", label: tr("ui.mode_json") },
            ]}
          />
        }
      >
        {mode === "visual" && parsed.suite ? (
          <div className="stack stack-lg">
            <div className="ev-meta-grid">
              <Field label={tr("evals.id_suite")} htmlFor="ev-suite-id" error={issueAt(issues, "id")}>
                <Input
                  id="ev-suite-id"
                  mono
                  value={parsed.suite.id ?? ""}
                  onChange={(e) => updateSuite((s) => ({ ...s, id: e.target.value }))}
                />
              </Field>
              <Field label={tr("evals.nome_suite")} htmlFor="ev-suite-name" error={issueAt(issues, "name")}>
                <Input
                  id="ev-suite-name"
                  value={parsed.suite.name ?? ""}
                  onChange={(e) => updateSuite((s) => ({ ...s, name: e.target.value }))}
                />
              </Field>
              <Field label={tr("evals.agente_predefinito")} htmlFor="ev-suite-agent" error={issueAt(issues, "agent")}>
                <Select
                  id="ev-suite-agent"
                  value={parsed.suite.agent ?? ""}
                  onChange={(e) =>
                    updateSuite((s) => {
                      const next = { ...s };
                      if (e.target.value) next.agent = e.target.value;
                      else delete next.agent;
                      return next;
                    })
                  }
                >
                  <option value="">{tr("evals.nessuno_predefinito")}</option>
                  {parsed.suite.agent && !agentList.some((a) => a.id === parsed.suite?.agent) && (
                    <option value={parsed.suite.agent}>{tr("evals.not_found_item", { id: parsed.suite.agent })}</option>
                  )}
                  {agentList.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </Select>
              </Field>
              <Field
                label={tr("evals.profilo_predefinito")}
                htmlFor="ev-suite-profile"
                error={issueAt(issues, "profile")}
              >
                <Select
                  id="ev-suite-profile"
                  value={parsed.suite.profile ?? ""}
                  onChange={(e) =>
                    updateSuite((s) => {
                      const next = { ...s };
                      if (e.target.value) next.profile = e.target.value;
                      else delete next.profile;
                      return next;
                    })
                  }
                >
                  <option value="">{tr("evals.nessun_profilo")}</option>
                  {parsed.suite.profile && !profileList.some((p) => p.id === parsed.suite?.profile) && (
                    <option value={parsed.suite.profile}>
                      {tr("evals.not_found_item", { id: parsed.suite.profile })}
                    </option>
                  )}
                  {profileList.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </Select>
              </Field>
            </div>

            <Field label={tr("evals.descrizione")} htmlFor="ev-suite-desc">
              <Input
                id="ev-suite-desc"
                value={parsed.suite.description ?? ""}
                onChange={(e) =>
                  updateSuite((s) => {
                    const next = { ...s };
                    if (e.target.value.trim()) next.description = e.target.value;
                    else delete next.description;
                    return next;
                  })
                }
              />
            </Field>

            <div className="stack">
              <div className="row row-between">
                <b className="text-sm">{tr("evals.task")}</b>
                <Button
                  size="sm"
                  icon="plus"
                  onClick={() =>
                    updateSuite((s) => ({
                      ...s,
                      tasks: [...(s.tasks ?? []), blankTask((s.tasks ?? []).map((x) => x.id))],
                    }))
                  }
                >
                  {tr("evals.aggiungi_task")}
                </Button>
              </div>
              {issueAt(issues, "tasks") && (
                <span className="field-error" role="alert">
                  {issueAt(issues, "tasks")}
                </span>
              )}

              <ol className="ev-editor-tasks">
                {(parsed.suite.tasks ?? []).map((task, ti) => {
                  const tp = `tasks.${ti}`;
                  const taskFiles = recordToRows(task.files);
                  const graders = Array.isArray(task.graders) ? task.graders : [];
                  return (
                    <li key={ti} className="ev-editor-task">
                      <div className="ev-editor-task-head">
                        <Field
                          label={tr("evals.task_id")}
                          htmlFor={`ev-t-${ti}-id`}
                          error={issueAt(issues, `${tp}.id`)}
                        >
                          <Input
                            id={`ev-t-${ti}-id`}
                            mono
                            value={task.id ?? ""}
                            onChange={(e) => updateTask(ti, (cur) => ({ ...cur, id: e.target.value }))}
                          />
                        </Field>
                        <Field
                          label={tr("evals.agente")}
                          htmlFor={`ev-t-${ti}-agent`}
                          error={issueAt(issues, `${tp}.agent`)}
                        >
                          <Select
                            id={`ev-t-${ti}-agent`}
                            value={task.agent ?? ""}
                            onChange={(e) =>
                              updateTask(ti, (cur) => {
                                const next = { ...cur };
                                if (e.target.value) next.agent = e.target.value;
                                else delete next.agent;
                                return next;
                              })
                            }
                          >
                            <option value="">{tr("evals.quello_della_suite")}</option>
                            {task.agent && !agentList.some((a) => a.id === task.agent) && (
                              <option value={task.agent}>{tr("evals.not_found_item", { id: task.agent })}</option>
                            )}
                            {agentList.map((a) => (
                              <option key={a.id} value={a.id}>
                                {a.name}
                              </option>
                            ))}
                          </Select>
                        </Field>
                        <Field
                          label={tr("evals.profilo_di_inferenza")}
                          htmlFor={`ev-t-${ti}-profile`}
                          error={issueAt(issues, `${tp}.profile`)}
                        >
                          <Select
                            id={`ev-t-${ti}-profile`}
                            value={task.profile ?? ""}
                            onChange={(e) =>
                              updateTask(ti, (cur) => {
                                const next = { ...cur };
                                if (e.target.value) next.profile = e.target.value;
                                else delete next.profile;
                                return next;
                              })
                            }
                          >
                            <option value="">{tr("evals.quello_della_suite")}</option>
                            {task.profile && !profileList.some((p) => p.id === task.profile) && (
                              <option value={task.profile}>{tr("evals.not_found_item", { id: task.profile })}</option>
                            )}
                            {profileList.map((p) => (
                              <option key={p.id} value={p.id}>
                                {p.name}
                              </option>
                            ))}
                          </Select>
                        </Field>
                        <Field
                          label={tr("evals.timeout_s")}
                          htmlFor={`ev-t-${ti}-timeout`}
                          error={issueAt(issues, `${tp}.timeout_s`)}
                        >
                          <Input
                            id={`ev-t-${ti}-timeout`}
                            type="number"
                            min={1}
                            max={MAX_EVAL_TIMEOUT_S}
                            value={task.timeout_s ?? ""}
                            placeholder="300"
                            onChange={(e) =>
                              updateTask(ti, (cur) => {
                                const next = { ...cur };
                                if (e.target.value.trim() === "") delete next.timeout_s;
                                else next.timeout_s = Number(e.target.value);
                                return next;
                              })
                            }
                          />
                        </Field>
                        <RowControls
                          index={ti}
                          count={parsed.suite!.tasks.length}
                          noun={tr("evals.il_task", { n: ti + 1 })}
                          onMove={(d) => updateSuite((s) => ({ ...s, tasks: moveItem(s.tasks, ti, d) }))}
                          onRemove={() => updateSuite((s) => ({ ...s, tasks: s.tasks.filter((_, idx) => idx !== ti) }))}
                        />
                      </div>

                      <Field
                        label={tr("evals.task_prompt")}
                        htmlFor={`ev-t-${ti}-prompt`}
                        error={issueAt(issues, `${tp}.prompt`)}
                      >
                        <Textarea
                          id={`ev-t-${ti}-prompt`}
                          rows={3}
                          value={task.prompt ?? ""}
                          onChange={(e) => updateTask(ti, (cur) => ({ ...cur, prompt: e.target.value }))}
                        />
                      </Field>

                      <div className="stack">
                        <span className="field-label">{tr("evals.file_di_partenza")}</span>
                        <KeyValueEditor
                          idPrefix={`ev-t-${ti}-file`}
                          label={tr("evals.file_di_partenza")}
                          rows={taskFiles}
                          keyLabel={tr("evals.percorso_file")}
                          valueLabel={tr("evals.contenuto_file")}
                          keyPlaceholder="input.txt"
                          valuePlaceholder="…"
                          addLabel={tr("evals.aggiungi_file")}
                          emptyText={tr("evals.nessun_file_di_partenza")}
                          onChange={(rows) =>
                            updateTask(ti, (cur) => {
                              const rec = rowsToRecord(rows);
                              const next = { ...cur };
                              if (Object.keys(rec).length > 0) next.files = rec;
                              else delete next.files;
                              return next;
                            })
                          }
                        />
                        {issueAt(issues, `${tp}.files`) && (
                          <span className="field-error" role="alert">
                            {issueAt(issues, `${tp}.files`)}
                          </span>
                        )}
                      </div>

                      <div className="stack">
                        <div className="row row-between">
                          <span className="field-label">{tr("evals.grader")}</span>
                          <Button
                            size="sm"
                            icon="plus"
                            onClick={() =>
                              updateTask(ti, (cur) => ({
                                ...cur,
                                graders: [...(cur.graders ?? []), blankGrader("file_exists")],
                              }))
                            }
                          >
                            {tr("evals.aggiungi_grader")}
                          </Button>
                        </div>
                        {issueAt(issues, `${tp}.graders`) && (
                          <span className="field-error" role="alert">
                            {issueAt(issues, `${tp}.graders`)}
                          </span>
                        )}

                        <ol className="ev-editor-graders">
                          {graders.map((g, gi) => {
                            const gp = `${tp}.graders.${gi}`;
                            const bufKey = `${ti}:${gi}`;
                            const buf = schemaBuffers[bufKey];
                            const kind = g.kind;
                            const isKnownKind = (EVAL_GRADER_KINDS as readonly string[]).includes(kind);
                            return (
                              <li key={gi} className="ev-editor-grader">
                                <div className="ev-editor-grader-head">
                                  <Field
                                    label={tr("evals.tipo_grader")}
                                    htmlFor={`ev-g-${ti}-${gi}-kind`}
                                    error={issueAt(issues, `${gp}.kind`)}
                                  >
                                    <Select
                                      id={`ev-g-${ti}-${gi}-kind`}
                                      value={kind}
                                      onChange={(e) => {
                                        const nextKind = e.target.value as EvalGraderKind;
                                        setSchemaBuffers((prev) => {
                                          const copy = { ...prev };
                                          delete copy[bufKey];
                                          return copy;
                                        });
                                        updateGrader(ti, gi, () => blankGrader(nextKind));
                                      }}
                                    >
                                      {!isKnownKind && <option value={kind}>{kind}</option>}
                                      {EVAL_GRADER_KINDS.map((k) => (
                                        <option key={k} value={k}>
                                          {tr(GRADER_LABEL_KEYS[k])}
                                        </option>
                                      ))}
                                    </Select>
                                  </Field>
                                  <RowControls
                                    index={gi}
                                    count={graders.length}
                                    noun={tr("evals.il_grader", { n: gi + 1 })}
                                    onMove={(d) =>
                                      updateTask(ti, (cur) => ({ ...cur, graders: moveItem(cur.graders, gi, d) }))
                                    }
                                    onRemove={() =>
                                      updateTask(ti, (cur) => ({
                                        ...cur,
                                        graders: cur.graders.filter((_, idx) => idx !== gi),
                                      }))
                                    }
                                  />
                                </div>

                                {kind === "file_exists" && (
                                  <Field
                                    label={tr("evals.grader_path")}
                                    htmlFor={`ev-g-${ti}-${gi}-path`}
                                    error={issueAt(issues, `${gp}.path`)}
                                  >
                                    <Input
                                      id={`ev-g-${ti}-${gi}-path`}
                                      mono
                                      placeholder="note.md"
                                      value={typeof g.path === "string" ? g.path : ""}
                                      onChange={(e) =>
                                        updateGrader(ti, gi, (cur) => ({ ...cur, path: e.target.value }))
                                      }
                                    />
                                  </Field>
                                )}

                                {kind === "file_contains" && (
                                  <div className="ev-grader-grid">
                                    <Field
                                      label={tr("evals.grader_path")}
                                      htmlFor={`ev-g-${ti}-${gi}-path`}
                                      error={issueAt(issues, `${gp}.path`)}
                                    >
                                      <Input
                                        id={`ev-g-${ti}-${gi}-path`}
                                        mono
                                        placeholder="note.md"
                                        value={typeof g.path === "string" ? g.path : ""}
                                        onChange={(e) =>
                                          updateGrader(ti, gi, (cur) => ({ ...cur, path: e.target.value }))
                                        }
                                      />
                                    </Field>
                                    <Field
                                      label={tr("evals.grader_pattern")}
                                      htmlFor={`ev-g-${ti}-${gi}-pat`}
                                      error={issueAt(issues, `${gp}.pattern`)}
                                    >
                                      <Input
                                        id={`ev-g-${ti}-${gi}-pat`}
                                        mono
                                        placeholder="hello|ciao"
                                        value={typeof g.pattern === "string" ? g.pattern : ""}
                                        onChange={(e) =>
                                          updateGrader(ti, gi, (cur) => ({ ...cur, pattern: e.target.value }))
                                        }
                                      />
                                    </Field>
                                  </div>
                                )}

                                {kind === "output_matches" && (
                                  <Field
                                    label={tr("evals.grader_pattern")}
                                    htmlFor={`ev-g-${ti}-${gi}-pat`}
                                    error={issueAt(issues, `${gp}.pattern`)}
                                  >
                                    <Input
                                      id={`ev-g-${ti}-${gi}-pat`}
                                      mono
                                      placeholder="^ok$"
                                      value={typeof g.pattern === "string" ? g.pattern : ""}
                                      onChange={(e) =>
                                        updateGrader(ti, gi, (cur) => ({ ...cur, pattern: e.target.value }))
                                      }
                                    />
                                  </Field>
                                )}

                                {kind === "json_schema" && (
                                  <Field
                                    label={tr("evals.grader_schema")}
                                    htmlFor={`ev-g-${ti}-${gi}-schema`}
                                    error={buf?.error ?? issueAt(issues, `${gp}.schema`)}
                                  >
                                    <Textarea
                                      id={`ev-g-${ti}-${gi}-schema`}
                                      rows={4}
                                      className="mono"
                                      spellCheck={false}
                                      value={buf ? buf.raw : JSON.stringify(g.schema ?? {}, null, 2)}
                                      onChange={(e) => {
                                        const raw = e.target.value;
                                        try {
                                          const parsedSchema: unknown = JSON.parse(raw);
                                          setSchemaBuffers((prev) => ({ ...prev, [bufKey]: { raw } }));
                                          updateGrader(ti, gi, (cur) => ({ ...cur, schema: parsedSchema }));
                                        } catch (err) {
                                          setSchemaBuffers((prev) => ({
                                            ...prev,
                                            [bufKey]: {
                                              raw,
                                              error: tr("evals.json_invalid", {
                                                error: err instanceof Error ? err.message : String(err),
                                              }),
                                            },
                                          }));
                                        }
                                      }}
                                    />
                                  </Field>
                                )}

                                {kind === "command" && (
                                  <div className="ev-grader-grid">
                                    <Field
                                      label={tr("evals.grader_run")}
                                      htmlFor={`ev-g-${ti}-${gi}-run`}
                                      error={issueAt(issues, `${gp}.run`)}
                                    >
                                      <Input
                                        id={`ev-g-${ti}-${gi}-run`}
                                        mono
                                        placeholder="npm test"
                                        value={typeof g.run === "string" ? g.run : ""}
                                        onChange={(e) =>
                                          updateGrader(ti, gi, (cur) => ({ ...cur, run: e.target.value }))
                                        }
                                      />
                                    </Field>
                                    <Field
                                      label={tr("evals.grader_expect_exit")}
                                      htmlFor={`ev-g-${ti}-${gi}-exit`}
                                      error={issueAt(issues, `${gp}.expect_exit`)}
                                    >
                                      <Input
                                        id={`ev-g-${ti}-${gi}-exit`}
                                        type="number"
                                        value={typeof g.expect_exit === "number" ? g.expect_exit : 0}
                                        onChange={(e) =>
                                          updateGrader(ti, gi, (cur) => ({
                                            ...cur,
                                            expect_exit: Number(e.target.value),
                                          }))
                                        }
                                      />
                                    </Field>
                                    <Field
                                      label={tr("evals.timeout_s")}
                                      htmlFor={`ev-g-${ti}-${gi}-to`}
                                      error={issueAt(issues, `${gp}.timeout_s`)}
                                    >
                                      <Input
                                        id={`ev-g-${ti}-${gi}-to`}
                                        type="number"
                                        min={1}
                                        max={MAX_EVAL_TIMEOUT_S}
                                        value={typeof g.timeout_s === "number" ? g.timeout_s : ""}
                                        placeholder="30"
                                        onChange={(e) =>
                                          updateGrader(ti, gi, (cur) => {
                                            const next = { ...cur };
                                            if (e.target.value.trim() === "") delete next.timeout_s;
                                            else next.timeout_s = Number(e.target.value);
                                            return next;
                                          })
                                        }
                                      />
                                    </Field>
                                  </div>
                                )}

                                {kind === "judge" && (
                                  <div className="stack">
                                    <Field
                                      label={tr("evals.grader_criteria")}
                                      htmlFor={`ev-g-${ti}-${gi}-crit`}
                                      error={issueAt(issues, `${gp}.criteria`)}
                                    >
                                      <Textarea
                                        id={`ev-g-${ti}-${gi}-crit`}
                                        rows={2}
                                        value={typeof g.criteria === "string" ? g.criteria : ""}
                                        onChange={(e) =>
                                          updateGrader(ti, gi, (cur) => ({ ...cur, criteria: e.target.value }))
                                        }
                                      />
                                    </Field>
                                    <div className="ev-grader-grid">
                                      <Field
                                        label={tr("evals.grader_judge_profile")}
                                        htmlFor={`ev-g-${ti}-${gi}-prof`}
                                        error={issueAt(issues, `${gp}.profile`)}
                                      >
                                        <Select
                                          id={`ev-g-${ti}-${gi}-prof`}
                                          value={typeof g.profile === "string" ? g.profile : ""}
                                          onChange={(e) =>
                                            updateGrader(ti, gi, (cur) => {
                                              const next = { ...cur };
                                              if (e.target.value) next.profile = e.target.value;
                                              else delete next.profile;
                                              return next;
                                            })
                                          }
                                        >
                                          <option value="">{tr("evals.nessun_profilo")}</option>
                                          {typeof g.profile === "string" &&
                                            g.profile &&
                                            !profileList.some((p) => p.id === g.profile) && (
                                              <option value={g.profile}>
                                                {tr("evals.not_found_item", { id: g.profile })}
                                              </option>
                                            )}
                                          {profileList.map((p) => (
                                            <option key={p.id} value={p.id}>
                                              {p.name}
                                            </option>
                                          ))}
                                        </Select>
                                      </Field>
                                      <Field
                                        label={tr("evals.grader_threshold")}
                                        htmlFor={`ev-g-${ti}-${gi}-thr`}
                                        error={issueAt(issues, `${gp}.threshold`)}
                                      >
                                        <Input
                                          id={`ev-g-${ti}-${gi}-thr`}
                                          type="number"
                                          min={0}
                                          max={1}
                                          step={0.05}
                                          value={typeof g.threshold === "number" ? g.threshold : ""}
                                          placeholder="0.7"
                                          onChange={(e) =>
                                            updateGrader(ti, gi, (cur) => {
                                              const next = { ...cur };
                                              if (e.target.value.trim() === "") delete next.threshold;
                                              else next.threshold = Number(e.target.value);
                                              return next;
                                            })
                                          }
                                        />
                                      </Field>
                                    </div>
                                  </div>
                                )}
                              </li>
                            );
                          })}
                        </ol>
                      </div>
                    </li>
                  );
                })}
              </ol>
            </div>
            {error && (
              <p className="field-error" role="alert">
                {error}
              </p>
            )}
          </div>
        ) : (
          <Field label={tr("evals.suite")} htmlFor="ev-json" error={error} hint={tr("evals.id_nome_task_con_prompt")}>
            <Textarea
              id="ev-json"
              className="mono ev-json"
              rows={18}
              spellCheck={false}
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                setLocalError(undefined);
                save.reset();
              }}
            />
          </Field>
        )}
        <p className="faint text-xs row">
          <Icon name="shield" size={13} />{" "}
          {trNode("evals.i_grader_eseguono_comandi_con", {
            code: <code>{tr("evals.command")}</code>,
            code2: <code>~/.aiw/evals</code>,
          })}
        </p>
        <div className="row ev-actions">
          <Button
            variant="primary"
            onClick={() => void submit()}
            disabled={save.isPending || hasSchemaBufferError || (!dirty && !isNew)}
          >
            {save.isPending ? tr("evals.salvataggio") : isNew ? tr("evals.crea_suite") : tr("evals.salva")}
          </Button>
          <Button variant="ghost" onClick={reset} disabled={!dirty || save.isPending}>
            {tr("evals.annulla_modifiche")}
          </Button>
        </div>
      </Panel>

      {running && saved && <RunDialog suite={saved} onClose={() => setRunning(false)} />}
      {optimizing && saved && <OptimizeDialog suite={saved} onClose={() => setOptimizing(false)} />}
      {deleting && saved && (
        <DecisionDialog
          title={t("evals.eliminare", { name: saved.name })}
          confirmLabel={t("evals.elimina")}
          pending={remove.isPending}
          error={remove.error}
          onCancel={() => {
            setDeleting(false);
            remove.reset();
          }}
          onConfirm={() =>
            remove.mutate(saved.id, {
              onSuccess: () => {
                setDeleting(false);
                guard.go("/evals/suites", { replace: true });
              },
            })
          }
        >
          {tr("evals.la_suite_sparisce_i_report")}
        </DecisionDialog>
      )}
      <UnsavedChangesDialog
        guard={guard}
        subject={saved ? tr("evals.la_suite", { name: saved.name }) : tr("evals.la_nuova_suite")}
        onSave={() => submit({ navigateAfter: false })}
        saving={save.isPending}
        canSave={!!parsed.suite && !hasSchemaBufferError && issues.length === 0}
      />
    </div>
  );
}
