import { memo, useMemo, useState } from "react";
import type { SavedPrompt } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import {
  Button,
  Dialog,
  Drawer,
  Field,
  FieldError,
  Icon,
  IconButton,
  Input,
  SkeletonLines,
  Textarea,
} from "../../../shared/ui";
import { useCreatePrompt, useDeletePrompt, useUpdatePrompt } from "../api";
import { extractPromptVariables, slugifyPromptTitle } from "../model/prompts";
import { type InspectorMode, useDraft } from "../useLayout";

/** Id of the Prompt Library panel/drawer: referenced by `aria-controls` on the composer Prompts button. */
export const PROMPTS_PANEL_ID = "ws-prompts-panel";

type PromptEditorField = "title" | "slug" | "body";

interface EditorState {
  mode: "create" | "edit";
  id?: string;
  slug: string;
  title: string;
  description: string;
  body: string;
  tags: string;
  pinned: boolean;
  slugTouched: boolean;
}

function PromptEditorDialog({ initial, onClose }: { initial: EditorState; onClose: () => void }) {
  const [form, setForm] = useState<EditorState>(initial);
  const [fieldErrors, setFieldErrors] = useState<Partial<Record<PromptEditorField, string>>>({});
  const [submitError, setSubmitError] = useState<string | null>(null);
  const createPrompt = useCreatePrompt();
  const updatePrompt = useUpdatePrompt();
  const busy = createPrompt.isPending || updatePrompt.isPending;

  const detectedVars = useMemo(() => extractPromptVariables(form.body), [form.body]);

  const clearFieldError = (...fields: PromptEditorField[]) => {
    setFieldErrors((prev) => {
      if (!fields.some((f) => prev[f])) return prev;
      const next = { ...prev };
      for (const f of fields) delete next[f];
      return next;
    });
    if (submitError) setSubmitError(null);
  };

  const submit = async () => {
    const slug = form.slug.trim().replace(/^\//, "");
    const title = form.title.trim();
    const body = form.body.trim();
    const description = form.description.trim();
    const tags = form.tags
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);

    const nextErrors: Partial<Record<PromptEditorField, string>> = {};
    if (!title) nextErrors.title = t("chat.prompts_err_title_required");
    if (!slug) nextErrors.slug = t("chat.prompts_err_slug_required");
    if (!body) nextErrors.body = t("chat.prompts_err_body_required");
    if (Object.keys(nextErrors).length > 0) {
      setFieldErrors(nextErrors);
      setSubmitError(null);
      const firstInvalidId = nextErrors.title ? "prompt-title" : nextErrors.slug ? "prompt-slug" : "prompt-body";
      document.getElementById(firstInvalidId)?.focus();
      return;
    }

    setFieldErrors({});
    setSubmitError(null);
    try {
      if (form.mode === "create") {
        await createPrompt.mutateAsync({ slug, title, description, body, tags, pinned: form.pinned });
      } else if (form.id) {
        await updatePrompt.mutateAsync({
          id: form.id,
          patch: { slug, title, description, body, tags, pinned: form.pinned },
        });
      }
      toast(t("chat.prompts_saved"));
      onClose();
    } catch (e) {
      setSubmitError(errorMessage(e));
    }
  };

  return (
    <Dialog
      title={form.mode === "create" ? t("chat.prompts_create_title") : t("chat.prompts_edit_title")}
      size="md"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t("chat.prompts_cancel")}</Button>
          <Button variant="primary" disabled={busy} onClick={() => void submit()}>
            {busy ? t("chat.prompts_saving") : t("chat.prompts_save")}
          </Button>
        </>
      }
    >
      <form
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
        noValidate
      >
        <Field label={t("chat.prompts_field_title")} required htmlFor="prompt-title" error={fieldErrors.title}>
          <Input
            id="prompt-title"
            data-autofocus=""
            value={form.title}
            onChange={(e) => {
              const title = e.target.value;
              const autoSlug = form.mode === "create" && !form.slugTouched ? slugifyPromptTitle(title) : form.slug;
              setForm((prev) => ({
                ...prev,
                title,
                slug: prev.mode === "create" && !prev.slugTouched ? slugifyPromptTitle(title) : prev.slug,
              }));
              clearFieldError(...(autoSlug ? (["title", "slug"] as const) : (["title"] as const)));
            }}
          />
        </Field>
        <Field
          label={t("chat.prompts_field_slug")}
          required
          htmlFor="prompt-slug"
          hint={t("chat.prompts_field_slug_hint")}
          error={fieldErrors.slug}
        >
          <Input
            id="prompt-slug"
            className="mono"
            value={form.slug}
            placeholder="summarize"
            onChange={(e) => {
              setForm((prev) => ({ ...prev, slug: e.target.value, slugTouched: true }));
              clearFieldError("slug");
            }}
          />
        </Field>
        <Field label={t("chat.prompts_field_description")} htmlFor="prompt-desc">
          <Input
            id="prompt-desc"
            value={form.description}
            onChange={(e) => setForm((prev) => ({ ...prev, description: e.target.value }))}
          />
        </Field>
        <Field
          label={t("chat.prompts_field_body")}
          required
          htmlFor="prompt-body"
          hint={t("chat.prompts_field_body_hint")}
          error={fieldErrors.body}
        >
          <Textarea
            id="prompt-body"
            rows={5}
            value={form.body}
            onChange={(e) => {
              setForm((prev) => ({ ...prev, body: e.target.value }));
              clearFieldError("body");
            }}
          />
        </Field>
        {detectedVars.length > 0 && (
          <div className="ws-prompt-chips">
            {detectedVars.map((v) => (
              <span key={v} className="ws-prompt-var-chip mono">{`{{${v}}}`}</span>
            ))}
          </div>
        )}
        <Field label={t("chat.prompts_field_tags")} htmlFor="prompt-tags">
          <Input
            id="prompt-tags"
            value={form.tags}
            placeholder="pdf, summary"
            onChange={(e) => setForm((prev) => ({ ...prev, tags: e.target.value }))}
          />
        </Field>
        <label className="ws-check">
          <input
            type="checkbox"
            checked={form.pinned}
            onChange={(e) => setForm((prev) => ({ ...prev, pinned: e.target.checked }))}
          />
          <span>{t("chat.prompts_field_pinned")}</span>
        </label>
        <FieldError message={submitError} />
      </form>
    </Dialog>
  );
}

/**
 * Right-side Prompt Library panel: docked inline on wide desktop viewports (matching the Stitch mockup)
 * and rendered in a slide-over Drawer on narrow screens.
 */
export const PromptLibraryDrawer = memo(function PromptLibraryDrawer({
  mode,
  prompts,
  isPending = false,
  isError = false,
  error,
  isFetching = false,
  refetch,
  draftText: draftTextProp,
  draftKey = null,
  onInsert,
  onClose,
}: {
  mode: InspectorMode;
  prompts: SavedPrompt[];
  isPending?: boolean;
  isError?: boolean;
  error?: unknown;
  isFetching?: boolean;
  refetch?: () => void;
  draftText?: string;
  draftKey?: string | null;
  onInsert: (prompt: SavedPrompt) => void;
  onClose: () => void;
}) {
  const [storeDraft] = useDraft(draftTextProp === undefined ? draftKey : null);
  const draftText = draftTextProp ?? storeDraft;
  const [search, setSearch] = useState("");
  const [editor, setEditor] = useState<EditorState | null>(null);
  const createPrompt = useCreatePrompt();
  const updatePrompt = useUpdatePrompt();
  const deletePrompt = useDeletePrompt();

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return prompts;
    return prompts.filter(
      (p) =>
        p.slug.toLowerCase().includes(q) ||
        p.title.toLowerCase().includes(q) ||
        p.description.toLowerCase().includes(q) ||
        p.body.toLowerCase().includes(q) ||
        p.tags.some((tag) => tag.toLowerCase().includes(q)),
    );
  }, [prompts, search]);

  const openNew = (initialBody = "") =>
    setEditor({
      mode: "create",
      slug: "",
      title: "",
      description: "",
      body: initialBody,
      tags: "",
      pinned: false,
      slugTouched: false,
    });

  const openEdit = (p: SavedPrompt) =>
    setEditor({
      mode: "edit",
      id: p.id,
      slug: p.slug,
      title: p.title,
      description: p.description,
      body: p.body,
      tags: p.tags.join(", "),
      pinned: p.pinned,
      slugTouched: true,
    });

  const duplicate = async (p: SavedPrompt) => {
    const used = new Set(prompts.map((x) => x.slug));
    let candidate = `${p.slug}-copy`;
    let n = 2;
    while (used.has(candidate)) {
      candidate = `${p.slug}-copy-${n}`;
      n += 1;
    }
    try {
      await createPrompt.mutateAsync({
        slug: candidate.slice(0, 64),
        title: `${p.title} (copy)`.slice(0, 120),
        description: p.description,
        body: p.body,
        tags: p.tags,
        pinned: false,
      });
      toast(t("chat.prompts_duplicated"));
    } catch (e) {
      toast(errorMessage(e), "crit");
    }
  };

  const togglePin = (p: SavedPrompt) => {
    updatePrompt.mutate({ id: p.id, patch: { pinned: !p.pinned } });
  };

  const remove = (p: SavedPrompt) => {
    deletePrompt.mutate(p.id, {
      onSuccess: () => toast(t("chat.prompts_deleted")),
    });
  };

  const content = (
    <div className="ws-prompts-inner">
      {mode !== "inline" && (
        <div className="ws-prompts-drawer-actions">
          <Button size="sm" variant="primary" icon="plus" onClick={() => openNew()}>
            {t("chat.prompts_new")}
          </Button>
          {draftText.trim() !== "" && (
            <Button size="sm" onClick={() => openNew(draftText.trim())}>
              {t("chat.prompts_save_draft")}
            </Button>
          )}
        </div>
      )}
      <div className="ws-prompts-search-wrap">
        <div className="ws-search ws-prompts-search">
          <Icon name="search" size={14} />
          <input
            type="search"
            className="ws-search-input"
            aria-label={t("chat.prompts_search_placeholder")}
            placeholder={t("chat.prompts_search_placeholder")}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>
        {mode === "inline" && draftText.trim() !== "" && (
          <Button size="sm" className="ws-prompts-save-draft" onClick={() => openNew(draftText.trim())}>
            {t("chat.prompts_save_draft")}
          </Button>
        )}
      </div>

      <div className="ws-prompts-list">
        {isPending ? (
          <SkeletonLines lines={4} />
        ) : isError && prompts.length === 0 ? (
          <div className="ws-prompts-error" role="alert">
            <Icon name="alert" size={18} className="ws-prompts-error-icon" />
            <div className="ws-prompts-error-body">
              <h3 className="ws-prompts-error-title">{t("chat.prompts_load_error")}</h3>
              <p className="ws-prompts-error-msg">{errorMessage(error)}</p>
              {refetch && (
                <Button size="sm" icon="refresh" onClick={refetch} disabled={isFetching}>
                  {t("ui.riprova")}
                </Button>
              )}
            </div>
          </div>
        ) : filtered.length === 0 ? (
          <p className="muted text-sm ws-prompts-empty">
            {prompts.length === 0 ? t("chat.prompts_empty") : t("chat.prompts_no_match")}
          </p>
        ) : (
          filtered.map((p) => {
            const vars = extractPromptVariables(p.body);
            const titleId = `prompt-title-${p.id}`;
            return (
              <article key={p.id} className="ws-prompt-card">
                <div className="ws-prompt-card-top">
                  <button type="button" className="ws-prompt-card-trigger" onClick={() => onInsert(p)}>
                    <span className="ws-prompt-card-slug mono">
                      /{p.slug}
                      {p.pinned && <Icon name="pin" size={12} className="ws-prompt-pin-icon" />}
                    </span>
                    <span id={titleId} className="ws-prompt-card-title">
                      {p.title}
                    </span>
                    {p.description && <span className="ws-prompt-card-desc">{p.description}</span>}
                  </button>
                  <div className="ws-prompt-card-actions">
                    <IconButton
                      icon="pin"
                      size={14}
                      className={p.pinned ? "is-pinned" : undefined}
                      aria-label={p.pinned ? t("chat.prompts_unpin") : t("chat.prompts_pin")}
                      aria-describedby={titleId}
                      aria-pressed={p.pinned}
                      title={p.pinned ? t("chat.prompts_unpin") : t("chat.prompts_pin")}
                      onClick={() => togglePin(p)}
                    />
                    <IconButton
                      icon="edit"
                      size={14}
                      aria-label={t("chat.prompts_edit")}
                      aria-describedby={titleId}
                      title={t("chat.prompts_edit")}
                      onClick={() => openEdit(p)}
                    />
                    <IconButton
                      icon="copy"
                      size={14}
                      aria-label={t("chat.prompts_duplicate")}
                      aria-describedby={titleId}
                      title={t("chat.prompts_duplicate")}
                      onClick={() => void duplicate(p)}
                    />
                    <IconButton
                      icon="trash"
                      size={14}
                      aria-label={t("chat.prompts_delete")}
                      aria-describedby={titleId}
                      title={t("chat.prompts_delete")}
                      onClick={() => remove(p)}
                    />
                  </div>
                </div>
                {(vars.length > 0 || p.tags.length > 0) && (
                  <div className="ws-prompt-chips">
                    {vars.map((v) => (
                      <span key={v} className="ws-prompt-var-chip mono">{`{{${v}}}`}</span>
                    ))}
                    {p.tags.map((tag) => (
                      <span key={tag} className="ws-prompt-tag-chip">
                        #{tag}
                      </span>
                    ))}
                  </div>
                )}
              </article>
            );
          })
        )}
      </div>
      {editor && <PromptEditorDialog initial={editor} onClose={() => setEditor(null)} />}
    </div>
  );

  if (mode === "inline") {
    return (
      <aside id={PROMPTS_PANEL_ID} className="ws-prompts-panel" aria-label={t("chat.prompts_drawer_title")}>
        <header className="ws-prompts-head">
          <h2>{t("chat.prompts_drawer_title")}</h2>
          <div className="ws-prompts-head-actions">
            <Button size="sm" variant="primary" icon="plus" onClick={() => openNew()}>
              {t("chat.prompts_new")}
            </Button>
            <IconButton icon="close" aria-label={t("ui.chiudi")} onClick={onClose} />
          </div>
        </header>
        {content}
      </aside>
    );
  }

  return (
    <Drawer id={PROMPTS_PANEL_ID} title={t("chat.prompts_drawer_title")} onClose={onClose}>
      {content}
    </Drawer>
  );
});
