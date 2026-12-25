import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { navGate } from "./navGate";
import { useEntityEditor } from "./useEntityEditor";
import type { ValidationIssue } from "./validation";

interface Entity {
  id: string;
  name: string;
  tags: string[];
}

interface Issue extends ValidationIssue {
  field: string;
  message: string;
}

const ITEMS: Entity[] = [
  { id: "alpha", name: "Alpha", tags: ["a"] },
  { id: "beta", name: "Beta", tags: ["b"] },
];

const blank = (): Entity => ({ id: "", name: "", tags: [] });
const duplicate = (src: Entity): Entity => ({ ...structuredClone(src), id: "", name: `Copy of ${src.name}` });
const normalize = (e: Entity): Entity => ({ ...e, name: e.name.trim() });
const validate = (e: Entity): Issue[] => {
  const issues: Issue[] = [];
  if (!e.name.trim()) issues.push({ field: "name", level: "error", message: "required" });
  if (e.tags.length === 0) issues.push({ field: "tags", level: "warn", message: "empty" });
  return issues;
};

describe("useEntityEditor", () => {
  beforeEach(() => {
    location.hash = "#/items/alpha";
    navGate.check();
  });

  it("resolves an existing entity, tracks dirty state, and supports schemaError + discard remounting", () => {
    const onSave = vi.fn(async (d: Entity) => d);
    const onDelete = vi.fn();

    const { result } = renderHook(() =>
      useEntityEditor({
        data: ITEMS,
        id: "alpha",
        newId: "new",
        blank,
        duplicate,
        normalize,
        validate,
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );

    expect(result.current.isNew).toBe(false);
    expect(result.current.saved).toEqual(ITEMS[0]);
    expect(result.current.draft).toEqual(ITEMS[0]);
    expect(result.current.dirty).toBe(false);
    expect(result.current.canSave).toBe(true);
    expect(result.current.schemaKey).toBe(0);

    // Editing marks dirty
    act(() => result.current.setDraft((d) => ({ ...d, name: "Alpha Edited" })));
    expect(result.current.dirty).toBe(true);

    // Schema error blocks saving even when there are no validation errors
    act(() => result.current.setSchemaError("Invalid JSON"));
    expect(result.current.canSave).toBe(false);

    // Discard resets draft, clears schemaError, and increments schemaKey
    act(() => result.current.discard());
    expect(result.current.draft).toEqual(ITEMS[0]);
    expect(result.current.dirty).toBe(false);
    expect(result.current.schemaError).toBeNull();
    expect(result.current.schemaKey).toBe(1);
    expect(result.current.canSave).toBe(true);
  });

  it("returns undefined saved and null draft while loading or when entity is missing", () => {
    const onSave = vi.fn(async (d: Entity) => d);
    const onDelete = vi.fn();

    const { result: loading } = renderHook(() =>
      useEntityEditor({
        data: undefined,
        id: "alpha",
        newId: "new",
        blank,
        duplicate,
        validate,
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );
    expect(loading.current.saved).toBeUndefined();
    expect(loading.current.draft).toBeNull();

    const { result: missing } = renderHook(() =>
      useEntityEditor({
        data: ITEMS,
        id: "does-not-exist",
        newId: "new",
        blank,
        duplicate,
        validate,
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );
    expect(missing.current.saved).toBeUndefined();
    expect(missing.current.draft).toBeNull();
  });

  it("suppresses issues on untouched new forms by default, or keeps warnings when showNewWarnings is true", () => {
    const onSave = vi.fn(async (d: Entity) => d);
    const onDelete = vi.fn();

    const { result: hidden } = renderHook(() =>
      useEntityEditor({
        data: ITEMS,
        id: "new",
        newId: "new",
        blank,
        duplicate,
        validate,
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );

    expect(hidden.current.isNew).toBe(true);
    expect(hidden.current.issues).toHaveLength(2);
    expect(hidden.current.shown).toEqual([]);
    expect(hidden.current.canSave).toBe(false);

    // Once edited, all issues are shown
    act(() => hidden.current.setDraft((d) => ({ ...d, tags: ["x"] })));
    expect(hidden.current.dirty).toBe(true);
    expect(hidden.current.shown).toHaveLength(1);
    expect(hidden.current.shown[0].field).toBe("name");

    // With showNewWarnings: true, warnings stay visible even before editing
    const { result: warnsOnly } = renderHook(() =>
      useEntityEditor({
        data: ITEMS,
        id: "new",
        newId: "new",
        blank,
        duplicate,
        validate,
        showNewWarnings: true,
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );
    expect(warnsOnly.current.shown).toEqual([{ field: "tags", level: "warn", message: "empty" }]);
  });

  it("duplicates from `?from=` and navigates to itemPath on new submit", async () => {
    location.hash = "#/items/new?from=alpha";
    navGate.check();

    const onSave = vi.fn(async (d: Entity) => ({ ...d, id: "copy-of-alpha" }));
    const onDelete = vi.fn();

    const { result } = renderHook(() =>
      useEntityEditor({
        data: ITEMS,
        id: "new",
        newId: "new",
        from: "alpha",
        blank,
        duplicate,
        validate,
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );

    expect(result.current.saved?.name).toBe("Copy of Alpha");
    expect(result.current.canSave).toBe(true);

    let ok = false;
    await act(async () => {
      ok = await result.current.submit();
    });
    expect(ok).toBe(true);
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(location.hash).toBe("#/items/copy-of-alpha");
  });

  it("returns false when submit is blocked or onSave rejects", async () => {
    const onSave = vi.fn(async () => {
      throw new Error("boom");
    });
    const onDelete = vi.fn();

    const { result } = renderHook(() =>
      useEntityEditor({
        data: ITEMS,
        id: "alpha",
        newId: "new",
        blank,
        duplicate,
        validate,
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );

    // Blocked by schemaError
    act(() => result.current.setSchemaError("bad"));
    let ok = true;
    await act(async () => {
      ok = await result.current.submit();
    });
    expect(ok).toBe(false);
    expect(onSave).not.toHaveBeenCalled();

    // Clears schemaError, then onSave rejects
    act(() => result.current.setSchemaError(null));
    await act(async () => {
      ok = await result.current.submit();
    });
    expect(ok).toBe(false);
    expect(onSave).toHaveBeenCalledTimes(1);
  });

  it("manages delete confirmation, cancelDelete reset, and remove navigation", () => {
    const onSave = vi.fn(async (d: Entity) => d);
    const onDelete = vi.fn((_id: string, onSuccess: () => void) => onSuccess());
    const onDeleteReset = vi.fn();

    const { result } = renderHook(() =>
      useEntityEditor({
        data: ITEMS,
        id: "alpha",
        newId: "new",
        blank,
        duplicate,
        validate,
        onSave,
        onDelete,
        onDeleteReset,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );

    act(() => result.current.setConfirmDelete(true));
    expect(result.current.confirmDelete).toBe(true);

    act(() => result.current.cancelDelete());
    expect(result.current.confirmDelete).toBe(false);
    expect(onDeleteReset).toHaveBeenCalledTimes(1);

    act(() => result.current.setConfirmDelete(true));
    act(() => result.current.remove());
    expect(onDelete).toHaveBeenCalledWith("alpha", expect.any(Function));
    expect(result.current.confirmDelete).toBe(false);
    expect(location.hash).toBe("#/items");
  });

  it("supports custom toDraftBase, fromSaved, toSaved, and keep options", () => {
    interface Base {
      id: string;
      label: string;
    }
    interface Keyed {
      id: string;
      label: string;
      uid: number;
    }

    const onSave = vi.fn(async (_d: Keyed, s: Entity) => s);
    const onDelete = vi.fn();
    const keep = vi.fn((_from: string, to: string) => to.startsWith("#/items/alpha?tab="));

    const { result } = renderHook(() =>
      useEntityEditor<Entity, Issue, Base, Keyed>({
        data: ITEMS,
        id: "alpha",
        newId: "new",
        blank,
        duplicate,
        toDraftBase: (e) => ({ id: e.id, label: e.name }),
        fromSaved: (b) => ({ ...b, uid: 42 }),
        toSaved: ({ id, label }) => ({ id, label }),
        keep,
        validate: (d) => (d.label ? [] : [{ field: "label", level: "error", message: "required" }]),
        onSave,
        onDelete,
        itemPath: (id) => `/items/${id}`,
        listPath: "/items",
      }),
    );

    expect(result.current.draft).toEqual({ id: "alpha", label: "Alpha", uid: 42 });
    act(() => result.current.setDraft((d) => ({ ...d, label: "Changed" })));
    expect(result.current.dirty).toBe(true);

    // Navigation matching `keep` is allowed even while dirty
    act(() => {
      location.hash = "#/items/alpha?tab=advanced";
      expect(navGate.check()).toBe(true);
    });
    expect(keep).toHaveBeenCalled();
    expect(result.current.guard.isPending).toBe(false);
  });
});
