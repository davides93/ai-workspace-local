import { type MessageKey, t } from "../i18n";
import { formatMb } from "../lib/format";

export type ErrorParams = Record<string, unknown>;

const HTTP_ERROR_KEYS: Record<string, MessageKey> = {
  "auth.token_rate_limited": "error.auth.token_rate_limited",
  "auth.token_expired": "error.auth.token_expired",
  "auth.token_revoked": "error.auth.token_revoked",
  "auth.pairing_token_required": "error.auth.pairing_token_required",
  "auth.no_token_to_leave": "error.auth.no_token_to_leave",
  "auth.owner_token_over_lan": "error.auth.owner_token_over_lan",
  "auth.gateway_scope_denied": "error.auth.gateway_scope_denied",
  "auth.insufficient_scope": "error.auth.insufficient_scope",
  "auth.direct_url_denied": "error.auth.direct_url_denied",
  "pair.invalid_code": "error.pair.invalid_code",
  "pair.rate_limited": "error.pair.rate_limited",
  "http.not_found": "error.http.not_found",
  "http.method_not_allowed": "error.http.method_not_allowed",
  "request.invalid_data": "error.request.invalid_data",
  "request.invalid_json": "error.request.invalid_json",
  "request.missing_json_content_type": "error.request.missing_json_content_type",
  "request.payload_too_large": "error.request.payload_too_large",
  "request.unreadable_body": "error.request.unreadable_body",
  "request.invalid_query": "error.request.invalid_query",
  "request.invalid_path": "error.request.invalid_path",
  cloud_egress_blocked: "error.cloud_egress_blocked",
};

const ROUTER_EXCLUSION_KEYS: Record<string, MessageKey> = {
  "router.insufficient_memory": "error.router.insufficient_memory",
  "router.remote_disallowed": "error.router.remote_disallowed",
  "router.not_implemented": "error.router.not_implemented",
  "router.unsupported": "error.router.unsupported",
  "router.unsupported_detail": "error.router.unsupported_detail",
  "router.native_plugin_required": "error.router.native_plugin_required",
  "router.not_installed": "error.router.not_installed",
  "router.not_installed_hint": "error.router.not_installed_hint",
  "router.unreachable": "error.router.unreachable",
  "router.stopped_detail": "error.router.stopped_detail",
  "router.error": "error.router.error",
  "router.error_detail": "error.router.error_detail",
  "router.recent_failure": "error.router.recent_failure",
  "router.missing_accelerator": "error.router.missing_accelerator",
  "router.incompatible_accelerator": "error.router.incompatible_accelerator",
  "router.no_paired_devices": "error.router.no_paired_devices",
  "router.no_paired_device_for_model": "error.router.no_paired_device_for_model",
  "router.peer_insufficient_memory": "error.router.peer_insufficient_memory",
  "router.no_remote_model": "error.router.no_remote_model",
};

/** Formats a retry wait duration in seconds using the active UI locale. */
export function formatWaitSeconds(seconds: number): string {
  const s = Math.max(0, Math.ceil(seconds));
  if (s < 120) return t("error.wait_seconds", { n: s });
  if (s < 7200) return t("error.wait_minutes", { n: Math.ceil(s / 60) });
  return t("error.wait_hours", { n: Math.ceil(s / 3600) });
}

function asNumber(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

function asString(v: unknown): string | undefined {
  return typeof v === "string" ? v : undefined;
}

/**
 * Translates a structured backend HTTP `error_code` + `error_params` in the active UI locale.
 * Falls back to `fallback` (the raw `error` string) when `code` is missing or unknown.
 */
export function translateApiError(code?: string, params?: ErrorParams, fallback = ""): string {
  if (!code) return fallback;
  const key = HTTP_ERROR_KEYS[code];
  if (!key) return fallback;
  const i18nParams: Record<string, string | number> = {};
  if (params) {
    const retryAfter = asNumber(params.retry_after_s);
    if (retryAfter !== undefined) {
      i18nParams.wait = formatWaitSeconds(retryAfter);
      i18nParams.retry_after_s = retryAfter;
    }
    for (const [k, v] of Object.entries(params)) {
      if (typeof v === "string" || typeof v === "number") i18nParams[k] = v;
      else if (v !== null && v !== undefined) i18nParams[k] = String(v);
    }
  }
  return t(key, i18nParams);
}

export interface ErrorBody {
  error?: unknown;
  error_code?: unknown;
  error_params?: unknown;
  code?: unknown;
  params?: unknown;
}

export interface ParsedApiError {
  message: string;
  code?: string;
  params?: ErrorParams;
}

/**
 * Extracts structured `code`, non-array `params`, and localized `message` from an unknown
 * API error payload, falling back to `fallback` when no string error message is present.
 */
export function parseApiErrorBody(body: unknown, fallback: string): ParsedApiError {
  if (!body || typeof body !== "object" || Array.isArray(body)) {
    return { message: fallback };
  }
  const b = body as ErrorBody;
  const rawMsg = typeof b.error === "string" ? b.error : fallback;
  const code = typeof b.error_code === "string" ? b.error_code : typeof b.code === "string" ? b.code : undefined;
  const rawParams = b.error_params ?? b.params;
  const params =
    rawParams && typeof rawParams === "object" && !Array.isArray(rawParams) ? (rawParams as ErrorParams) : undefined;
  return {
    message: translateApiError(code, params, rawMsg),
    code,
    params,
  };
}

/**
 * Formats a router exclusion reason in the active UI locale using `reason_code` + `reason_params`,
 * falling back to the legacy `reason` string when no known code is present.
 */
export function formatRouteExclusion(ex: {
  reason?: string;
  reason_code?: string;
  reason_params?: ErrorParams;
}): string {
  const code = ex.reason_code;
  const key = code ? ROUTER_EXCLUSION_KEYS[code] : undefined;
  if (!key) return ex.reason ?? "";
  const params = ex.reason_params ?? {};
  const i18nParams: Record<string, string | number> = {};
  const needMb = asNumber(params.need_mb);
  if (needMb !== undefined) i18nParams.need = formatMb(needMb);
  const haveMb = asNumber(params.have_mb);
  if (haveMb !== undefined) i18nParams.have = formatMb(haveMb);
  const bestMb = asNumber(params.best_mb);
  if (bestMb !== undefined) i18nParams.best = formatMb(bestMb);
  for (const [k, v] of Object.entries(params)) {
    const s = asString(v);
    const n = asNumber(v);
    if (s !== undefined) i18nParams[k] = s;
    else if (n !== undefined) i18nParams[k] = n;
  }
  return t(key, i18nParams);
}
