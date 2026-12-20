import { describe, expect, it } from "vitest";
import {
  emptySchemaField,
  flatFieldsToSchema,
  isFlatObjectSchema,
  schemaToFlatFields,
  validateJsonSchema,
} from "./jsonSchema";

describe("validateJsonSchema", () => {
  it("accepts valid JSON Schema shapes and primitive types", () => {
    expect(
      validateJsonSchema({ type: "object", properties: { ok: { type: "boolean" } }, required: ["ok"] }),
    ).toBeNull();
    expect(validateJsonSchema({ type: ["string", "null"] })).toBeNull();
    expect(validateJsonSchema({ type: "array", items: { type: "integer" }, minItems: 1, maxItems: 5 })).toBeNull();
    expect(validateJsonSchema({ enum: ["a", "b"] })).toBeNull();
  });

  it("rejects invalid type, properties, required, items, enum, and count fields", () => {
    expect(validateJsonSchema("nope")).toMatch(/oggetto JSON/);
    expect(validateJsonSchema({ type: "ghost" })).toMatch(/ghost/);
    expect(validateJsonSchema({ type: [] })).toMatch(/non valido/);
    expect(validateJsonSchema({ type: "object", properties: "bad" })).toMatch(/properties/);
    expect(validateJsonSchema({ type: "object", properties: { x: { type: "bogus" } } })).toMatch(/\$\.x/);
    expect(validateJsonSchema({ type: "object", required: [123] })).toMatch(/required/);
    expect(validateJsonSchema({ type: "array", items: { type: "unknown" } })).toMatch(/\$\[\]/);
    expect(validateJsonSchema({ enum: "not-array" })).toMatch(/enum/);
    expect(validateJsonSchema({ minItems: -1 })).toMatch(/minItems/);
  });
});

describe("flat object schema helpers", () => {
  it("detects flat vs advanced schemas", () => {
    expect(isFlatObjectSchema(undefined)).toBe(true);
    expect(
      isFlatObjectSchema({
        type: "object",
        properties: { a: { type: "string", description: "desc" } },
        required: ["a"],
      }),
    ).toBe(true);
    expect(isFlatObjectSchema({ oneOf: [{ type: "string" }, { type: "number" }] })).toBe(false);
    expect(isFlatObjectSchema({ anyOf: [{ type: "string" }] })).toBe(false);
    expect(isFlatObjectSchema({ type: "object", $defs: { item: { type: "string" } } })).toBe(false);
    expect(isFlatObjectSchema({ type: "array", items: { type: "string" } })).toBe(false);
    expect(
      isFlatObjectSchema({
        type: "object",
        properties: { nested: { type: "object", properties: { x: { type: "string" } } } },
      }),
    ).toBe(false);
  });

  it("round-trips flat fields while preserving extra root and property keys", () => {
    const original = {
      title: "Answer",
      additionalProperties: false,
      type: "object",
      properties: {
        status: { type: "string", description: "Outcome", minLength: 1 },
        score: { type: "number" },
      },
      required: ["status"],
    };
    const { fields, extraRoot } = schemaToFlatFields(original);
    expect(fields).toHaveLength(2);
    expect(fields[0]).toMatchObject({
      name: "status",
      type: "string",
      required: true,
      description: "Outcome",
      extra: { minLength: 1 },
    });
    expect(fields[1]).toMatchObject({ name: "score", type: "number", required: false, description: "" });
    expect(flatFieldsToSchema(fields, extraRoot)).toEqual(original);
  });

  it("returns undefined when no named fields and no extra root keys remain", () => {
    expect(flatFieldsToSchema([emptySchemaField({ name: "  " })])).toBeUndefined();
  });
});
