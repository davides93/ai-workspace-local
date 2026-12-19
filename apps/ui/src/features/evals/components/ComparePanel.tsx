import type { EvalComparison, EvalSide, EvalTaskDelta } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { formatCompact, formatDuration, formatFixed } from "../../../shared/lib/format";
import { type Column, DataTable, QueryState } from "../../../shared/ui";
import { useEvalComparison } from "../api";
import { deltaTone, pct, pointsDelta, scoreDelta } from "../model/evals";

const side = (s: EvalSide | null | undefined) =>
  s ? (
    <>
      <b>{pct(s.pass_rate)}</b>{" "}
      <span className="faint text-xs">
        {s.passed}/{s.attempts} · {formatFixed(s.score, 2)}
      </span>
    </>
  ) : (
    <span className="faint">{tr("evals.non_eseguito")}</span>
  );

const delta = (d: number | null | undefined, text: string) => (
  <span className="ev-delta" data-tone={deltaTone(d) ?? "none"}>
    {text}
  </span>
);

/** Task by task, report A against report B: pass rate, score and the difference. */
export function ComparePanel({ a, b }: { a: string; b: string }) {
  const query = useEvalComparison(a, b);
  const columns: Column<EvalTaskDelta>[] = [
    { key: "task", header: t("evals.task"), render: (t) => <span className="mono text-sm">{t.task_id}</span> },
    { key: "a", header: "A", render: (t) => side(t.a), nowrap: true },
    { key: "b", header: "B", render: (t) => side(t.b), nowrap: true },
    {
      key: "dp",
      header: t("evals.riusciti"),
      className: "num",
      nowrap: true,
      render: (t) => delta(t.pass_rate_delta, pointsDelta(t.pass_rate_delta)),
    },
    {
      key: "ds",
      header: t("evals.score"),
      className: "num",
      nowrap: true,
      render: (t) => delta(t.score_delta, scoreDelta(t.score_delta)),
    },
  ];
  return (
    <QueryState query={query}>
      {(c: EvalComparison) => (
        <div className="stack ev-compare">
          <div className="ev-totals" role="group" aria-label={tr("evals.totali_del_confronto")}>
            <div>
              <span className="faint text-xs">{tr("evals.riusciti_a_b")}</span>
              <b>
                {pct(c.total_a.pass_rate)} → {pct(c.total_b.pass_rate)}
              </b>
              {delta(c.pass_rate_delta, pointsDelta(c.pass_rate_delta))}
            </div>
            <div>
              <span className="faint text-xs">{tr("evals.score_a_b")}</span>
              <b>
                {formatFixed(c.total_a.score, 2)} → {formatFixed(c.total_b.score, 2)}
              </b>
              {delta(c.score_delta, scoreDelta(c.score_delta))}
            </div>
            <div>
              <span className="faint text-xs">{tr("evals.token_medi_per_prova")}</span>
              <b>
                {formatCompact(c.total_a.avg_tokens)} → {formatCompact(c.total_b.avg_tokens)}
              </b>
            </div>
            <div>
              <span className="faint text-xs">{tr("evals.durata_media")}</span>
              <b>
                {formatDuration(c.total_a.avg_duration_ms / 1000)} → {formatDuration(c.total_b.avg_duration_ms / 1000)}
              </b>
            </div>
          </div>
          <DataTable
            label={tr("evals.confronto_per_task")}
            columns={columns}
            rows={c.tasks}
            rowKey={(t) => t.task_id}
          />
        </div>
      )}
    </QueryState>
  );
}
