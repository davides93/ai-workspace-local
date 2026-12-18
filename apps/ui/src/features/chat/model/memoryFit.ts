import type { LocalModel } from "../../../shared/api/types";

import { t } from "../../../shared/i18n";

/** What to tell the person when the model that answers will not run comfortably on this device. */
export interface MemoryFitNotice {
  /** `no`: it will not fit; `tight`: it fits only just, so the chat may slow down or stop on a long context. */
  fit: "tight" | "no";
  title: string;
  /** The backend's own reason (free and used memory, size), when it gave one. */
  detail: string;
}

/** Resolves a profile's model reference against installed models by id or name (matching the engine's ModelResolver). */
export function findLocalModel(
  models: readonly LocalModel[] | undefined,
  modelRef: string | null | undefined,
): LocalModel | undefined {
  if (!models || !modelRef) return undefined;
  return models.find((m) => m.id === modelRef || m.name === modelRef);
}

/** Nothing when the model is unknown, system-provided, not rated, or fits well. */
export function memoryFitNotice(model: LocalModel | undefined): MemoryFitNotice | null {
  if (!model || (model.fit !== "tight" && model.fit !== "no")) return null;
  return {
    fit: model.fit,
    title: t(model.fit === "no" ? "chat.opz_memoria_no" : "chat.opz_memoria_stretta"),
    detail: model.fit_detail,
  };
}
