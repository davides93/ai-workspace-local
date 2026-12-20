import { useState } from "react";
import { useApi } from "../../../shared/api/context";
import type { McpPromptInfo, SavedPrompt } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { Button, Dialog, Field, Input } from "../../../shared/ui";
import { extractPromptVariables, renderPromptTemplate } from "../model/prompts";

export type PendingPromptFill =
  { kind: "saved"; prompt: SavedPrompt; variables: string[] } | { kind: "mcp"; mcp: McpPromptInfo };

/**
 * Compact modal dialog to fill `{{variable}}` placeholders (or MCP prompt arguments) before inserting
 * the rendered prompt text into the composer. Never auto-sends.
 */
export function PromptVariablesDialog({
  target,
  onInsert,
  onClose,
}: {
  target: PendingPromptFill;
  onInsert: (text: string) => void;
  onClose: () => void;
}) {
  const api = useApi();
  const [values, setValues] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const fields =
    target.kind === "saved"
      ? target.variables.map((name) => ({ name, required: true, description: undefined as string | undefined }))
      : target.mcp.arguments.map((a) => ({
          name: a.name,
          required: a.required,
          description: a.description || undefined,
        }));

  const title =
    target.kind === "saved"
      ? `/${target.prompt.slug} · ${target.prompt.title}`
      : `/${target.mcp.name} · ${target.mcp.server}`;

  const submit = async () => {
    const missing = fields.find((f) => f.required && !(values[f.name] ?? "").trim());
    if (missing) {
      setError(t("chat.prompts_vars_required", { name: missing.name }));
      return;
    }
    setError(null);
    if (target.kind === "saved") {
      const trimmed = Object.fromEntries(Object.entries(values).map(([k, v]) => [k, v.trim()]));
      const rendered = renderPromptTemplate(target.prompt.body, trimmed);
      onInsert(rendered);
      onClose();
      return;
    }
    setBusy(true);
    try {
      const filled = Object.fromEntries(
        Object.entries(values)
          .map(([k, v]) => [k, v.trim()] as const)
          .filter(([, v]) => v !== ""),
      );
      const result = await api.mcpPromptGet(target.mcp.server_id, target.mcp.name, filled);
      onInsert(result.text);
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : t("mcp.il_server_non_ha_dato"));
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={title}
      size="md"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t("chat.prompts_cancel")}</Button>
          <Button variant="primary" disabled={busy} onClick={() => void submit()}>
            {busy ? t("mcp.carico") : t("chat.prompts_vars_insert")}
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
        {target.kind === "saved" && target.prompt.description && (
          <p className="muted text-sm" style={{ margin: 0 }}>
            {target.prompt.description}
          </p>
        )}
        {fields.map((f, idx) => (
          <Field
            key={f.name}
            label={`${f.name}${f.required ? " *" : ""}`}
            htmlFor={`prompt-var-${f.name}`}
            hint={f.description}
          >
            <Input
              id={`prompt-var-${f.name}`}
              data-autofocus={idx === 0 ? "" : undefined}
              value={values[f.name] ?? ""}
              autoComplete="off"
              onChange={(e) => {
                setValues((prev) => ({ ...prev, [f.name]: e.target.value }));
                if (error) setError(null);
              }}
            />
          </Field>
        ))}
        {error && (
          <span className="field-error" role="alert">
            {error}
          </span>
        )}
      </form>
    </Dialog>
  );
}

/** Convenience helper to build a `PendingPromptFill` for a saved prompt when it has `{{variable}}` tokens. */
export function savedPromptFill(prompt: SavedPrompt): PendingPromptFill | null {
  const variables = extractPromptVariables(prompt.body);
  return variables.length > 0 ? { kind: "saved", prompt, variables } : null;
}
