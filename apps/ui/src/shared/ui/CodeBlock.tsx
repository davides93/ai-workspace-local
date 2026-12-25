import { useEffect, useId, useMemo, useRef, useState } from "react";
import { t, t as tr } from "../i18n";
import { copyText } from "../lib/clipboard";
import { cx } from "../lib/cx";
import { useLiveAnnouncement } from "../lib/liveStatus";
import {
  buildPreviewSandbox,
  buildSrcdoc,
  downloadPreviewFile,
  loadMermaid,
  previewKindFor,
  type ZoomLevel,
} from "./codePreview";
import { Field, Input } from "./Field";
import { grammarFor } from "./highlight/languages";
import { useHighlight } from "./highlight/useHighlight";
import { Icon } from "./Icon";
import { LiveStatus } from "./LiveStatus";
import { ScrollRegion } from "./ScrollRegion";
import { Segmented } from "./Segmented";

const ZOOM_STEPS = [0.5, 0.75, 1, 1.25, 1.5, 2, 2.5, 3] as const;

function stepZoom(current: ZoomLevel, direction: -1 | 1): number {
  const base = current === "fit" ? 1 : current;
  if (direction > 0) {
    return ZOOM_STEPS.find((z) => z > base) ?? ZOOM_STEPS[ZOOM_STEPS.length - 1];
  }
  for (let i = ZOOM_STEPS.length - 1; i >= 0; i--) {
    if (ZOOM_STEPS[i] < base) return ZOOM_STEPS[i];
  }
  return ZOOM_STEPS[0];
}

/** Copy button with a short "Copiato" confirmation. */
export function CopyButton({
  text,
  label = tr("ui.copia"),
  className,
}: {
  text: string;
  label?: string;
  className?: string;
}) {
  const [done, setDone] = useState(false);
  const live = useLiveAnnouncement();
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );
  const copy = async () => {
    if (await copyText(text)) {
      setDone(true);
      live.announce(t("ui.copiato"));
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setDone(false), 1600);
    }
  };
  return (
    <>
      <button type="button" className={cx("btn sm", className)} onClick={() => void copy()}>
        <Icon name={done ? "check" : "copy"} size={14} />
        {done ? t("ui.copiato") : label}
      </button>
      <LiveStatus message={live.message} />
    </>
  );
}

/**
 * Code or command snippet with a copy button. `lang` (the language of a Markdown fence, or given by the caller) colours it
 * when there is a grammar for it; the grammars load on demand, and the text is the same plain or coloured (what is copied and
 * what a screen reader reads never changes).
 *
 * When `lang` is `html`, `htm`, `svg`, or `mermaid` (case-insensitive), also offers an inline Code/Preview toggle once
 * streaming completes: HTML/SVG render in a sandboxed `srcdoc` iframe (with strict CSP and opt-in scripts), while Mermaid
 * lazy-loads the local Mermaid engine and falls back to highlighted code on syntax errors.
 */
export function CodeBlock({
  code,
  title,
  label,
  lang,
  streaming = false,
}: {
  code: string;
  title?: string;
  /** Accessible name for the scrollable code region when content overflows; defaults to `title` or localized fallback. */
  label?: string;
  lang?: string;
  streaming?: boolean;
}) {
  const tokens = useHighlight(code, lang, !streaming);
  const grammar = grammarFor(lang);
  const kind = previewKindFor(lang);
  const regionLabel = label?.trim() || title?.trim() || t("ui.blocco_di_codice");

  const [userMode, setUserMode] = useState<"code" | "preview" | null>(null);
  const [allowScripts, setAllowScripts] = useState(false);
  const [zoom, setZoom] = useState<ZoomLevel>("fit");
  const [mermaidSvg, setMermaidSvg] = useState<string | null>(null);
  const [mermaidError, setMermaidError] = useState<string | null>(null);

  const reactId = useId();
  const renderSeq = useRef(0);

  const effectiveMode: "code" | "preview" =
    !kind || streaming
      ? "code"
      : kind === "mermaid" && mermaidError !== null
        ? "code"
        : (userMode ?? (kind === "mermaid" ? "preview" : "code"));

  // Reset Mermaid error when source changes so updated code can re-render.
  useEffect(() => {
    setMermaidError(null);
  }, [code]);

  // Lazy-load and render Mermaid diagrams only after streaming completes and preview mode is active.
  useEffect(() => {
    if (kind !== "mermaid" || streaming || effectiveMode !== "preview") return;
    let alive = true;
    const seq = ++renderSeq.current;
    const safeBase = reactId.replace(/[^a-zA-Z0-9_-]/g, "");
    const diagramId = `mmd-${safeBase}-${seq}`;

    setMermaidSvg(null);
    loadMermaid()
      .then((api) => api.render(diagramId, code))
      .then(({ svg }) => {
        if (!alive) return;
        setMermaidSvg(svg);
        setMermaidError(null);
      })
      .catch((err: unknown) => {
        if (typeof document !== "undefined") {
          document.getElementById(diagramId)?.remove();
          document.getElementById(`d${diagramId}`)?.remove();
        }
        if (!alive) return;
        const msg = err instanceof Error ? err.message : String(err);
        setMermaidSvg(null);
        setMermaidError(msg || t("ui.errore"));
      });

    return () => {
      alive = false;
    };
  }, [kind, streaming, effectiveMode, code, reactId]);

  const srcdoc = useMemo(() => {
    if ((kind !== "html" && kind !== "svg") || effectiveMode !== "preview") return "";
    return buildSrcdoc(code, kind, allowScripts, kind === "svg" ? zoom : "fit");
  }, [kind, effectiveMode, code, allowScripts, zoom]);

  const modeOptions = useMemo(
    () => [
      { id: "code" as const, label: t("ui.preview_code") },
      { id: "preview" as const, label: t("ui.preview_preview"), disabled: streaming },
    ],
    [streaming],
  );

  const handleModeChange = (next: "code" | "preview") => {
    if (next === "preview") setMermaidError(null);
    setUserMode(next);
  };

  return (
    <div className="codeblock">
      <div className="codeblock-head">
        <span className="codeblock-title">{title}</span>
        <div className="codeblock-actions">
          {kind && (
            <Segmented
              className="codeblock-mode"
              label={t("ui.preview_mode")}
              options={modeOptions}
              value={effectiveMode}
              onChange={handleModeChange}
            />
          )}
          {(kind === "html" || kind === "svg") && (
            <button type="button" className="btn sm" onClick={() => downloadPreviewFile(code, kind)}>
              <Icon name="download" size={14} />
              {t("ui.preview_download")}
            </button>
          )}
          <CopyButton text={code} />
        </div>
      </div>

      {kind === "mermaid" && mermaidError && (
        <div className="codeblock-error" role="alert">
          <Icon name="alert" size={14} />
          <span>{t("ui.preview_mermaid_error", { error: mermaidError })}</span>
        </div>
      )}

      {effectiveMode === "preview" && kind ? (
        <div className="codeblock-preview">
          <div className="codeblock-preview-bar">
            {(kind === "html" || kind === "svg") && (
              <button
                type="button"
                className={cx("btn sm", allowScripts && "active")}
                aria-pressed={allowScripts}
                title={t("ui.preview_scripts_hint")}
                onClick={() => setAllowScripts((v) => !v)}
              >
                <Icon name="play" size={14} />
                {allowScripts ? t("ui.preview_scripts_enabled") : t("ui.preview_run_scripts")}
              </button>
            )}
            {(kind === "svg" || kind === "mermaid") && (
              <div className="codeblock-zoom" role="group" aria-label={t("ui.preview_zoom_fit")}>
                <button
                  type="button"
                  className="btn sm"
                  aria-label={t("ui.preview_zoom_out")}
                  title={t("ui.preview_zoom_out")}
                  onClick={() => setZoom((z) => stepZoom(z, -1))}
                >
                  −
                </button>
                <button
                  type="button"
                  className={cx("btn sm", zoom === "fit" && "active")}
                  aria-pressed={zoom === "fit"}
                  onClick={() => setZoom("fit")}
                >
                  {zoom === "fit" ? t("ui.preview_zoom_fit") : `${Math.round(zoom * 100)}%`}
                </button>
                <button
                  type="button"
                  className="btn sm"
                  aria-label={t("ui.preview_zoom_in")}
                  title={t("ui.preview_zoom_in")}
                  onClick={() => setZoom((z) => stepZoom(z, 1))}
                >
                  +
                </button>
              </div>
            )}
          </div>

          {kind === "html" || kind === "svg" ? (
            <iframe
              key={allowScripts ? "scripts" : "static"}
              className={cx("codeblock-iframe", kind === "svg" && "is-svg")}
              title={t("ui.preview_iframe_title", { lang: (lang ?? kind).toUpperCase() })}
              sandbox={buildPreviewSandbox(allowScripts)}
              srcDoc={srcdoc}
            />
          ) : mermaidSvg ? (
            // The generated SVG is untrusted (it comes from model output): it lives in a sandboxed, script-less iframe
            // with the strict preview CSP, never in the app's own DOM.
            <iframe
              className="codeblock-iframe is-svg"
              title={t("ui.preview_mermaid_label")}
              sandbox={buildPreviewSandbox(false)}
              srcDoc={buildSrcdoc(mermaidSvg, "svg", false, zoom)}
            />
          ) : (
            <div className="codeblock-mermaid-loading">{t("ui.preview_mermaid_loading")}</div>
          )}
        </div>
      ) : (
        <ScrollRegion className="codeblock-scroll" label={regionLabel}>
          {/* <code> carries the semantic code role and ScrollRegion carries the overflow landmark; role="none" keeps <pre> consistent under content-visibility: auto. */}
          <pre role="none">
            <code className={grammar ? `language-${grammar}` : undefined}>
              {tokens
                ? tokens.map((tk, i) =>
                    tk.k ? (
                      <span key={i} className={`tok-${tk.k}`}>
                        {tk.v}
                      </span>
                    ) : (
                      tk.v
                    ),
                  )
                : code}
            </code>
          </pre>
        </ScrollRegion>
      )}
    </div>
  );
}

/** Read-only value (URL, token, id) with a copy button; `secret` masks it until revealed. */
export function CopyField({
  label,
  value,
  secret = false,
  hint,
}: {
  label: string;
  value: string;
  secret?: boolean;
  hint?: string;
}) {
  const [shown, setShown] = useState(!secret);
  return (
    <Field label={label} hint={hint} className="copyfield">
      <div className="copyfield-row">
        <Input
          mono
          readOnly
          value={shown ? value : "•".repeat(Math.min(24, value.length))}
          onFocus={(e) => shown && e.currentTarget.select()}
        />
        {secret && (
          <button type="button" className="btn sm" onClick={() => setShown((v) => !v)}>
            {shown ? t("ui.nascondi") : t("ui.mostra")}
          </button>
        )}
        <CopyButton text={value} />
      </div>
    </Field>
  );
}
