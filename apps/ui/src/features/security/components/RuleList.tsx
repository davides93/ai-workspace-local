import { type Ref, useEffect } from "react";
import type { PolicyAction, PolicyRule, ToolInfo } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import type { Keyed } from "../../../shared/lib/keyedList";
import { Field, FieldError, Input, Pill, RowControls, Select, ToolCombobox } from "../../../shared/ui";
import { ACTION_LABEL, type RuleIssue } from "../model/policy";
export type RuleMark = "winner" | "match";

const ACTIONS: PolicyAction[] = ["allow", "ask", "deny"];

/** Rules as editable rows: position, tool glob, pattern glob, action and the reorder/remove buttons. */
export function RuleList({
  rows,
  issues,
  marks,
  tools = [],
  onChange,
  onMove,
  onRemove,
  focusUid,
  listRef,
}: {
  rows: Keyed<PolicyRule>[];
  issues: RuleIssue[];
  /** Rows highlighted by the rule tester, by position. */
  marks: Map<number, RuleMark>;
  tools?: ToolInfo[];
  onChange: (uid: number, patch: Partial<PolicyRule>) => void;
  onMove: (uid: number, delta: -1 | 1) => void;
  onRemove: (uid: number, index: number) => void;
  /** Row just added: its tool field takes the focus. */
  focusUid: number | null;
  listRef?: Ref<HTMLOListElement>;
}) {
  useEffect(() => {
    if (focusUid !== null) document.getElementById(`rule-tool-${focusUid}`)?.focus();
  }, [focusUid]);

  return (
    <ol ref={listRef} className="rule-list" aria-label={t("security.regole_di_policy")}>
      {rows.map(({ uid, value: r }, i) => {
        const mark = marks.get(i);
        const mine = issues.filter((x) => x.index === i);
        const toolError = mine.find((x) => x.level === "error" && x.field === "tool")?.message;
        const patternError = mine.find((x) => x.level === "error" && x.field === "pattern")?.message;
        const actionError = mine.find((x) => x.level === "error" && x.field === "action")?.message;
        const rowErrors = mine.filter((x) => x.level === "error" && !x.field).map((x) => x.message);
        const rowWarns = mine.filter((x) => x.level === "warn").map((x) => x.message);
        const n = i + 1;
        return (
          <li key={uid} className="rule-row" data-action={r.action} data-mark={mark}>
            <span className="rule-n" aria-hidden="true">
              {n}
            </span>
            <Field
              label={t("security.tool_della_regola", { n })}
              htmlFor={`rule-tool-${uid}`}
              error={toolError}
              className="rule-tool"
            >
              <ToolCombobox
                id={`rule-tool-${uid}`}
                tools={tools}
                placeholder={t("security.shell_mcp_github")}
                value={r.tool}
                onChange={(tool) => onChange(uid, { tool })}
              />
            </Field>
            <Field
              label={t("security.pattern_della_regola", { n })}
              htmlFor={`rule-pat-${uid}`}
              error={patternError}
              className="rule-pattern"
            >
              <Input
                id={`rule-pat-${uid}`}
                mono
                placeholder={t("security.qualsiasi_git_status_workspace")}
                value={r.pattern ?? ""}
                onChange={(e) => onChange(uid, { pattern: e.target.value })}
              />
            </Field>
            <Field
              label={t("security.azione_della_regola", { n })}
              htmlFor={`rule-act-${uid}`}
              error={actionError}
              className="rule-action"
            >
              <Select
                id={`rule-act-${uid}`}
                value={r.action}
                onChange={(e) => onChange(uid, { action: e.target.value as PolicyAction })}
              >
                {ACTIONS.map((a) => (
                  <option key={a} value={a}>
                    {ACTION_LABEL[a]}
                  </option>
                ))}
              </Select>
            </Field>
            <div className="rule-buttons">
              {mark && (
                <Pill tone={mark === "winner" ? "run" : "neutral"}>
                  {mark === "winner" ? t("security.decide") : t("security.combacia")}
                </Pill>
              )}
              <RowControls
                index={i}
                count={rows.length}
                noun={t("security.la_regola", { n })}
                onMove={(d) => onMove(uid, d)}
                onRemove={() => onRemove(uid, i)}
              />
            </div>
            {rowErrors.length > 0 && <FieldError id={`rule-${uid}-err`} message={rowErrors} className="rule-issues" />}
            {rowWarns.length > 0 && (
              <FieldError id={`rule-${uid}-warn`} message={rowWarns} tone="warn" className="rule-issues" />
            )}
          </li>
        );
      })}
    </ol>
  );
}
