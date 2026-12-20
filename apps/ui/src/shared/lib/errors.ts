import { ApiError } from "../api/http";
import { type MessageKey, type Params, t } from "../i18n";

const CODE_MESSAGES: Record<string, MessageKey> = {
  cloud_egress_blocked: "error.cloud_egress_blocked",
};

/** Human readable message of anything that was thrown. */
export function errorMessage(e: unknown): string {
  // Browser network failures have English, engine-specific wording: say it in the interface language.
  if (e instanceof TypeError && /failed to fetch|networkerror|load failed|network request failed/i.test(e.message))
    return t("common.error_network");
  if (
    e &&
    typeof e === "object" &&
    "name" in e &&
    ((e as { name: unknown }).name === "TimeoutError" || (e as { name: unknown }).name === "AbortError")
  ) {
    return t("common.error_timeout");
  }
  if (e instanceof ApiError && e.code && e.code in CODE_MESSAGES) {
    const params: Params = {};
    for (const [k, v] of Object.entries(e.params ?? {})) {
      if (typeof v === "string" || typeof v === "number") params[k] = v;
      else if (v !== null && v !== undefined) params[k] = String(v);
    }
    return t(CODE_MESSAGES[e.code], params);
  }
  if (e instanceof Error && e.message) return e.message;
  if (typeof e === "string" && e) return e;
  if (e && typeof e === "object" && "message" in e && typeof (e as { message: unknown }).message === "string")
    return (e as { message: string }).message;
  return t("common.error_unknown");
}

/** HTTP status carried by an `ApiError`, when there is one. */
export function errorStatus(e: unknown): number | undefined {
  const s = e && typeof e === "object" ? (e as { status?: unknown }).status : undefined;
  return typeof s === "number" ? s : undefined;
}

/** 401: this browser must pair with the device before it can talk to the API. */
export function isUnauthorized(e: unknown): boolean {
  return errorStatus(e) === 401;
}

/** 404: the thing is gone (a session or an MCP server deleted from another client, an unknown path). */
export function isNotFound(e: unknown): boolean {
  return errorStatus(e) === 404;
}

/** 403: this device may not do it (a paired device and the owner's routes, for one). */
export function isForbidden(e: unknown): boolean {
  return errorStatus(e) === 403;
}

/** Waits for `p` and treats a 404 as success: deleting what is already gone has done what was asked. */
export async function ignoreNotFound(p: Promise<unknown>): Promise<void> {
  try {
    await p;
  } catch (e) {
    if (!isNotFound(e)) throw e;
  }
}
