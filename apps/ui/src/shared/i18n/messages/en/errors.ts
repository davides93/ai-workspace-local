// English messages for structured backend error codes and router exclusion codes.
import type { errorsIt } from "../it/errors";

export const errorsEn: Record<keyof typeof errorsIt, string> = {
  "error.wait_seconds": "{n, plural, one {# second} other {# seconds}}",
  "error.wait_minutes": "{n, plural, one {# minute} other {# minutes}}",
  "error.wait_hours": "{n, plural, one {# hour} other {# hours}}",

  "error.auth.token_rate_limited": "Too many invalid tokens from this address: try again in {wait}.",
  "error.auth.token_expired": "The token has expired: a new one is required.",
  "error.auth.token_revoked": "The token has been revoked: pair the device again or create a new token.",
  "error.auth.pairing_token_required": "A pairing token is required for network access.",
  "error.auth.no_token_to_leave": "No token to revoke: this request is not using one.",
  "error.auth.owner_token_over_lan":
    "This computer's token, when used from another device without TLS, only has paired-device permissions: open AI Workspace on this computer, enable TLS (server.tls), or pair the device again.",
  "error.auth.gateway_scope_denied":
    "This app token lacks permission for this service: create one with the required scope in Security → Access & network.",
  "error.auth.insufficient_scope":
    "This token lacks permission for this action: full access from this computer is required.",
  "error.auth.direct_url_denied":
    "This token lacks permission to inspect direct URLs: full access from this computer is required.",

  "error.pair.invalid_code": "Invalid pairing code.",
  "error.pair.rate_limited": "Too many failed pairing attempts: try again in {wait}.",

  "error.http.not_found": "Route not found.",
  "error.http.method_not_allowed": "Method not allowed for this route.",

  "error.request.invalid_data": "Invalid request data: {detail}",
  "error.request.invalid_json": "Invalid JSON: {detail}",
  "error.request.missing_json_content_type": "Content-Type: application/json header is required.",
  "error.request.payload_too_large": "Request body is too large.",
  "error.request.unreadable_body": "Could not read the request body.",
  "error.request.invalid_query": "Invalid query parameters: {detail}",
  "error.request.invalid_path": "Invalid path parameters: {detail}",

  "error.run.runtime_unavailable": "Runtime unavailable: {detail}",

  "error.router.insufficient_memory":
    "insufficient memory: needs ~{need} even at context {min_context}, only ~{have} available",
  "error.router.remote_disallowed": "another device or remote server: the profile does not allow remote runtimes",
  "error.router.not_implemented": "not yet implemented in this version",
  "error.router.unsupported": "not supported on this system",
  "error.router.unsupported_detail": "{detail}",
  "error.router.native_plugin_required": "requires the native app plugin",
  "error.router.not_installed": "not installed",
  "error.router.not_installed_hint": "not installed ({hint})",
  "error.router.unreachable": "unreachable",
  "error.router.stopped_detail": "{detail}",
  "error.router.error": "in error state",
  "error.router.error_detail": "{detail}",
  "error.router.recent_failure": "recently failed with this model: {detail}",
  "error.router.missing_accelerator": "requires {required}, which is not present here",
  "error.router.incompatible_accelerator":
    "requires {required}, which is not among available accelerators ({available})",
  "error.router.no_paired_devices": "no paired devices",
  "error.router.no_paired_device_for_model": "no paired device offers this model",
  "error.router.peer_insufficient_memory":
    "no paired device has enough memory for this model: needs ~{need}, largest has ~{best}",
  "error.router.no_remote_model": "no remote model configured or detected on the endpoint",
};
