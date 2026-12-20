import { t } from "../i18n";

/** JSON Schema primitive types accepted by the backend (`crates/aiw-agent/src/schema.rs`). */
export const JSON_SCHEMA_TYPES = ["object", "array", "string", "number", "integer", "boolean", "null"] as const;
export type JsonSchemaType = (typeof JSON_SCHEMA_TYPES)[number];

/** Primitive types exposed in the flat object visual schema builder. */
export const FLAT_FIELD_TYPES = ["string", "number", "integer", "boolean", "array", "object"] as const;
export type FlatFieldType = (typeof FLAT_FIELD_TYPES)[number];

const TYPE_SET = new Set<string>(JSON_SCHEMA_TYPES);
const FLAT_TYPE_SET = new Set<string>(FLAT_FIELD_TYPES);

const ADVANCED_ROOT_KEYS = new Set([
  "oneOf",
  "anyOf",
  "allOf",
  "not",
  "$defs",
  "definitions",
  "$ref",
  "if",
  "then",
  "else",
  "patternProperties",
  "dependentSchemas",
  "dependentRequired",
  "items",
  "enum",
]);

const ADVANCED_PROP_KEYS = new Set([
  "oneOf",
  "anyOf",
  "allOf",
  "not",
  "$defs",
  "definitions",
  "$ref",
  "if",
  "then",
  "else",
  "properties",
  "patternProperties",
  "items",
  "required",
]);

const isPlainObject = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * Validates JSON Schema structure (`type`, `properties`, `required`, `items`, `enum`, `minItems`, `maxItems`),
 * mirroring `crates/aiw-agent/src/schema.rs`. Returns an error message or `null` when valid.
 */
export function validateJsonSchema(schema: unknown, path = "$"): string | null {
  if (!isPlainObject(schema)) {
    return t("ui.schema_not_object", { path });
  }
  if ("type" in schema && schema.type !== undefined) {
    const names = Array.isArray(schema.type) ? schema.type : [schema.type];
    if (names.length === 0) {
      return t("ui.schema_bad_type", { path, type: "[]", types: JSON_SCHEMA_TYPES.join(", ") });
    }
    for (const n of names) {
      if (typeof n !== "string" || !TYPE_SET.has(n)) {
        return t("ui.schema_bad_type", { path, type: String(n), types: JSON_SCHEMA_TYPES.join(", ") });
      }
    }
  }
  if ("required" in schema && schema.required !== undefined) {
    if (!Array.isArray(schema.required) || !schema.required.every((r) => typeof r === "string")) {
      return t("ui.schema_bad_required", { path });
    }
  }
  if ("properties" in schema && schema.properties !== undefined) {
    if (!isPlainObject(schema.properties)) {
      return t("ui.schema_bad_properties", { path });
    }
    for (const [k, v] of Object.entries(schema.properties)) {
      const err = validateJsonSchema(v, `${path}.${k}`);
      if (err) return err;
    }
  }
  if ("items" in schema && schema.items !== undefined) {
    const err = validateJsonSchema(schema.items, `${path}[]`);
    if (err) return err;
  }
  if ("enum" in schema && schema.enum !== undefined && !Array.isArray(schema.enum)) {
    return t("ui.schema_bad_enum", { path });
  }
  for (const key of ["minItems", "maxItems"] as const) {
    const v = schema[key];
    if (v !== undefined && (typeof v !== "number" || !Number.isInteger(v) || v < 0)) {
      return t("ui.schema_bad_count", { path, key });
    }
  }
  return null;
}

export interface SchemaFieldRow {
  id: string;
  name: string;
  type: FlatFieldType;
  required: boolean;
  description: string;
  /** Extra keywords on the property schema preserved across visual edits. */
  extra?: Record<string, unknown>;
}

let fieldSeq = 0;

export function emptySchemaField(over: Partial<Omit<SchemaFieldRow, "id">> = {}): SchemaFieldRow {
  return {
    id: `sf${++fieldSeq}`,
    name: "",
    type: "string",
    required: false,
    description: "",
    ...over,
  };
}

/**
 * Returns `true` when `schema` is empty or a flat object schema that the visual builder can edit without
 * stripping advanced constructs (`oneOf`, `anyOf`, `$defs`, nested `properties`, etc.).
 */
export function isFlatObjectSchema(schema: Record<string, unknown> | undefined): boolean {
  if (!schema) return true;
  for (const key of Object.keys(schema)) {
    if (ADVANCED_ROOT_KEYS.has(key)) return false;
  }
  if (schema.type !== undefined && schema.type !== "object") return false;
  if (schema.properties !== undefined) {
    if (!isPlainObject(schema.properties)) return false;
    for (const prop of Object.values(schema.properties)) {
      if (!isPlainObject(prop)) return false;
      for (const pk of Object.keys(prop)) {
        if (ADVANCED_PROP_KEYS.has(pk)) return false;
      }
      if (prop.type !== undefined && (typeof prop.type !== "string" || !FLAT_TYPE_SET.has(prop.type))) {
        return false;
      }
      if (prop.description !== undefined && typeof prop.description !== "string") {
        return false;
      }
    }
  }
  if (schema.required !== undefined) {
    if (!Array.isArray(schema.required) || !schema.required.every((r) => typeof r === "string")) return false;
  }
  return true;
}

/** Converts a flat object JSON Schema into editable field rows while keeping unknown root and property keys. */
export function schemaToFlatFields(schema: Record<string, unknown> | undefined): {
  fields: SchemaFieldRow[];
  extraRoot: Record<string, unknown>;
} {
  if (!schema) return { fields: [], extraRoot: {} };
  const { type: _type, properties, required, ...extraRoot } = schema;
  const reqSet = new Set(Array.isArray(required) ? required.filter((r): r is string => typeof r === "string") : []);
  const fields: SchemaFieldRow[] = [];
  if (isPlainObject(properties)) {
    for (const [name, raw] of Object.entries(properties)) {
      if (!isPlainObject(raw)) continue;
      const { type, description, ...extra } = raw;
      const fieldType: FlatFieldType =
        typeof type === "string" && FLAT_TYPE_SET.has(type) ? (type as FlatFieldType) : "string";
      fields.push(
        emptySchemaField({
          name,
          type: fieldType,
          required: reqSet.has(name),
          description: typeof description === "string" ? description : "",
          ...(Object.keys(extra).length > 0 ? { extra } : {}),
        }),
      );
    }
  }
  return { fields, extraRoot };
}

/** Serializes visual field rows back into a JSON Schema object while preserving unknown root and property keys. */
export function flatFieldsToSchema(
  fields: readonly SchemaFieldRow[],
  extraRoot: Record<string, unknown> = {},
): Record<string, unknown> | undefined {
  const properties: Record<string, unknown> = {};
  const required: string[] = [];
  for (const f of fields) {
    const name = f.name.trim();
    if (!name) continue;
    const desc = f.description.trim();
    properties[name] = {
      ...(f.extra ?? {}),
      type: f.type,
      ...(desc ? { description: desc } : {}),
    };
    if (f.required && !required.includes(name)) required.push(name);
  }
  if (Object.keys(properties).length === 0 && Object.keys(extraRoot).length === 0) {
    return undefined;
  }
  return {
    ...extraRoot,
    type: "object",
    properties,
    ...(required.length > 0 ? { required } : {}),
  };
}
