import { useEffect, useRef, useState } from "react";
import {
  emptySchemaField,
  FLAT_FIELD_TYPES,
  type FlatFieldType,
  flatFieldsToSchema,
  isFlatObjectSchema,
  type SchemaFieldRow,
  schemaToFlatFields,
} from "../../../shared/lib/jsonSchema";
import { Button, Field, Icon, IconButton, Input, Segmented, Select, Textarea } from "../../../shared/ui";
import { parseSchemaText, schemaToText } from "../model/agents";
import "./OutputSection.css";

import { t } from "../../../shared/i18n";

type Mode = "visual" | "json";

function duplicateFieldName(rows: readonly SchemaFieldRow[]): string | null {
  const seen = new Set<string>();
  for (const r of rows) {
    const name = r.name.trim();
    if (!name) continue;
    if (seen.has(name)) return name;
    seen.add(name);
  }
  return null;
}

/**
 * Optional JSON Schema of the final answer. Supports a visual flat-object field builder and a raw JSON Schema
 * editor with lossless round-trip. Opens in JSON mode with a notice when the schema uses advanced keywords.
 */
export function OutputSection({
  agent,
  onChange,
  onError,
}: {
  agent: { output_schema?: unknown };
  onChange: (patch: { output_schema?: Record<string, unknown> }) => void;
  onError: (message: string | null) => void;
}) {
  const initialObj =
    agent.output_schema && typeof agent.output_schema === "object" && !Array.isArray(agent.output_schema)
      ? (agent.output_schema as Record<string, unknown>)
      : undefined;
  const initialFlat = isFlatObjectSchema(initialObj);
  const initialParsed = initialFlat ? schemaToFlatFields(initialObj) : { fields: [], extraRoot: {} };

  const [mode, setMode] = useState<Mode>(initialFlat ? "visual" : "json");
  const [text, setText] = useState(() => schemaToText(agent.output_schema));
  const [fields, setFields] = useState<SchemaFieldRow[]>(initialParsed.fields);
  const [extraRoot, setExtraRoot] = useState<Record<string, unknown>>(initialParsed.extraRoot);
  const [error, setError] = useState<string | null>(null);
  const [advancedNotice, setAdvancedNotice] = useState(!initialFlat);
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  useEffect(() => () => onErrorRef.current(null), []);

  const commitFields = (nextFields: SchemaFieldRow[], root = extraRoot) => {
    setFields(nextFields);
    const dup = duplicateFieldName(nextFields);
    if (dup) {
      const msg = t("agents.schema_duplicate_field", { name: dup });
      setError(msg);
      onError(msg);
      return;
    }
    setError(null);
    onError(null);
    const schema = flatFieldsToSchema(nextFields, root);
    setText(schemaToText(schema));
    onChange({ output_schema: schema });
  };

  const editJson = (next: string) => {
    setText(next);
    const r = parseSchemaText(next);
    setError(r.error ?? null);
    onError(r.error ?? null);
    if (!r.error) {
      setAdvancedNotice(!isFlatObjectSchema(r.value));
      onChange({ output_schema: r.value });
    }
  };

  const switchMode = (nextMode: Mode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setMode("json");
      return;
    }
    const r = parseSchemaText(text);
    if (r.error) {
      setError(r.error);
      onError(r.error);
      return;
    }
    if (!isFlatObjectSchema(r.value)) {
      setAdvancedNotice(true);
      return;
    }
    const converted = schemaToFlatFields(r.value);
    setFields(converted.fields);
    setExtraRoot(converted.extraRoot);
    setAdvancedNotice(false);
    setError(null);
    onError(null);
    setMode("visual");
  };

  const updateRow = (id: string, patch: Partial<SchemaFieldRow>) => {
    commitFields(fields.map((f) => (f.id === id ? { ...f, ...patch } : f)));
  };

  const removeRow = (id: string) => {
    commitFields(fields.filter((f) => f.id !== id));
  };

  const addRow = () => {
    commitFields([...fields, emptySchemaField()]);
  };

  return (
    <div className="schema-builder">
      <div className="schema-head">
        <span className="hint">{t("agents.facoltativo_se_lo_imposti_la")}</span>
        <Segmented
          label={t("ui.mode_editor")}
          value={mode}
          onChange={switchMode}
          options={[
            { id: "visual", label: t("ui.mode_visual") },
            { id: "json", label: t("ui.mode_json") },
          ]}
        />
      </div>

      {advancedNotice && (
        <p className="schema-notice" role="status">
          <Icon name="info" size={15} />
          <span>{t("agents.schema_advanced_notice")}</span>
        </p>
      )}

      {mode === "visual" ? (
        <div className="stack">
          {fields.length === 0 ? (
            <p className="faint text-sm">{t("agents.schema_empty")}</p>
          ) : (
            <ul className="schema-field-list" aria-label={t("agents.schema_fields_label")}>
              {fields.map((f, i) => {
                const n = i + 1;
                return (
                  <li key={f.id} className="schema-field-row">
                    <Input
                      className="schema-field-name"
                      mono
                      aria-label={t("agents.schema_field_name", { n })}
                      placeholder={t("agents.schema_field_name_ph")}
                      value={f.name}
                      onChange={(e) => updateRow(f.id, { name: e.target.value })}
                    />
                    <Select
                      aria-label={t("agents.schema_field_type", { n })}
                      value={f.type}
                      onChange={(e) => updateRow(f.id, { type: e.target.value as FlatFieldType })}
                    >
                      {FLAT_FIELD_TYPES.map((ft) => (
                        <option key={ft} value={ft}>
                          {ft}
                        </option>
                      ))}
                    </Select>
                    <Input
                      className="schema-field-desc"
                      aria-label={t("agents.schema_field_desc", { n })}
                      placeholder={t("agents.schema_field_desc_ph")}
                      value={f.description}
                      onChange={(e) => updateRow(f.id, { description: e.target.value })}
                    />
                    <label className="check-inline text-sm">
                      <input
                        type="checkbox"
                        checked={f.required}
                        onChange={(e) => updateRow(f.id, { required: e.target.checked })}
                      />
                      <span>{t("agents.schema_field_required")}</span>
                    </label>
                    <IconButton
                      aria-label={t("agents.schema_field_remove", { n })}
                      icon="trash"
                      size={16}
                      onClick={() => removeRow(f.id)}
                    />
                  </li>
                );
              })}
            </ul>
          )}
          {error && (
            <span className="field-error" role="alert">
              {error}
            </span>
          )}
          <div>
            <Button size="sm" icon="plus" onClick={addRow}>
              {t("agents.schema_add_field")}
            </Button>
          </div>
        </div>
      ) : (
        <div className="form-grid">
          <Field label={t("agents.schema_della_risposta_json_schema")} htmlFor="ag-schema" error={error ?? undefined}>
            <Textarea
              id="ag-schema"
              rows={6}
              className="mono"
              value={text}
              onChange={(e) => editJson(e.target.value)}
              spellCheck={false}
              placeholder={
                '{ "type": "object", "properties": { "esito": { "type": "string" } }, "required": ["esito"] }'
              }
              aria-invalid={!!error}
            />
          </Field>
        </div>
      )}
    </div>
  );
}
