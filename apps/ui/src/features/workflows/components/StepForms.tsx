import { type ReactNode, useState } from "react";
import type {
  AgentProfile,
  InferenceProfile,
  StepOptions,
  TeamDef,
  ToolInfo,
  WorkflowStep,
} from "../../../shared/api/types";
import { t as tr, tNode as trNode } from "../../../shared/i18n";
import {
  Button,
  Chip,
  Field,
  FieldError,
  FieldGroup,
  IconButton,
  Input,
  mergeDescribedBy,
  RowControls,
  Segmented,
  Select,
  Textarea,
} from "../../../shared/ui";
import { type Issue, parseArgs, stepFromDraft, stepToDraft } from "../model/draft";
import {
  changeKind,
  cleanOptions,
  DEFAULT_RETRY_DELAY_S,
  FOREACH_MAX_PARALLEL,
  freshStepId,
  hasOptions,
  INLINE_KINDS,
  inlineJson,
  newStep,
  OPTION_LIMITS,
  parseInline,
  type SchemaParamDef,
  STEP_KINDS,
  type StepDraft,
  type StepKind,
  schemaParamDefs,
  schemaParams,
} from "../model/steps";
import { PlaceholderInsert } from "./PlaceholderInsert";

export interface StepCatalog {
  /** Workflows a sub-workflow step can start (not the one being edited). */
  workflows: { id: string; name: string }[];
  agents: AgentProfile[];
  teams: TeamDef[];
  profiles: InferenceProfile[];
  tools: ToolInfo[];
}

type Props<K extends StepDraft["kind"]> = {
  step: Extract<StepDraft, { kind: K }>;
  uid: number;
  /** Issues of this step only. */
  issues: Issue[];
  catalog: StepCatalog;
  /** Steps before this one and the workflow inputs, for the placeholder menu. */
  before: StepDraft[];
  inputKeys: string[];
  /** Every other step, for the condition targets. */
  others: StepDraft[];
  /** Inside a foreach step: expose loop placeholders. */
  inLoop?: boolean;
  onChange: (next: StepDraft) => void;
};

type Mode = "visual" | "json";

const pretty = (v: unknown) => JSON.stringify(v, null, 2);

/** `error` and `hint` props of a field from the issues of the step. */
function note(issues: Issue[], field: string): { error?: string; hint?: ReactNode } {
  const hit = issues.filter((i) => i.field === field);
  const err = hit.find((i) => i.level === "error");
  const warn = hit.filter((i) => i.level === "warn");
  return {
    error: err?.message,
    hint: warn.length ? <span className="row-warn">{warn.map((w) => w.message).join(" ")}</span> : undefined,
  };
}

function PromptField({
  id,
  label,
  value,
  rows = 4,
  placeholder,
  issues,
  field,
  before,
  inputKeys,
  inLoop,
  onChange,
}: {
  id: string;
  label: string;
  value: string;
  rows?: number;
  placeholder?: string;
  issues: Issue[];
  field: string;
  before: StepDraft[];
  inputKeys: string[];
  inLoop?: boolean;
  onChange: (v: string) => void;
}) {
  const n = note(issues, field);
  const placeholderWarn = note(issues, "placeholder");
  return (
    <Field label={label} htmlFor={id} error={n.error} hint={n.hint ?? placeholderWarn.hint}>
      <Textarea
        id={id}
        rows={rows}
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
        aria-invalid={!!n.error}
      />
      <PlaceholderInsert
        targetId={id}
        value={value}
        onChange={onChange}
        before={before}
        inputKeys={inputKeys}
        inLoop={inLoop}
      />
    </Field>
  );
}

interface ObjRow {
  id: string;
  key: string;
  value: string;
  json: boolean;
}

let objRowSeq = 0;

function objectToRows(obj: Record<string, unknown>): ObjRow[] {
  return Object.entries(obj).map(([key, v]) => ({
    id: `or${++objRowSeq}`,
    key,
    value: typeof v === "string" ? v : JSON.stringify(v),
    json: typeof v !== "string",
  }));
}

function rowsToObject(rows: readonly ObjRow[]): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const r of rows) {
    const k = r.key.trim();
    if (!k) continue;
    if (!r.json) {
      out[k] = r.value;
    } else {
      try {
        out[k] = JSON.parse(r.value);
      } catch {
        out[k] = r.value;
      }
    }
  }
  return out;
}

/** Structured key/value rows with placeholder insertion and JSON value toggle, synced to a JSON object string. */
function GuidedObjectRows({
  idPrefix,
  rows,
  before,
  inputKeys,
  inLoop,
  emptyText,
  addLabel,
  onChange,
}: {
  idPrefix: string;
  rows: ObjRow[];
  before: StepDraft[];
  inputKeys: string[];
  inLoop?: boolean;
  emptyText: string;
  addLabel: string;
  onChange: (next: ObjRow[]) => void;
}) {
  const patch = (id: string, p: Partial<ObjRow>) => onChange(rows.map((r) => (r.id === id ? { ...r, ...p } : r)));
  return (
    <div className="stack">
      {rows.length === 0 ? (
        <p className="faint text-sm">{emptyText}</p>
      ) : (
        <ul className="guided-kv-list">
          {rows.map((r, idx) => {
            const valId = `${idPrefix}-v-${idx}`;
            return (
              <li key={r.id} className="guided-kv-row">
                <Input
                  id={`${idPrefix}-k-${idx}`}
                  mono
                  aria-label={`${tr("workflows.example_key")} ${idx + 1}`}
                  placeholder={tr("workflows.example_key")}
                  value={r.key}
                  onChange={(e) => patch(r.id, { key: e.target.value })}
                />
                <div className="guided-kv-val stack">
                  <Input
                    id={valId}
                    mono
                    aria-label={`${tr("workflows.example_value")} ${idx + 1}`}
                    placeholder={tr("workflows.example_value")}
                    value={r.value}
                    onChange={(e) => patch(r.id, { value: e.target.value })}
                  />
                  <PlaceholderInsert
                    targetId={valId}
                    value={r.value}
                    onChange={(v) => patch(r.id, { value: v })}
                    before={before}
                    inputKeys={inputKeys}
                    inLoop={inLoop}
                  />
                </div>
                <div className="row">
                  <label className="check-inline text-xs">
                    <input type="checkbox" checked={r.json} onChange={(e) => patch(r.id, { json: e.target.checked })} />
                    <span>JSON</span>
                  </label>
                  <IconButton
                    aria-label={tr("ui.rimuovi_la_riga", { p: idx + 1 })}
                    icon="trash"
                    size={16}
                    onClick={() => onChange(rows.filter((x) => x.id !== r.id))}
                  />
                </div>
              </li>
            );
          })}
        </ul>
      )}
      <div>
        <Button
          size="sm"
          icon="plus"
          onClick={() => onChange([...rows, { id: `or${++objRowSeq}`, key: "", value: "", json: false }])}
        >
          {addLabel}
        </Button>
      </div>
    </div>
  );
}

function ParamInput({
  id,
  param,
  value,
  before,
  inputKeys,
  inLoop,
  onChange,
}: {
  id: string;
  param: SchemaParamDef;
  value: unknown;
  before: StepDraft[];
  inputKeys: string[];
  inLoop?: boolean;
  onChange: (next: unknown) => void;
}) {
  const label = `${param.name}${param.required ? " *" : ""}`;
  const hint = param.description;

  if (param.enumValues && param.enumValues.length > 0) {
    const strVal = value === undefined ? "" : String(value);
    return (
      <Field label={label} htmlFor={id} hint={hint}>
        <Select
          id={id}
          value={strVal}
          onChange={(e) => {
            if (e.target.value === "") {
              onChange(undefined);
              return;
            }
            const found = param.enumValues!.find((opt) => String(opt) === e.target.value);
            onChange(found ?? e.target.value);
          }}
        >
          <option value="">{tr("workflows.scegli_valore")}</option>
          {param.enumValues.map((opt) => (
            <option key={String(opt)} value={String(opt)}>
              {String(opt)}
            </option>
          ))}
        </Select>
      </Field>
    );
  }

  if (param.type === "boolean") {
    const strVal = typeof value === "boolean" ? String(value) : "";
    return (
      <Field label={label} htmlFor={id} hint={hint}>
        <Select
          id={id}
          value={strVal}
          onChange={(e) => onChange(e.target.value === "" ? undefined : e.target.value === "true")}
        >
          <option value="">{tr("workflows.valore_booleano_vuoto")}</option>
          <option value="true">{tr("workflows.valore_vero")}</option>
          <option value="false">{tr("workflows.valore_falso")}</option>
        </Select>
      </Field>
    );
  }

  if (param.type === "number" || param.type === "integer") {
    const strVal = value === undefined || value === null ? "" : String(value);
    const updateNum = (raw: string) => {
      if (raw.trim() === "") {
        onChange(undefined);
        return;
      }
      const n = Number(raw);
      if (Number.isFinite(n) && !raw.includes("{{")) {
        onChange(param.type === "integer" ? Math.trunc(n) : n);
      } else {
        onChange(raw);
      }
    };
    return (
      <Field label={label} htmlFor={id} hint={hint}>
        <Input id={id} mono value={strVal} onChange={(e) => updateNum(e.target.value)} />
        <PlaceholderInsert
          targetId={id}
          value={strVal}
          onChange={updateNum}
          before={before}
          inputKeys={inputKeys}
          inLoop={inLoop}
        />
      </Field>
    );
  }

  if (param.type === "array" || param.type === "object") {
    const strVal = value === undefined ? "" : typeof value === "string" ? value : JSON.stringify(value, null, 2);
    const updateJson = (raw: string) => {
      if (raw.trim() === "") {
        onChange(undefined);
        return;
      }
      try {
        onChange(JSON.parse(raw));
      } catch {
        onChange(raw);
      }
    };
    return (
      <Field label={label} htmlFor={id} hint={hint}>
        <Textarea
          id={id}
          rows={3}
          className="mono"
          spellCheck={false}
          value={strVal}
          onChange={(e) => updateJson(e.target.value)}
        />
        <PlaceholderInsert
          targetId={id}
          value={strVal}
          onChange={updateJson}
          before={before}
          inputKeys={inputKeys}
          inLoop={inLoop}
        />
      </Field>
    );
  }

  const strVal = value === undefined || value === null ? "" : typeof value === "string" ? value : JSON.stringify(value);
  return (
    <Field label={label} htmlFor={id} hint={hint}>
      <Input
        id={id}
        mono
        value={strVal}
        onChange={(e) => onChange(e.target.value === "" ? undefined : e.target.value)}
      />
      <PlaceholderInsert
        targetId={id}
        value={strVal}
        onChange={(v) => onChange(v === "" ? undefined : v)}
        before={before}
        inputKeys={inputKeys}
        inLoop={inLoop}
      />
    </Field>
  );
}

export function ToolFields({ step, uid, issues, catalog, before, inputKeys, inLoop, onChange }: Props<"tool">) {
  const tool = catalog.tools.find((t) => t.name === step.tool);
  const params = tool ? schemaParams(tool.parameters) : [];
  const paramDefs = tool ? schemaParamDefs(tool.parameters) : [];
  const names = [...catalog.tools].sort((a, b) => a.name.localeCompare(b.name));
  const t = note(issues, "tool");
  const a = note(issues, "args");
  const parsedArgs = parseArgs(step.args);

  const [mode, setMode] = useState<Mode>(() => (parsedArgs !== null ? "visual" : "json"));
  const [switchError, setSwitchError] = useState<string | undefined>();
  const [freeRows, setFreeRows] = useState<ObjRow[]>(() => (parsedArgs ? objectToRows(parsedArgs) : []));

  const switchMode = (nextMode: Mode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setSwitchError(undefined);
      setMode("json");
      return;
    }
    const check = parseArgs(step.args);
    if (check === null) {
      setSwitchError(tr("workflows.json_switch_error"));
      return;
    }
    setFreeRows(objectToRows(check));
    setSwitchError(undefined);
    setMode("visual");
  };

  const setParamValue = (name: string, nextVal: unknown) => {
    const base = { ...(parsedArgs ?? {}) };
    if (nextVal === undefined) delete base[name];
    else base[name] = nextVal;
    onChange({ ...step, args: pretty(base) });
  };

  const updateFreeRows = (nextRows: ObjRow[]) => {
    setFreeRows(nextRows);
    onChange({ ...step, args: pretty(rowsToObject(nextRows)) });
  };

  const knownParamNames = new Set(paramDefs.map((p) => p.name));
  const hasExtraKeys = parsedArgs !== null && Object.keys(parsedArgs).some((k) => !knownParamNames.has(k));

  return (
    <>
      <Field label={tr("workflows.tool")} htmlFor={`st-${uid}-tool`} error={t.error} hint={t.hint ?? tool?.description}>
        <Select
          id={`st-${uid}-tool`}
          value={step.tool}
          onChange={(e) => onChange({ ...step, tool: e.target.value })}
          aria-invalid={!!t.error}
        >
          {!step.tool && <option value="">{tr("workflows.scegli_un_tool")}</option>}
          {step.tool && !tool && (
            <option value={step.tool}>{tr("workflows.non_nel_catalogo", { tool: step.tool })}</option>
          )}
          {names.map((x) => (
            <option key={x.name} value={x.name}>
              {x.name}
              {x.enabled ? "" : tr("workflows.disattivato")}
            </option>
          ))}
        </Select>
      </Field>

      <div className="step-section-head">
        <span className="field-label">{tr("workflows.argomenti")}</span>
        <Segmented
          label={tr("ui.mode_editor")}
          value={mode}
          onChange={switchMode}
          options={[
            { id: "visual", label: tr("ui.mode_visual") },
            { id: "json", label: tr("ui.mode_json") },
          ]}
        />
      </div>

      {mode === "visual" && parsedArgs !== null ? (
        <div className="stack">
          {paramDefs.length > 0 ? (
            <>
              {paramDefs.map((p) => (
                <ParamInput
                  key={p.name}
                  id={`st-${uid}-arg-${p.name}`}
                  param={p}
                  value={parsedArgs[p.name]}
                  before={before}
                  inputKeys={inputKeys}
                  inLoop={inLoop}
                  onChange={(v) => setParamValue(p.name, v)}
                />
              ))}
              {hasExtraKeys && <p className="faint text-xs">{tr("workflows.extra_args_preserved")}</p>}
            </>
          ) : (
            <GuidedObjectRows
              idPrefix={`st-${uid}-arg`}
              rows={freeRows}
              before={before}
              inputKeys={inputKeys}
              inLoop={inLoop}
              emptyText={tr("workflows.nessun_argomento")}
              addLabel={tr("workflows.aggiungi_argomento")}
              onChange={updateFreeRows}
            />
          )}
          {a.error && (
            <span className="field-error" role="alert">
              {a.error}
            </span>
          )}
          {a.hint}
        </div>
      ) : (
        <Field
          label={tr("workflows.argomenti_json")}
          htmlFor={`st-${uid}-args`}
          error={switchError ?? a.error}
          hint={
            a.hint ??
            (params.length ? (
              <>
                {trNode("workflows.parameters", {
                  chips: (
                    <>
                      {params.map((p) => (
                        <Chip
                          key={p.name}
                          title={p.required ? tr("workflows.param_required") : tr("workflows.param_optional")}
                        >
                          {p.name}
                          {p.required ? "*" : ""}
                        </Chip>
                      ))}
                    </>
                  ),
                })}
              </>
            ) : (
              tr("workflows.un_oggetto_json_puoi_usare")
            ))
          }
        >
          <Textarea
            id={`st-${uid}-args`}
            rows={4}
            className="mono"
            spellCheck={false}
            value={step.args}
            onChange={(e) => {
              setSwitchError(undefined);
              onChange({ ...step, args: e.target.value });
            }}
            aria-invalid={!!(switchError ?? a.error)}
          />
          <PlaceholderInsert
            targetId={`st-${uid}-args`}
            value={step.args}
            onChange={(v) => onChange({ ...step, args: v })}
            before={before}
            inputKeys={inputKeys}
            inLoop={inLoop}
            quoted
          />
        </Field>
      )}
    </>
  );
}

export function AgentFields({ step, uid, issues, catalog, before, inputKeys, inLoop, onChange }: Props<"agent">) {
  const known = catalog.agents.some((a) => a.id === step.agent);
  const n = note(issues, "agent");
  return (
    <>
      <Field
        label={tr("workflows.agente")}
        htmlFor={`st-${uid}-agent`}
        error={n.error}
        hint={n.hint ?? catalog.agents.find((a) => a.id === step.agent)?.description}
      >
        <Select
          id={`st-${uid}-agent`}
          value={step.agent}
          onChange={(e) => onChange({ ...step, agent: e.target.value })}
          aria-invalid={!!n.error}
        >
          {!step.agent && <option value="">{tr("workflows.scegli_un_agente")}</option>}
          {step.agent && !known && (
            <option value={step.agent}>{tr("workflows.non_esiste", { agent: step.agent })}</option>
          )}
          {catalog.agents.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
        </Select>
      </Field>
      <PromptField
        id={`st-${uid}-prompt`}
        label={tr("workflows.compito")}
        value={step.prompt}
        placeholder={tr("workflows.descrivi_cosa_deve_fare_l")}
        issues={issues}
        field="prompt"
        before={before}
        inputKeys={inputKeys}
        inLoop={inLoop}
        onChange={(prompt) => onChange({ ...step, prompt })}
      />
    </>
  );
}

export function TeamFields({ step, uid, issues, catalog, before, inputKeys, inLoop, onChange }: Props<"team">) {
  const known = catalog.teams.some((t) => t.id === step.team);
  const n = note(issues, "team");
  return (
    <>
      <Field
        label={tr("workflows.team")}
        htmlFor={`st-${uid}-team`}
        error={n.error}
        hint={n.hint ?? catalog.teams.find((t) => t.id === step.team)?.description}
      >
        <Select
          id={`st-${uid}-team`}
          value={step.team}
          onChange={(e) => onChange({ ...step, team: e.target.value })}
          aria-invalid={!!n.error}
        >
          {!step.team && <option value="">{tr("workflows.scegli_un_team")}</option>}
          {step.team && !known && (
            <option value={step.team}>{tr("workflows.non_esiste_2", { team: step.team })}</option>
          )}
          {catalog.teams.map((t) => (
            <option key={t.id} value={t.id}>
              {t.name}
            </option>
          ))}
        </Select>
      </Field>
      <PromptField
        id={`st-${uid}-prompt`}
        label={tr("workflows.compito")}
        value={step.prompt}
        placeholder={tr("workflows.descrivi_il_lavoro_del_team")}
        issues={issues}
        field="prompt"
        before={before}
        inputKeys={inputKeys}
        inLoop={inLoop}
        onChange={(prompt) => onChange({ ...step, prompt })}
      />
    </>
  );
}

export function LlmFields({ step, uid, issues, catalog, before, inputKeys, inLoop, onChange }: Props<"llm">) {
  const known = catalog.profiles.some((p) => p.id === step.profile);
  const n = note(issues, "profile");
  return (
    <>
      <Field label={tr("workflows.profilo_di_inferenza")} htmlFor={`st-${uid}-profile`} error={n.error} hint={n.hint}>
        <Select
          id={`st-${uid}-profile`}
          value={step.profile}
          onChange={(e) => onChange({ ...step, profile: e.target.value })}
          aria-invalid={!!n.error}
        >
          {!step.profile && <option value="">{tr("workflows.scegli_un_profilo")}</option>}
          {step.profile && !known && (
            <option value={step.profile}>{tr("workflows.non_esiste_3", { profile: step.profile })}</option>
          )}
          {catalog.profiles.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name} — {p.model || tr("workflows.nessun_modello")}
            </option>
          ))}
        </Select>
      </Field>
      <PromptField
        id={`st-${uid}-prompt`}
        label={tr("workflows.prompt")}
        value={step.prompt}
        placeholder={tr("workflows.una_sola_richiesta_al_modello")}
        issues={issues}
        field="prompt"
        before={before}
        inputKeys={inputKeys}
        inLoop={inLoop}
        onChange={(prompt) => onChange({ ...step, prompt })}
      />
    </>
  );
}

/** The text of an inline step (or list of steps) as JSON, with the check of what it says. */
function InlineJson({
  id,
  label,
  value,
  hint,
  rows,
  issues,
  field,
  extraError,
  onChange,
}: {
  id: string;
  label: string;
  value: string;
  hint: ReactNode;
  rows: number;
  issues: Issue[];
  field: string;
  extraError?: string;
  onChange: (v: string) => void;
}) {
  const n = note(issues, field);
  const error = extraError ?? n.error;
  return (
    <Field label={label} htmlFor={id} error={error} hint={n.hint ?? hint}>
      <Textarea
        id={id}
        rows={rows}
        className="mono"
        spellCheck={false}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        aria-invalid={!!error}
      />
    </Field>
  );
}

const KNOWN_INLINE_KEYS = new Set([
  "id",
  "kind",
  "tool",
  "args",
  "agent",
  "team",
  "profile",
  "prompt",
  "retry",
  "retry_delay_s",
  "timeout_s",
  "on_error",
]);

function mergeUnknownInlineKeys(original: WorkflowStep, updated: WorkflowStep): WorkflowStep {
  const extra: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(original as unknown as Record<string, unknown>)) {
    if (!KNOWN_INLINE_KEYS.has(k)) extra[k] = v;
  }
  return Object.keys(extra).length > 0 ? ({ ...extra, ...updated } as WorkflowStep) : updated;
}

const INLINE_STEP_META = STEP_KINDS.filter((k) => INLINE_KINDS.includes(k.kind));

/** Visual editor card for a single inline step (`tool`, `agent`, `team`, `llm`) inside `foreach` or `parallel`. */
function InlineStepCard({
  rawStep,
  uid,
  catalog,
  before,
  inputKeys,
  inLoop,
  rowControls,
  onChange,
}: {
  rawStep: WorkflowStep;
  uid: number;
  catalog: StepCatalog;
  before: StepDraft[];
  inputKeys: string[];
  inLoop?: boolean;
  rowControls?: ReactNode;
  onChange: (next: WorkflowStep) => void;
}) {
  const draft = stepToDraft(rawStep);
  const emit = (nextDraft: StepDraft) => onChange(mergeUnknownInlineKeys(rawStep, stepFromDraft(nextDraft)));
  const common = {
    uid,
    issues: [] as Issue[],
    catalog,
    before,
    inputKeys,
    others: [] as StepDraft[],
    inLoop,
    onChange: emit,
  };

  return (
    <div className="nested-step-card">
      <div className="nested-step-head">
        <Field label={tr("workflows.tipo_passo_interno")} htmlFor={`st-${uid}-ikind`}>
          <Select
            id={`st-${uid}-ikind`}
            value={draft.kind}
            onChange={(e) => {
              const nextKind = e.target.value as StepKind;
              const defaults = {
                tool: catalog.tools[0]?.name,
                agent: catalog.agents[0]?.id,
                team: catalog.teams[0]?.id,
                profile: catalog.profiles[0]?.id,
              };
              emit(changeKind(draft, nextKind, [], defaults));
            }}
          >
            {INLINE_STEP_META.map((k) => (
              <option key={k.kind} value={k.kind}>
                {k.label}
              </option>
            ))}
          </Select>
        </Field>
        <Field label={tr("workflows.id_passo_interno")} htmlFor={`st-${uid}-iid`}>
          <Input id={`st-${uid}-iid`} mono value={draft.id} onChange={(e) => emit({ ...draft, id: e.target.value })} />
        </Field>
        {rowControls}
      </div>

      {draft.kind === "tool" && <ToolFields {...common} step={draft} />}
      {draft.kind === "agent" && <AgentFields {...common} step={draft} />}
      {draft.kind === "team" && <TeamFields {...common} step={draft} />}
      {draft.kind === "llm" && <LlmFields {...common} step={draft} />}
      {hasOptions(draft) && (
        <OptionsFields uid={uid} issues={[]} opts={draft.opts} onChange={(opts) => emit({ ...draft, opts })} />
      )}
    </div>
  );
}

export function ForeachFields({ step, uid, issues, catalog, before, inputKeys, onChange }: Props<"foreach">) {
  const p = note(issues, "parallel");
  const bodyIssues = issues.filter((i) => i.field === "body");
  const parsed = parseInline(step.body, false);
  const [mode, setMode] = useState<Mode>(() => (parsed.ok ? "visual" : "json"));
  const [switchError, setSwitchError] = useState<string | undefined>();

  const switchMode = (nextMode: Mode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setSwitchError(undefined);
      setMode("json");
      return;
    }
    const check = parseInline(step.body, false);
    if (!check.ok) {
      setSwitchError(check.error);
      return;
    }
    setSwitchError(undefined);
    setMode("visual");
  };

  return (
    <>
      <PromptField
        id={`st-${uid}-items`}
        label={tr("workflows.elenco_da_scorrere")}
        value={step.items}
        rows={2}
        placeholder="{{steps.scan.output}}"
        issues={issues}
        field="items"
        before={before}
        inputKeys={inputKeys}
        onChange={(items) => onChange({ ...step, items })}
      />
      <p className="faint text-xs">{tr("workflows.un_array_json_anche_in")}</p>
      <Field
        label={tr("workflows.voci_alla_volta")}
        htmlFor={`st-${uid}-parallel`}
        error={p.error}
        hint={`1–${FOREACH_MAX_PARALLEL}`}
      >
        <Input
          id={`st-${uid}-parallel`}
          type="number"
          min={1}
          max={FOREACH_MAX_PARALLEL}
          value={step.parallel ?? ""}
          placeholder="1"
          onChange={(e) =>
            onChange({ ...step, parallel: e.target.value.trim() === "" ? undefined : Number(e.target.value) })
          }
          aria-invalid={!!p.error}
        />
      </Field>

      <div className="step-section-head">
        <span className="field-label">{tr("workflows.passo_da_ripetere")}</span>
        <Segmented
          label={tr("ui.mode_editor")}
          value={mode}
          onChange={switchMode}
          options={[
            { id: "visual", label: tr("ui.mode_visual") },
            { id: "json", label: tr("ui.mode_json") },
          ]}
        />
      </div>

      {mode === "visual" && parsed.ok ? (
        <div className="stack">
          <InlineStepCard
            rawStep={parsed.steps[0]}
            uid={uid * 100 + 1}
            catalog={catalog}
            before={before}
            inputKeys={inputKeys}
            inLoop
            onChange={(next) => onChange({ ...step, body: inlineJson(next) })}
          />
          {bodyIssues.map((iss) => (
            <p
              key={iss.message}
              className={iss.level === "error" ? "field-error" : "row-warn"}
              role={iss.level === "error" ? "alert" : undefined}
            >
              {iss.message}
            </p>
          ))}
        </div>
      ) : (
        <InlineJson
          id={`st-${uid}-body`}
          label={tr("workflows.passo_da_ripetere_json")}
          value={step.body}
          rows={7}
          issues={issues}
          field="body"
          extraError={switchError}
          onChange={(body) => {
            setSwitchError(undefined);
            onChange({ ...step, body });
          }}
          hint={
            <>
              {trNode("workflows.foreach_hint", {
                tool: <code>tool</code>,
                agent: <code>agent</code>,
                llm: <code>llm</code>,
                item: <code>{"{{item}}"}</code>,
                itemField: <code>{`{{item.${tr("workflows.example_field")}}}`}</code>,
                index: <code>{"{{index}}"}</code>,
              })}
            </>
          }
        />
      )}
    </>
  );
}

export function ParallelFields({ step, uid, issues, catalog, before, inputKeys, onChange }: Props<"parallel">) {
  const stepIssues = issues.filter((i) => i.field === "steps");
  const parsed = parseInline(step.steps, true);
  const [mode, setMode] = useState<Mode>(() => (parsed.ok ? "visual" : "json"));
  const [switchError, setSwitchError] = useState<string | undefined>();

  const switchMode = (nextMode: Mode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setSwitchError(undefined);
      setMode("json");
      return;
    }
    const check = parseInline(step.steps, true);
    if (!check.ok) {
      setSwitchError(check.error);
      return;
    }
    setSwitchError(undefined);
    setMode("visual");
  };

  const updateList = (nextSteps: WorkflowStep[]) => onChange({ ...step, steps: inlineJson(nextSteps) });

  const addBranch = () => {
    const current = parsed.ok ? parsed.steps : [];
    const draft = newStep(
      "llm",
      current.map((s) => ({ id: s.id }) as StepDraft),
      { profile: catalog.profiles[0]?.id },
    );
    const id = freshStepId(
      "llm",
      current.map((s) => ({ id: s.id })),
    );
    updateList([...current, stepFromDraft({ ...draft, id })]);
  };

  const moveBranch = (index: number, delta: -1 | 1) => {
    if (!parsed.ok) return;
    const target = index + delta;
    if (target < 0 || target >= parsed.steps.length) return;
    const next = [...parsed.steps];
    [next[index], next[target]] = [next[target], next[index]];
    updateList(next);
  };

  return (
    <div className="stack">
      <div className="step-section-head">
        <span className="field-label">{tr("workflows.passi_in_parallelo")}</span>
        <Segmented
          label={tr("ui.mode_editor")}
          value={mode}
          onChange={switchMode}
          options={[
            { id: "visual", label: tr("ui.mode_visual") },
            { id: "json", label: tr("ui.mode_json") },
          ]}
        />
      </div>

      {mode === "visual" && parsed.ok ? (
        <div className="stack">
          <ol className="nested-step-list">
            {parsed.steps.map((inner, idx) => (
              <li key={`${inner.id}-${idx}`}>
                <InlineStepCard
                  rawStep={inner}
                  uid={uid * 100 + idx + 1}
                  catalog={catalog}
                  before={before}
                  inputKeys={inputKeys}
                  rowControls={
                    <RowControls
                      index={idx}
                      count={parsed.steps.length}
                      noun={tr("workflows.ramo_parallelo", { n: idx + 1 })}
                      onMove={(d) => moveBranch(idx, d)}
                      onRemove={() => updateList(parsed.steps.filter((_, i) => i !== idx))}
                    />
                  }
                  onChange={(next) => updateList(parsed.steps.map((cur, i) => (i === idx ? next : cur)))}
                />
              </li>
            ))}
          </ol>
          <div>
            <Button size="sm" icon="plus" onClick={addBranch}>
              {tr("workflows.aggiungi_ramo")}
            </Button>
          </div>
          {stepIssues.map((iss) => (
            <p
              key={iss.message}
              className={iss.level === "error" ? "field-error" : "row-warn"}
              role={iss.level === "error" ? "alert" : undefined}
            >
              {iss.message}
            </p>
          ))}
        </div>
      ) : (
        <InlineJson
          id={`st-${uid}-steps`}
          label={tr("workflows.passi_da_eseguire_insieme_json")}
          value={step.steps}
          rows={10}
          issues={issues}
          field="steps"
          extraError={switchError}
          onChange={(steps) => {
            setSwitchError(undefined);
            onChange({ ...step, steps });
          }}
          hint={
            <>
              {trNode("workflows.parallel_hint", {
                tool: <code>tool</code>,
                agent: <code>agent</code>,
                llm: <code>llm</code>,
                output: <code>{"{{steps.<id>.output}}"}</code>,
              })}
            </>
          }
        />
      )}
    </div>
  );
}

export function WorkflowFields({ step, uid, issues, catalog, before, inputKeys, onChange }: Props<"workflow">) {
  const known = catalog.workflows.some((w) => w.id === step.workflow);
  const n = note(issues, "workflow");
  const i = note(issues, "inputs");
  const parsedInputs = parseArgs(step.inputs);

  const [mode, setMode] = useState<Mode>(() => (parsedInputs !== null ? "visual" : "json"));
  const [switchError, setSwitchError] = useState<string | undefined>();
  const [rows, setRows] = useState<ObjRow[]>(() => (parsedInputs ? objectToRows(parsedInputs) : []));

  const switchMode = (nextMode: Mode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setSwitchError(undefined);
      setMode("json");
      return;
    }
    const check = parseArgs(step.inputs);
    if (check === null) {
      setSwitchError(tr("workflows.json_switch_error"));
      return;
    }
    setRows(objectToRows(check));
    setSwitchError(undefined);
    setMode("visual");
  };

  const updateRows = (nextRows: ObjRow[]) => {
    setRows(nextRows);
    onChange({ ...step, inputs: pretty(rowsToObject(nextRows)) });
  };

  return (
    <>
      <Field
        label={tr("workflows.workflow_da_avviare")}
        htmlFor={`st-${uid}-workflow`}
        error={n.error}
        hint={n.hint ?? tr("workflows.anche_un_workflow_disattivato_l")}
      >
        <Select
          id={`st-${uid}-workflow`}
          value={step.workflow}
          onChange={(e) => onChange({ ...step, workflow: e.target.value })}
          aria-invalid={!!n.error}
        >
          {!step.workflow && <option value="">{tr("workflows.scegli_un_workflow")}</option>}
          {step.workflow && !known && (
            <option value={step.workflow}>{tr("workflows.non_esiste_4", { workflow: step.workflow })}</option>
          )}
          {catalog.workflows.map((w) => (
            <option key={w.id} value={w.id}>
              {w.name}
            </option>
          ))}
        </Select>
      </Field>

      <div className="step-section-head">
        <span className="field-label">{tr("workflows.input_sotto_workflow")}</span>
        <Segmented
          label={tr("ui.mode_editor")}
          value={mode}
          onChange={switchMode}
          options={[
            { id: "visual", label: tr("ui.mode_visual") },
            { id: "json", label: tr("ui.mode_json") },
          ]}
        />
      </div>

      {mode === "visual" && parsedInputs !== null ? (
        <div className="stack">
          <GuidedObjectRows
            idPrefix={`st-${uid}-wf-in`}
            rows={rows}
            before={before}
            inputKeys={inputKeys}
            emptyText={tr("workflows.nessun_argomento")}
            addLabel={tr("workflows.aggiungi_argomento")}
            onChange={updateRows}
          />
          {i.error && (
            <span className="field-error" role="alert">
              {i.error}
            </span>
          )}
          {i.hint}
        </div>
      ) : (
        <Field
          label={tr("workflows.input_json")}
          htmlFor={`st-${uid}-inputs`}
          error={switchError ?? i.error}
          hint={i.hint ?? tr("workflows.un_oggetto_json_i_valori")}
        >
          <Textarea
            id={`st-${uid}-inputs`}
            rows={4}
            className="mono"
            spellCheck={false}
            value={step.inputs}
            onChange={(e) => {
              setSwitchError(undefined);
              onChange({ ...step, inputs: e.target.value });
            }}
            aria-invalid={!!(switchError ?? i.error)}
          />
          <PlaceholderInsert
            targetId={`st-${uid}-inputs`}
            value={step.inputs}
            onChange={(v) => onChange({ ...step, inputs: v })}
            before={before}
            inputKeys={inputKeys}
            quoted
          />
        </Field>
      )}
    </>
  );
}

export function ApprovalFields({ step, uid, issues, before, inputKeys, onChange }: Props<"approval">) {
  const t = note(issues, "timeout_s");
  return (
    <>
      <PromptField
        id={`st-${uid}-message`}
        label={tr("workflows.domanda_per_te")}
        value={step.message}
        rows={2}
        placeholder={tr("workflows.sposto_i_file_come_proposto")}
        issues={issues}
        field="message"
        before={before}
        inputKeys={inputKeys}
        onChange={(message) => onChange({ ...step, message })}
      />
      <div className="step-options-grid">
        <Field
          label={tr("workflows.attendi_al_massimo_s")}
          htmlFor={`st-${uid}-wait`}
          error={t.error}
          hint={tr("workflows.vuoto_aspetta_senza_limite")}
        >
          <Input
            id={`st-${uid}-wait`}
            type="number"
            min={1}
            max={OPTION_LIMITS.timeout}
            value={step.timeout_s ?? ""}
            onChange={(e) =>
              onChange({ ...step, timeout_s: e.target.value.trim() === "" ? undefined : Number(e.target.value) })
            }
            aria-invalid={!!t.error}
          />
        </Field>
        {step.timeout_s !== undefined && (
          <Field label={tr("workflows.se_nessuno_risponde")} htmlFor={`st-${uid}-default`}>
            <Select
              id={`st-${uid}-default`}
              value={step.default ?? "deny"}
              onChange={(e) => onChange({ ...step, default: e.target.value === "allow" ? "allow" : undefined })}
            >
              <option value="deny">{tr("workflows.rifiuta_il_workflow_finisce")}</option>
              <option value="allow">{tr("workflows.approva_e_prosegui")}</option>
            </Select>
          </Field>
        )}
      </div>
    </>
  );
}

function Targets({
  legend,
  value,
  others,
  onToggle,
  invalid,
  describedBy,
}: {
  legend: string;
  value: string[];
  others: StepDraft[];
  onToggle: (id: string, on: boolean) => void;
  invalid?: boolean;
  describedBy?: string;
}) {
  return (
    <FieldGroup legend={legend} className="targets" invalid={invalid} aria-describedby={describedBy}>
      {others.length === 0 ? (
        <span className="faint text-sm">{tr("workflows.aggiungi_altri_passi_per_sceglierli")}</span>
      ) : (
        <div className="chips">
          {others.map((o) => (
            <button
              key={o.id}
              type="button"
              className={`chip chip-btn ${value.includes(o.id) ? "hot" : ""}`}
              aria-pressed={value.includes(o.id)}
              onClick={() => onToggle(o.id, !value.includes(o.id))}
            >
              {o.id}
            </button>
          ))}
        </div>
      )}
    </FieldGroup>
  );
}

export function ConditionFields({ step, uid, issues, before, inputKeys, others, onChange }: Props<"condition">) {
  const n = note(issues, "if");
  const branchIssues = issues.filter((i) => i.field === "then");
  const branchErrors = branchIssues.filter((i) => i.level === "error").map((i) => i.message);
  const branchWarns = branchIssues.filter((i) => i.level === "warn").map((i) => i.message);
  const branchErrId = branchErrors.length > 0 ? `st-${uid}-branch-err` : undefined;
  const branchWarnId = branchWarns.length > 0 ? `st-${uid}-branch-warn` : undefined;
  const branchDescribedBy = mergeDescribedBy(branchErrId, branchWarnId);
  const toggle = (which: "then" | "else", id: string, on: boolean) => {
    const other = which === "then" ? "else" : "then";
    onChange({
      ...step,
      [which]: on ? [...step[which], id] : step[which].filter((x) => x !== id),
      [other]: step[other].filter((x) => x !== id),
    });
  };
  return (
    <>
      <Field
        label={tr("workflows.espressione")}
        htmlFor={`st-${uid}-if`}
        error={n.error}
        hint={
          n.hint ?? (
            <>
              {trNode("workflows.forme_ammesse_oppure_un_valore", {
                code: <code>A contains B</code>,
                code2: <code>A == B</code>,
                code3: <code>A != B</code>,
                code4: <code>not A</code>,
              })}
            </>
          )
        }
      >
        <Input
          id={`st-${uid}-if`}
          mono
          value={step.if}
          onChange={(e) => onChange({ ...step, if: e.target.value })}
          placeholder="{{steps.scan.output}} contains pdf"
          aria-invalid={!!n.error}
          spellCheck={false}
        />
        <PlaceholderInsert
          targetId={`st-${uid}-if`}
          value={step.if}
          onChange={(v) => onChange({ ...step, if: v })}
          before={before}
          inputKeys={inputKeys}
        />
      </Field>
      <div className="targets-grid">
        <Targets
          legend={tr("workflows.se_vero_esegui")}
          value={step.then}
          others={others}
          invalid={branchErrors.length > 0}
          describedBy={branchDescribedBy}
          onToggle={(id, on) => toggle("then", id, on)}
        />
        <Targets
          legend={tr("workflows.altrimenti_esegui")}
          value={step.else}
          others={others}
          invalid={branchErrors.length > 0}
          describedBy={branchDescribedBy}
          onToggle={(id, on) => toggle("else", id, on)}
        />
      </div>
      <p className="faint text-xs">{tr("workflows.i_passi_non_scelti_vengono")}</p>
      {branchErrors.length > 0 && <FieldError id={branchErrId} message={branchErrors} />}
      {branchWarns.length > 0 && <FieldError id={branchWarnId} message={branchWarns} tone="warn" />}
    </>
  );
}

/** Retry, time limit and what to do when the step fails; closed unless something is set. */
export function OptionsFields({
  opts,
  uid,
  issues,
  onChange,
}: {
  opts?: StepOptions;
  uid: number;
  issues: Issue[];
  onChange: (next?: StepOptions) => void;
}) {
  const o = opts ?? {};
  const set = (patch: StepOptions) => onChange({ ...o, ...patch });
  const num = (v: string): number | undefined => (v.trim() === "" ? undefined : Number(v));
  const err = (field: string) => note(issues, field).error;
  return (
    <details className="step-options" open={!!cleanOptions(opts) || undefined}>
      <summary className="muted text-sm">{tr("workflows.tentativi_limite_di_tempo_ed")}</summary>
      <div className="step-options-grid">
        <Field
          label={tr("workflows.nuovi_tentativi")}
          htmlFor={`st-${uid}-retry`}
          error={err("retry")}
          hint={`0–${OPTION_LIMITS.retry}`}
        >
          <Input
            id={`st-${uid}-retry`}
            type="number"
            min={0}
            max={OPTION_LIMITS.retry}
            value={o.retry ?? ""}
            placeholder="0"
            onChange={(e) => set({ retry: num(e.target.value) })}
            aria-invalid={!!err("retry")}
          />
        </Field>
        <Field
          label={tr("workflows.attesa_tra_i_tentativi_s")}
          htmlFor={`st-${uid}-delay`}
          error={err("retry_delay_s")}
          hint={`0–${OPTION_LIMITS.retryDelay}`}
        >
          <Input
            id={`st-${uid}-delay`}
            type="number"
            min={0}
            max={OPTION_LIMITS.retryDelay}
            value={o.retry_delay_s ?? ""}
            placeholder={String(DEFAULT_RETRY_DELAY_S)}
            onChange={(e) => set({ retry_delay_s: num(e.target.value) })}
            aria-invalid={!!err("retry_delay_s")}
          />
        </Field>
        <Field
          label={tr("workflows.limite_di_tempo_s")}
          htmlFor={`st-${uid}-timeout`}
          error={err("timeout_s")}
          hint={tr("workflows.per_ogni_tentativo_vuoto_nessun")}
        >
          <Input
            id={`st-${uid}-timeout`}
            type="number"
            min={1}
            max={OPTION_LIMITS.timeout}
            value={o.timeout_s ?? ""}
            onChange={(e) => set({ timeout_s: num(e.target.value) })}
            aria-invalid={!!err("timeout_s")}
          />
        </Field>
        <Field
          label={tr("workflows.se_il_passo_fallisce")}
          htmlFor={`st-${uid}-onerror`}
          hint={tr("workflows.on_error_hint", { placeholder: "{{steps.<id>.error}}" })}
        >
          <Select
            id={`st-${uid}-onerror`}
            value={o.on_error ?? "fail"}
            onChange={(e) => set({ on_error: e.target.value === "continue" ? "continue" : "fail" })}
          >
            <option value="fail">{tr("workflows.ferma_il_workflow")}</option>
            <option value="continue">{tr("workflows.prosegui_con_i_passi_successivi")}</option>
          </Select>
        </Field>
      </div>
    </details>
  );
}
