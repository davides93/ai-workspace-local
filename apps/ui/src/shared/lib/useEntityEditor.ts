import { type Dispatch, type SetStateAction, useCallback, useMemo, useState } from "react";
import { useDraft } from "./useDraft";
import { type UnsavedGuard, useUnsavedGuard } from "./useUnsavedGuard";
import { hasErrors, type ValidationIssue } from "./validation";

export interface EntityEditorOptions<E extends { id: string }, I extends ValidationIssue, S = E, D = S> {
  /** Loaded list of entities from the query (`undefined` while still loading). */
  data: readonly E[] | undefined;
  /** Route id of the entity being edited, or `newId` when creating a new one. */
  id: string;
  /** Reserved route segment indicating a new entity (e.g. `"new"`). */
  newId: string;
  /** Optional `?from=` entity id used to prefill a duplicate. */
  from?: string;
  /** Builds a blank entity when creating from scratch. */
  blank: (list: readonly E[]) => E;
  /** Builds a duplicate entity from `source` when `?from=` matches an existing item. */
  duplicate: (source: E, list: readonly E[]) => E;
  /** Converts the resolved entity into the base value tracked by `useDraft` (defaults to identity). */
  toDraftBase?: (entity: E) => S;
  /** Builds the editable draft from the draft base (defaults to `structuredClone`). */
  fromSaved?: (saved: S) => D;
  /** Converts the editable draft back to the comparable draft base (defaults to identity). */
  toSaved?: (draft: D) => S;
  /** Normalizes the draft base before dirty comparison. */
  normalize?: (saved: S) => S;
  /** Optional predicate telling `useUnsavedGuard` which hash transitions stay inside the form. */
  keep?: (from: string, to: string) => boolean;
  /** Validates the current draft and returns its issues. */
  validate: (draft: D) => I[];
  /**
   * Controls how `shown` suppresses issues on untouched new forms (`isNew && !dirty`).
   * When `false` (default), all issues are hidden; when `true`, warnings remain visible.
   */
  showNewWarnings?: boolean;
  /** Persists the current draft and returns the saved entity (with its final `id`). */
  onSave: (draft: D, saved: E) => Promise<E>;
  /** Deletes the entity by id and invokes `onSuccess` when the deletion succeeds. */
  onDelete: (id: string, onSuccess: () => void) => void;
  /** Optional reset callback for the delete mutation when the confirm dialog is dismissed. */
  onDeleteReset?: () => void;
  /** Route path for a saved entity (navigated to after creating a new one). */
  itemPath: (id: string) => string;
  /** Route path of the entity list (navigated to with `replace: true` after deleting). */
  listPath: string;
}

export interface EntityEditorState<E extends { id: string }, I extends ValidationIssue, D = E> {
  isNew: boolean;
  list: readonly E[];
  scope: string;
  saved: E | undefined;
  draft: D | null;
  setDraft: Dispatch<SetStateAction<D>>;
  dirty: boolean;
  stale: boolean;
  schemaError: string | null;
  setSchemaError: Dispatch<SetStateAction<string | null>>;
  schemaKey: number;
  discard: () => void;
  guard: UnsavedGuard;
  issues: I[];
  shown: I[];
  canSave: boolean;
  confirmDelete: boolean;
  setConfirmDelete: Dispatch<SetStateAction<boolean>>;
  cancelDelete: () => void;
  submit: () => Promise<boolean>;
  remove: () => void;
}

const clone = <T>(v: T): T => structuredClone(v);
const identity = <T>(v: T): T => v;

/**
 * Headless lifecycle hook shared by configuration entity editors (`agents`, `teams`, `workflows`).
 * Composes `useDraft` and `useUnsavedGuard` to handle saved/duplicate/blank resolution, schema-error
 * discard remounting, untouched-form issue suppression, save/delete flows, and delete confirmation state.
 */
export function useEntityEditor<E extends { id: string }, I extends ValidationIssue, S = E, D = S>({
  data,
  id,
  newId,
  from,
  blank,
  duplicate,
  toDraftBase,
  fromSaved,
  toSaved,
  normalize,
  keep,
  validate,
  showNewWarnings = false,
  onSave,
  onDelete,
  onDeleteReset,
  itemPath,
  listPath,
}: EntityEditorOptions<E, I, S, D>): EntityEditorState<E, I, D> {
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [schemaError, setSchemaError] = useState<string | null>(null);
  const [schemaKey, setSchemaKey] = useState(0);

  const isNew = id === newId;
  const list = useMemo(() => data ?? [], [data]);
  const scope = `${id}|${from ?? ""}`;

  const saved: E | undefined = !data
    ? undefined
    : !isNew
      ? list.find((item) => item.id === id)
      : (() => {
          const source = from ? list.find((item) => item.id === from) : undefined;
          return source ? duplicate(source, list) : blank(list);
        })();

  const draftBase: S | undefined =
    saved === undefined ? undefined : toDraftBase ? toDraftBase(saved) : (saved as unknown as S);

  const { draft, setDraft, dirty, reset, stale } = useDraft<S, D>({
    saved: draftBase,
    fromSaved: fromSaved ?? (clone as unknown as (s: S) => D),
    toSaved: toSaved ?? (identity as unknown as (d: D) => S),
    normalize,
    scope,
  });

  const discard = useCallback(() => {
    reset();
    setSchemaError(null);
    setSchemaKey((k) => k + 1);
  }, [reset]);

  const guard = useUnsavedGuard(dirty, { onDiscard: discard, keep });

  const issues = draft ? validate(draft) : [];
  const shown = isNew && !dirty ? (showNewWarnings ? issues.filter((i) => i.level === "warn") : []) : issues;
  const canSave = !hasErrors(issues) && !schemaError;

  const submit = async (): Promise<boolean> => {
    if (!draft || !saved || !canSave) return false;
    try {
      const out = await onSave(draft, saved);
      if (isNew) guard.go(itemPath(out.id));
      return true;
    } catch {
      return false; // the central error toast already told why
    }
  };

  const remove = () => {
    onDelete(saved?.id ?? id, () => {
      setConfirmDelete(false);
      guard.go(listPath, { replace: true });
    });
  };

  const cancelDelete = () => {
    setConfirmDelete(false);
    onDeleteReset?.();
  };

  return {
    isNew,
    list,
    scope,
    saved,
    draft,
    setDraft,
    dirty,
    stale,
    schemaError,
    setSchemaError,
    schemaKey,
    discard,
    guard,
    issues,
    shown,
    canSave,
    confirmDelete,
    setConfirmDelete,
    cancelDelete,
    submit,
    remove,
  };
}
