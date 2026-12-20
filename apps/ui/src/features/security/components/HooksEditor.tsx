import { useEffect, useMemo, useState } from "react";
import type { HookConfig, HookEvent } from "../../../shared/api/types";
import { t, tNode } from "../../../shared/i18n";
import { type Keyed, keyed, keyedOne, moveRow, unkeyed } from "../../../shared/lib/keyedList";
import { useDraft } from "../../../shared/lib/useDraft";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";
import { useUnsavedGuard } from "../../../shared/lib/useUnsavedGuard";
import {
  Button,
  EmptyState,
  Field,
  FieldError,
  Icon,
  Input,
  Panel,
  QueryState,
  RowControls,
  SaveBar,
  Select,
  ToolCombobox,
  UnsavedChangesDialog,
} from "../../../shared/ui";
import { useHooks, useSetHooks, useToolList } from "../api";
import { globProblem } from "../model/glob";
import { blankHook, checkHooks, HOOK_EVENTS, hookEvent, normalizeHooks } from "../model/hooks";
/** Shell commands run on lifecycle events; exit code 2 blocks the action. */
export function HooksEditor() {
  const hooks = useHooks();
  const tools = useToolList();
  const save = useSetHooks();
  const [focusUid, setFocusUid] = useState<number | null>(null);
  const { draft, setDraft, dirty, reset } = useDraft<HookConfig[], Keyed<HookConfig>[]>({
    saved: hooks.data?.hooks,
    fromSaved: keyed,
    toSaved: unkeyed,
    normalize: normalizeHooks,
  });
  const rows = useMemo(() => draft ?? [], [draft]);
  const { listRef, fallbackRef, markRemoved } = useListRemovalFocus<HTMLOListElement, HTMLButtonElement>(rows.length);
  const guard = useUnsavedGuard(dirty, { onDiscard: reset });
  const issues = useMemo(() => checkHooks(unkeyed(rows), globProblem), [rows]);
  const hasError = issues.some((i) => i.level === "error");

  useEffect(() => {
    if (focusUid !== null) document.getElementById(`hook-event-${focusUid}`)?.focus();
  }, [focusUid]);

  const add = () => {
    const row = keyedOne(blankHook());
    setDraft((r) => [...r, row]);
    setFocusUid(row.uid);
  };
  const change = (uid: number, patch: Partial<HookConfig>) =>
    setDraft((r) => r.map((x) => (x.uid === uid ? { ...x, value: { ...x.value, ...patch } } : x)));
  const submit = async (): Promise<boolean> => {
    try {
      await save.mutateAsync(normalizeHooks(unkeyed(rows)));
      return true;
    } catch {
      return false;
    }
  };

  return (
    <QueryState query={hooks}>
      {() => (
        <div className="stack stack-lg">
          <Panel className="caution" title={t("security.gli_hook_eseguono_comandi_sul")} icon="alert">
            <p className="text-sm">{t("security.ogni_hook_e_un_comando")}</p>
            <ul className="how-list text-sm">
              <li>{tNode("security.il_comando_riceve_l_evento", { code: <code>2</code> })}</li>
              <li>{t("security.se_il_comando_non_parte")}</li>
              <li>{t("security.gli_hook_dello_stesso_evento")}</li>
            </ul>
          </Panel>

          {rows.length === 0 ? (
            <EmptyState
              icon="terminal"
              title={t("security.nessun_hook")}
              description={t("security.un_hook_esegue_un_comando")}
              action={
                <Button ref={fallbackRef} variant="primary" icon="plus" onClick={add}>
                  {t("security.aggiungi_un_hook")}
                </Button>
              }
            />
          ) : (
            <div className="stack">
              <ol ref={listRef} className="hook-list" aria-label={t("security.hook")}>
                {rows.map(({ uid, value: h }, i) => {
                  const info = hookEvent(h.event);
                  const n = i + 1;
                  const mine = issues.filter((x) => x.index === i);
                  const eventError = mine.find((x) => x.level === "error" && x.field === "event")?.message;
                  const matcherError = mine.find((x) => x.level === "error" && x.field === "matcher")?.message;
                  const timeoutError = mine.find((x) => x.level === "error" && x.field === "timeout_s")?.message;
                  const commandError = mine.find((x) => x.level === "error" && x.field === "command")?.message;
                  const rowErrors = mine.filter((x) => x.level === "error" && !x.field).map((x) => x.message);
                  const rowWarns = mine.filter((x) => x.level === "warn").map((x) => x.message);
                  return (
                    <li key={uid} className="hook-row">
                      <span className="rule-n" aria-hidden="true">
                        {n}
                      </span>
                      <Field
                        label={t("security.evento_dell_hook", { n })}
                        htmlFor={`hook-event-${uid}`}
                        error={eventError}
                        className="hook-event"
                      >
                        <Select
                          id={`hook-event-${uid}`}
                          value={h.event}
                          onChange={(e) => change(uid, { event: e.target.value as HookEvent })}
                        >
                          {HOOK_EVENTS.map((e) => (
                            <option key={e.id} value={e.id}>
                              {e.label}
                              {e.active ? "" : t("security.non_ancora_attivo")}
                            </option>
                          ))}
                        </Select>
                      </Field>
                      <Field
                        label={t("security.filtro_sul_tool_dell_hook", { n })}
                        htmlFor={`hook-matcher-${uid}`}
                        error={matcherError}
                        className="hook-matcher"
                      >
                        <ToolCombobox
                          id={`hook-matcher-${uid}`}
                          tools={tools.data ?? []}
                          disabled={!info?.tools}
                          placeholder={info?.tools ? t("security.tutti_shell_write") : t("security.non_si_applica")}
                          value={info?.tools ? (h.matcher ?? "") : ""}
                          onChange={(matcher) => change(uid, { matcher })}
                        />
                      </Field>
                      <Field
                        label={t("security.timeout_in_secondi_dell_hook", { n })}
                        htmlFor={`hook-timeout-${uid}`}
                        error={timeoutError}
                        className="hook-timeout"
                      >
                        <Input
                          id={`hook-timeout-${uid}`}
                          className="num"
                          type="number"
                          min={1}
                          max={600}
                          value={Number.isNaN(h.timeout_s) ? "" : h.timeout_s}
                          onChange={(e) =>
                            change(uid, { timeout_s: e.target.value === "" ? Number.NaN : Number(e.target.value) })
                          }
                        />
                      </Field>
                      <div className="rule-buttons">
                        <RowControls
                          index={i}
                          count={rows.length}
                          noun={t("security.l_hook", { n })}
                          onMove={(d) => setDraft((r) => moveRow(r, uid, d))}
                          onRemove={() => {
                            markRemoved(i);
                            setDraft((r) => r.filter((x) => x.uid !== uid));
                          }}
                        />
                      </div>
                      <Field
                        label={t("security.comando_dell_hook", { n })}
                        htmlFor={`hook-command-${uid}`}
                        error={commandError}
                        className="hook-command"
                      >
                        <Input
                          id={`hook-command-${uid}`}
                          mono
                          placeholder="./.aiw/hooks/check.sh"
                          value={h.command}
                          onChange={(e) => change(uid, { command: e.target.value })}
                          autoComplete="off"
                          spellCheck={false}
                        />
                      </Field>
                      {info && (
                        <p className="hook-info text-xs faint">
                          <Icon name="info" size={12} />{" "}
                          {tNode("security.hook_receives", { stdin: <code>{info.stdin}</code> })} {info.can}
                        </p>
                      )}
                      {rowErrors.length > 0 && (
                        <FieldError id={`hook-${uid}-err`} message={rowErrors} className="rule-issues" />
                      )}
                      {rowWarns.length > 0 && (
                        <FieldError id={`hook-${uid}-warn`} message={rowWarns} tone="warn" className="rule-issues" />
                      )}
                    </li>
                  );
                })}
              </ol>
              <div>
                <Button icon="plus" onClick={add}>
                  {t("security.aggiungi_hook")}
                </Button>
              </div>
            </div>
          )}

          <SaveBar
            dirty={dirty}
            saving={save.isPending}
            canSave={!hasError}
            blocker={t("security.correggi_gli_hook_evidenziati")}
            saveLabel={t("security.salva_hook")}
            onSave={() => void submit()}
            onDiscard={reset}
          />
          <UnsavedChangesDialog
            guard={guard}
            subject={t("security.gli_hook")}
            onSave={submit}
            saving={save.isPending}
            canSave={!hasError}
          />
        </div>
      )}
    </QueryState>
  );
}
