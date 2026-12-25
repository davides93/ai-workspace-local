import { memo, useCallback, useEffect, useId, useRef, useState } from "react";
import type { CompareCandidate, CompareGroup } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { cx } from "../../../shared/lib/cx";
import { formatNumber } from "../../../shared/lib/format";
import { useMediaQuery } from "../../../shared/lib/useMediaQuery";
import { Button, Icon, Led, Markdown, Pill } from "../../../shared/ui";
import { CopyMessage } from "./CopyMessage";

const NARROW_COMPARE_QUERY = "(max-width: 959px)";
const formatTokens = (n: number) => (n >= 1000 ? `${formatNumber(n / 1000, 1)}k` : String(n));
const formatTtft = (ms: number) => (ms >= 1000 ? `${formatNumber(ms / 1000, 2)} s` : `${Math.round(ms)} ms`);

function routingMeta(routing: string): { icon: string; tone: "ok" | "warn"; label: string } {
  if (routing === "cloud_masked") return { icon: "shield", tone: "warn", label: t("chat.badge_cloud_masked") };
  if (routing === "cloud") return { icon: "cloud", tone: "warn", label: t("chat.badge_cloud") };
  return { icon: "device", tone: "ok", label: t("chat.badge_locale") };
}

function CandidateCard({
  candidate,
  resolving,
  selecting,
  onStop,
  onSelect,
  panelId,
  tabId,
  isTabPanel,
}: {
  candidate: CompareCandidate;
  resolving: boolean;
  selecting: boolean;
  onStop?: (runId: string) => void;
  onSelect?: (candidateId: string) => void;
  panelId?: string;
  tabId?: string;
  isTabPanel?: boolean;
}) {
  const active = candidate.status === "running" || candidate.status === "queued";
  const canUse = !resolving && !active && candidate.content.trim().length > 0;
  const route = routingMeta(candidate.routing);
  const s = candidate.stats;
  const statItems: { key: string; text: string; title: string }[] = [];
  if (s) {
    if (s.tokens_per_s !== undefined && s.tokens_per_s > 0) {
      statItems.push({
        key: "tps",
        text: `${formatNumber(s.tokens_per_s, 1)} tok/s`,
        title: t("chat.stat_speed_hint"),
      });
    }
    if (s.ttft_ms !== undefined && s.ttft_ms >= 0) {
      statItems.push({ key: "ttft", text: `TTFT ${formatTtft(s.ttft_ms)}`, title: t("chat.stat_ttft_hint") });
    }
    if (s.completion_tokens !== undefined && s.completion_tokens > 0) {
      statItems.push({
        key: "tok",
        text: `${formatTokens(s.completion_tokens)} tok`,
        title: t("chat.stat_tokens_hint"),
      });
    }
  }

  return (
    <article
      className={cx("ws-compare-card", active && "is-streaming", candidate.status === "failed" && "is-failed")}
      id={panelId}
      role={isTabPanel ? "tabpanel" : undefined}
      aria-labelledby={isTabPanel ? tabId : undefined}
      data-testid={`compare-card-${candidate.slot_index}`}
    >
      <header className="ws-compare-head">
        <div className="ws-compare-model" title={candidate.profile_name}>
          <span className="mono ws-compare-model-name">{candidate.model || candidate.profile_name}</span>
          {candidate.model && candidate.profile_name && candidate.profile_name !== candidate.model && (
            <span className="ws-compare-profile-sub">{candidate.profile_name}</span>
          )}
        </div>
        <Pill tone={route.tone}>
          <Icon name={route.icon} size={12} />
          {route.label}
        </Pill>
      </header>

      <div className="ws-compare-body">
        {candidate.content ? (
          <Markdown text={candidate.content} streaming={candidate.status === "running"} />
        ) : candidate.status === "queued" ? (
          <p className="ws-compare-status">
            <Led tone="warn" small decorative />
            <span>{t("chat.confronta_in_coda")}</span>
          </p>
        ) : candidate.status === "running" ? (
          <p className="ws-compare-status">
            <Led tone="run" small decorative />
            <span>{t("chat.confronta_in_corso")}</span>
          </p>
        ) : candidate.status === "cancelled" ? (
          <p className="ws-compare-status faint">{t("chat.confronta_annullata")}</p>
        ) : null}
        {candidate.status === "failed" && candidate.error && (
          <p className="ws-compare-error" role="alert">
            {candidate.error}
          </p>
        )}
      </div>

      <footer className="ws-compare-foot">
        <div className="ws-compare-stats" role="group" aria-label={t("chat.stat_label")}>
          {statItems.map((st) => (
            <span key={st.key} className="ws-msg-stat" title={st.title}>
              {st.text}
            </span>
          ))}
        </div>
        <div className="ws-compare-actions">
          {active && onStop && (
            <Button size="sm" variant="ghost" icon="stop" onClick={() => onStop(candidate.run_id)}>
              {t("chat.confronta_ferma_scheda")}
            </Button>
          )}
          {candidate.content && <CopyMessage text={candidate.content} />}
          {onSelect && (
            <Button
              size="sm"
              variant={candidate.slot_index === 0 ? "primary" : "default"}
              disabled={!canUse}
              onClick={() => onSelect(candidate.id)}
              data-testid={`compare-use-${candidate.slot_index}`}
            >
              {selecting ? t("chat.confronta_in_corso") : t("chat.confronta_usa_risposta")}
            </Button>
          )}
        </div>
      </footer>
    </article>
  );
}

/**
 * Split-pane comparison turn: 2 or 3 side-by-side response cards on desktop (`>= 960px`)
 * and accessible WAI-ARIA tabs on narrower viewports, with per-card telemetry, copy, stop,
 * «Use this reply» promotion, and «Merge responses».
 */
export const CompareTurnCard = memo(function CompareTurnCard({
  group,
  resolving = false,
  selectingId = null,
  merging = false,
  onStopCandidate,
  onSelectCandidate,
  onMerge,
}: {
  group: CompareGroup;
  resolving?: boolean;
  selectingId?: string | null;
  merging?: boolean;
  onStopCandidate?: (runId: string) => void;
  onSelectCandidate?: (groupId: string, candidateId: string) => void;
  onMerge?: (groupId: string) => void;
}) {
  const narrow = useMediaQuery(NARROW_COMPARE_QUERY);
  const [activeTab, setActiveTab] = useState(0);
  const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const baseId = useId();

  useEffect(() => {
    if (activeTab >= group.candidates.length) setActiveTab(0);
  }, [activeTab, group.candidates.length]);

  const anyActive = group.candidates.some((c) => c.status === "running" || c.status === "queued");
  const readyCount = group.candidates.filter((c) => c.content.trim().length > 0 && c.status !== "failed").length;
  const canMerge = !resolving && !anyActive && readyCount >= 2;

  const onTabKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLButtonElement>, idx: number) => {
      const len = group.candidates.length;
      if (len < 2) return;
      let next = -1;
      if (e.key === "ArrowRight") next = (idx + 1) % len;
      else if (e.key === "ArrowLeft") next = (idx - 1 + len) % len;
      else if (e.key === "Home") next = 0;
      else if (e.key === "End") next = len - 1;
      if (next >= 0) {
        e.preventDefault();
        setActiveTab(next);
        tabRefs.current[next]?.focus();
      }
    },
    [group.candidates.length],
  );

  const handleSelect = useCallback(
    (candidateId: string) => onSelectCandidate?.(group.id, candidateId),
    [group.id, onSelectCandidate],
  );

  const activeCandidate = group.candidates[activeTab] ?? group.candidates[0];

  return (
    <section
      className="ws-compare"
      aria-label={tr("chat.confronta_regione")}
      data-testid="compare-turn"
      data-count={group.candidates.length}
    >
      {narrow ? (
        <>
          <div className="ws-compare-tabs" role="tablist" aria-label={t("chat.confronta_regione")}>
            {group.candidates.map((cand, idx) => {
              const selected = idx === activeTab;
              return (
                <button
                  key={cand.id}
                  ref={(el) => {
                    tabRefs.current[idx] = el;
                  }}
                  id={`${baseId}-tab-${idx}`}
                  type="button"
                  role="tab"
                  className={cx("ws-compare-tab", selected && "is-active")}
                  aria-selected={selected}
                  aria-controls={`${baseId}-panel-${idx}`}
                  tabIndex={selected ? 0 : -1}
                  onClick={() => setActiveTab(idx)}
                  onKeyDown={(e) => onTabKeyDown(e, idx)}
                >
                  <span className="mono">{cand.model || cand.profile_name}</span>
                  {(cand.status === "running" || cand.status === "queued") && (
                    <Led tone={cand.status === "queued" ? "warn" : "run"} small decorative />
                  )}
                </button>
              );
            })}
          </div>
          {activeCandidate && (
            <CandidateCard
              candidate={activeCandidate}
              resolving={resolving}
              selecting={selectingId === activeCandidate.id}
              onStop={onStopCandidate}
              onSelect={onSelectCandidate ? handleSelect : undefined}
              panelId={`${baseId}-panel-${activeTab}`}
              tabId={`${baseId}-tab-${activeTab}`}
              isTabPanel
            />
          )}
        </>
      ) : (
        <div className={cx("ws-compare-grid", group.candidates.length >= 3 && "is-triple")}>
          {group.candidates.map((cand) => (
            <CandidateCard
              key={cand.id}
              candidate={cand}
              resolving={resolving}
              selecting={selectingId === cand.id}
              onStop={onStopCandidate}
              onSelect={onSelectCandidate ? handleSelect : undefined}
            />
          ))}
        </div>
      )}

      <div className="ws-compare-bar">
        {onMerge && (
          <Button
            size="sm"
            variant="ghost"
            icon="sparkle"
            disabled={!canMerge}
            onClick={() => onMerge(group.id)}
            data-testid="compare-merge-btn"
          >
            {merging ? t("chat.confronta_unione_in_corso") : t("chat.confronta_unisci")}
          </Button>
        )}
        <span className="ws-compare-hint">{t("chat.confronta_scegli_per_continuare")}</span>
      </div>
    </section>
  );
});
