import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useApi } from "../../../shared/api/context";
import { ApiError } from "../../../shared/api/http";
import type { GatewayLogEntry, GatewayProtocol } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import {
  Button,
  CodeBlock,
  CopyButton,
  EmptyState,
  Icon,
  Input,
  Led,
  Panel,
  Pill,
  type PillTone,
  Toggle,
} from "../../../shared/ui";

type ProtocolFilter = "all" | GatewayProtocol | "errors";

const MAX_BUFFER = 500;

function formatShortTime(ts: string): string {
  const idx = ts.indexOf("T");
  if (idx >= 0 && ts.length >= idx + 9) {
    return ts.slice(idx + 1, idx + 9);
  }
  return ts;
}

function protocolLabel(protocol: GatewayProtocol): string {
  switch (protocol) {
    case "openai":
      return t("integrations.live_filter_openai");
    case "anthropic":
      return t("integrations.live_filter_anthropic");
    case "audio":
      return t("integrations.live_filter_audio");
  }
}

function protocolTone(protocol: GatewayProtocol): PillTone {
  switch (protocol) {
    case "openai":
      return "info";
    case "anthropic":
      return "warn";
    case "audio":
      return "neutral";
  }
}

function statusToneFor(status: number): PillTone {
  if (status >= 500) return "crit";
  if (status >= 400) return "warn";
  if (status >= 200 && status < 300) return "ok";
  return "neutral";
}

function formatLatency(ms: number): string {
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)}s`;
  return `${ms}ms`;
}

function formatTokens(entry: GatewayLogEntry): string {
  if (entry.prompt_tokens == null && entry.completion_tokens == null) return "—";
  return `${entry.prompt_tokens ?? 0} / ${entry.completion_tokens ?? 0}`;
}

function prettyBody(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

/** An entry without what exists only because capture was on: the bodies and the text of an error, which may quote them. */
function withoutCapture(entry: GatewayLogEntry): GatewayLogEntry {
  return { ...entry, request_body: undefined, response_body: undefined, error: undefined, truncated: false };
}

export function LiveTrafficPanel() {
  const api = useApi();
  const [entries, setEntries] = useState<GatewayLogEntry[]>([]);
  const [capacity, setCapacity] = useState<number>(MAX_BUFFER);
  // `null`: the server has not said it, or a change may have reached it or not. Never shown as off.
  const [capture, setCapture] = useState<boolean | null>(null);
  const captureRef = useRef(capture);
  captureRef.current = capture;
  // The server has said it, and nothing may have been missed since.
  const confirmedRef = useRef(false);
  // A change is on its way: a snapshot read meanwhile may say either state, and one is always read after it.
  const changingRef = useRef(false);
  const [captureBusy, setCaptureBusy] = useState(false);
  const [connected, setConnected] = useState(false);
  const [paused, setPaused] = useState(false);
  const [forbidden, setForbidden] = useState(false);
  const [filter, setFilter] = useState<ProtocolFilter>("all");
  const [search, setSearch] = useState("");
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const pausedRef = useRef(paused);
  pausedRef.current = paused;
  const loadSeq = useRef(0);
  // The live stream in use. Turning capture off and emptying the log open a new one: what the old one still has on its
  // way was written before, texts included.
  const streamRef = useRef(0);
  const [stream, setStream] = useState(0);
  // Entries that arrive while a snapshot is on its way: it may not have them.
  const arrivedRef = useRef<GatewayLogEntry[]>([]);

  const mergeEntry = useCallback((incoming: GatewayLogEntry) => {
    arrivedRef.current = [incoming, ...arrivedRef.current].slice(0, MAX_BUFFER);
    setEntries((prev) => {
      if (prev.some((e) => e.id === incoming.id)) return prev;
      return [incoming, ...prev].slice(0, MAX_BUFFER);
    });
  }, []);

  const loadSnapshot = useCallback(async () => {
    if (changingRef.current) return;
    const seq = ++loadSeq.current;
    arrivedRef.current = [];
    try {
      const snap = await api.gatewayLogs();
      if (seq !== loadSeq.current) return;
      const byId = new Map(snap.entries.map((e) => [e.id, e]));
      setForbidden(false);
      setEntries((prev) => {
        // Paused: the same rows, without what the server has deleted.
        if (pausedRef.current && prev.length > 0) return prev.flatMap((e) => byId.get(e.id) ?? []);
        // The snapshot is oldest first, the table newest first.
        const arrived = arrivedRef.current.filter((e) => !byId.has(e.id));
        const newer = snap.capture_payloads ? arrived : arrived.map(withoutCapture);
        return [...newer, ...[...snap.entries].reverse()].slice(0, MAX_BUFFER);
      });
      confirmedRef.current = true;
      setCapture(snap.capture_payloads);
      setCapacity(snap.capacity || MAX_BUFFER);
    } catch (err) {
      if (seq !== loadSeq.current) return;
      if (err instanceof ApiError && (err.status === 401 || err.status === 403)) {
        setForbidden(true);
      }
      if (!confirmedRef.current) setCapture(null);
    }
  }, [api]);

  /** Drops what is still on its way and reads the log again on a new stream. */
  const restart = useCallback(() => {
    loadSeq.current++;
    arrivedRef.current = [];
    setStream(++streamRef.current);
  }, []);

  useEffect(() => {
    let active = true;
    const current = () => active && stream === streamRef.current;
    /** Something may have been missed, a change of the switch too. */
    const catchUp = () => {
      confirmedRef.current = false;
      void loadSnapshot();
    };
    void loadSnapshot();

    const unsub = api.subscribeGatewayLogs?.(
      (entry) => {
        if (!current()) return;
        // No texts while the switch says off: either it was turned on from elsewhere, and the log read again has them, or
        // they were on their way when it was turned off.
        const unexpected = captureRef.current === false && Boolean(entry.request_body || entry.response_body);
        if (!pausedRef.current) mergeEntry(unexpected ? withoutCapture(entry) : entry);
        if (unexpected) catchUp();
      },
      (isConnected) => {
        if (current()) setConnected(isConnected);
      },
      () => {
        if (current()) catchUp();
      },
    );

    return () => {
      active = false;
      loadSeq.current++;
      unsub?.();
    };
  }, [api, stream, mergeEntry, loadSnapshot]);

  const handleToggleCapture = async (next: boolean) => {
    setCaptureBusy(true);
    changingRef.current = true;
    // A snapshot asked for before this change has the old switch and the old texts.
    loadSeq.current++;
    // The server applies it before its answer arrives: on until it says off.
    setCapture(true);
    let confirmed: boolean | null = null;
    try {
      confirmed = (await api.setGatewayLogCapture(next)).capture_payloads;
      toast(confirmed ? t("integrations.live_capture_on") : t("integrations.live_capture_off"));
    } catch (err) {
      toast(errorMessage(err), "crit");
    }
    changingRef.current = false;
    setCaptureBusy(false);
    setCapture(confirmed);
    confirmedRef.current = confirmed !== null;
    if (confirmed) {
      void loadSnapshot();
      return;
    }
    // The server has just deleted what it captured. Drop it here at once, even if the reload fails; the new stream
    // reloads the log, which brings back the errors it can still show.
    if (confirmed === false) setEntries((prev) => prev.map(withoutCapture));
    restart();
  };

  const handleClear = async () => {
    try {
      await api.clearGatewayLogs();
      setEntries([]);
      setExpandedId(null);
      toast(t("integrations.live_cleared"));
    } catch (err) {
      toast(errorMessage(err), "crit");
    }
    // Also after an error: the log may be empty all the same.
    restart();
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return entries.filter((e) => {
      if (filter === "errors" && e.status < 400) return false;
      if (filter !== "all" && filter !== "errors" && e.protocol !== filter) return false;
      if (q) {
        const hay =
          `${e.method} ${e.path} ${e.requested_model ?? ""} ${e.resolved_model ?? ""} ${e.status} ${e.error ?? ""}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [entries, filter, search]);

  const errorCount = useMemo(() => entries.filter((e) => e.status >= 400).length, [entries]);

  if (forbidden) {
    return (
      <Panel>
        <EmptyState icon="lock" title={t("integrations.live_title")} description={t("integrations.live_owner_only")} />
      </Panel>
    );
  }

  const filterOptions: { id: ProtocolFilter; label: string; count?: number }[] = [
    { id: "all", label: t("integrations.live_filter_all"), count: entries.length },
    { id: "openai", label: t("integrations.live_filter_openai") },
    { id: "anthropic", label: t("integrations.live_filter_anthropic") },
    { id: "audio", label: t("integrations.live_filter_audio") },
    { id: "errors", label: t("integrations.live_filter_errors"), count: errorCount > 0 ? errorCount : undefined },
  ];

  const statusLedTone = paused ? "warn" : connected ? "ok" : "off";
  const statusText = paused
    ? t("integrations.live_paused")
    : connected
      ? t("integrations.live_streaming")
      : t("integrations.live_disconnected");

  return (
    <Panel className="live-traffic">
      <div className="live-toolbar">
        <div className="live-toolbar-top">
          <div className="live-status-group">
            <Pill tone={paused ? "warn" : connected ? "ok" : "neutral"}>
              <Led tone={statusLedTone} decorative />
              <span>{statusText}</span>
            </Pill>
            <span className="muted live-buffer-note">{t("integrations.live_buffer_note", { capacity })}</span>
          </div>
          <div className="live-actions">
            <div className="live-capture-control">
              {capture === null ? (
                <>
                  <span className="live-capture-label">{t("integrations.live_capture_unknown")}</span>
                  <Button size="sm" variant="ghost" onClick={() => void loadSnapshot()}>
                    {t("ui.riprova")}
                  </Button>
                </>
              ) : (
                <>
                  <Toggle
                    checked={capture}
                    onChange={(v) => void handleToggleCapture(v)}
                    disabled={captureBusy}
                    label={t("integrations.live_capture_payloads")}
                  />
                  <span className="live-capture-label">{t("integrations.live_capture_payloads")}</span>
                </>
              )}
            </div>
            <Button size="sm" variant="ghost" icon={paused ? "play" : "pause"} onClick={() => setPaused((p) => !p)}>
              {paused ? t("integrations.live_resume") : t("integrations.live_pause")}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              icon="trash"
              disabled={entries.length === 0}
              onClick={() => void handleClear()}
            >
              {t("integrations.live_clear")}
            </Button>
          </div>
        </div>

        <div className="live-toolbar-filters">
          <div className="live-filter-pills" role="group" aria-label={t("integrations.live_col_protocol")}>
            {filterOptions.map((opt) => (
              <button
                key={opt.id}
                type="button"
                className={`live-filter-btn${filter === opt.id ? " is-active" : ""}`}
                aria-pressed={filter === opt.id}
                onClick={() => setFilter(opt.id)}
              >
                <span>{opt.label}</span>
                {opt.count !== undefined && <span className="live-filter-count">{opt.count}</span>}
              </button>
            ))}
          </div>
          <div className="live-search">
            <Icon name="search" size={14} className="live-search-icon" />
            <Input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t("integrations.live_search_placeholder")}
              aria-label={t("integrations.live_search_placeholder")}
            />
          </div>
        </div>
      </div>

      {entries.length === 0 ? (
        <EmptyState
          icon="activity"
          title={t("integrations.live_empty_title")}
          description={t("integrations.live_empty_body")}
        />
      ) : filtered.length === 0 ? (
        <EmptyState icon="search" title={t("integrations.live_empty_filtered")} />
      ) : (
        <div className="live-table-wrap">
          <table className="live-table">
            <thead>
              <tr>
                <th>{t("integrations.live_col_time")}</th>
                <th>{t("integrations.live_col_protocol")}</th>
                <th>{t("integrations.live_col_request")}</th>
                <th>{t("integrations.live_col_model")}</th>
                <th>{t("integrations.live_col_status")}</th>
                <th className="num">{t("integrations.live_col_latency")}</th>
                <th className="num">{t("integrations.live_col_tokens")}</th>
              </tr>
            </thead>
            <tbody>
              {filtered.map((entry) => {
                const expanded = expandedId === entry.id;
                const headers = Object.entries(entry.headers ?? {});
                const modelLabel = entry.requested_model ?? entry.resolved_model ?? "—";
                return (
                  <Fragment key={entry.id}>
                    <tr
                      className={`live-row${expanded ? " is-expanded" : ""}${entry.status >= 400 ? " is-error" : ""}`}
                      onClick={() => setExpandedId(expanded ? null : entry.id)}
                    >
                      <td className="mono live-cell-time">
                        <button
                          type="button"
                          className="live-row-toggle"
                          aria-expanded={expanded}
                          onClick={(ev) => {
                            ev.stopPropagation();
                            setExpandedId(expanded ? null : entry.id);
                          }}
                        >
                          <Icon name={expanded ? "down" : "forward"} size={13} />
                          <span>{formatShortTime(entry.timestamp)}</span>
                        </button>
                      </td>
                      <td>
                        <Pill tone={protocolTone(entry.protocol)}>{protocolLabel(entry.protocol)}</Pill>
                      </td>
                      <td className="mono live-cell-req">
                        <span className="live-method">{entry.method}</span>{" "}
                        <span className="live-path">{entry.path}</span>
                      </td>
                      <td className="mono live-cell-model" title={modelLabel}>
                        {modelLabel}
                      </td>
                      <td>
                        <Pill tone={statusToneFor(entry.status)}>{entry.status}</Pill>
                      </td>
                      <td className="mono num">{formatLatency(entry.latency_ms)}</td>
                      <td className="mono num">{formatTokens(entry)}</td>
                    </tr>
                    {expanded && (
                      <tr className="live-detail-row">
                        <td colSpan={7}>
                          <div className="live-inspector">
                            <div className="live-inspector-head">
                              <div className="live-inspector-meta mono">
                                <span>
                                  {entry.method} {entry.path}
                                </span>
                                <span className="muted">· {entry.timestamp}</span>
                              </div>
                              <CopyButton
                                text={JSON.stringify(entry, null, 2)}
                                label={t("integrations.live_copy_json")}
                              />
                            </div>

                            {entry.error && (
                              <div className="live-error-banner" role="alert">
                                <Icon name="alert" size={15} />
                                <span className="mono">{entry.error}</span>
                              </div>
                            )}

                            <div className="live-inspector-grid">
                              <div className="live-card">
                                <h4>{t("integrations.live_sanitized_headers")}</h4>
                                {headers.length === 0 ? (
                                  <p className="muted">{t("integrations.live_no_headers")}</p>
                                ) : (
                                  <dl className="live-kv">
                                    {headers.map(([k, v]) => (
                                      <div key={k} className="live-kv-row">
                                        <dt className="mono">{k}</dt>
                                        <dd className="mono">{v}</dd>
                                      </div>
                                    ))}
                                  </dl>
                                )}
                              </div>

                              <div className="live-card">
                                <h4>{t("integrations.live_timing_breakdown")}</h4>
                                <dl className="live-kv">
                                  <div className="live-kv-row">
                                    <dt>{t("integrations.live_total_latency")}</dt>
                                    <dd className="mono">{formatLatency(entry.latency_ms)}</dd>
                                  </div>
                                  <div className="live-kv-row">
                                    <dt>{t("integrations.live_ttft")}</dt>
                                    <dd className="mono">
                                      {entry.ttft_ms != null ? formatLatency(entry.ttft_ms) : "—"}
                                    </dd>
                                  </div>
                                  <div className="live-kv-row">
                                    <dt>{t("integrations.live_throughput")}</dt>
                                    <dd className="mono">
                                      {entry.tokens_per_sec != null ? `${entry.tokens_per_sec.toFixed(1)} tok/s` : "—"}
                                    </dd>
                                  </div>
                                  <div className="live-kv-row">
                                    <dt>{t("integrations.live_col_tokens")}</dt>
                                    <dd className="mono">{formatTokens(entry)}</dd>
                                  </div>
                                  <div className="live-kv-row">
                                    <dt>{t("integrations.live_stream_mode")}</dt>
                                    <dd>
                                      {entry.stream
                                        ? t("integrations.live_stream_yes")
                                        : t("integrations.live_stream_no")}
                                    </dd>
                                  </div>
                                  {entry.resolved_model && (
                                    <div className="live-kv-row">
                                      <dt>{t("integrations.live_resolved_model")}</dt>
                                      <dd className="mono">{entry.resolved_model}</dd>
                                    </div>
                                  )}
                                </dl>
                              </div>
                            </div>

                            {entry.request_body || entry.response_body ? (
                              <div className="live-payloads">
                                {entry.truncated && <Pill tone="warn">{t("integrations.live_payload_truncated")}</Pill>}
                                {entry.request_body && (
                                  <div className="live-payload-block">
                                    <h4>{t("integrations.live_request_body")}</h4>
                                    <CodeBlock code={prettyBody(entry.request_body)} lang="json" />
                                  </div>
                                )}
                                {entry.response_body && (
                                  <div className="live-payload-block">
                                    <h4>{t("integrations.live_response_body")}</h4>
                                    <CodeBlock code={prettyBody(entry.response_body)} lang="json" />
                                  </div>
                                )}
                              </div>
                            ) : (
                              capture === false && (
                                <p className="muted live-payload-hint">{t("integrations.live_payload_off_hint")}</p>
                              )
                            )}
                          </div>
                        </td>
                      </tr>
                    )}
                  </Fragment>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}
