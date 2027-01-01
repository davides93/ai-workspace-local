import { t } from "../../../shared/i18n";
import { formatPercent } from "../../../shared/lib/format";
import { Meter } from "../../../shared/ui";

export interface ContextUsageMeterProps {
  used: number;
  max: number | undefined;
  tone?: "ok" | "warn" | "crit";
  compactAt: number;
  noteClassName?: string;
}

/** Layout-neutral context usage gauge and auto-compaction threshold caption. */
export function ContextUsageMeter({
  used,
  max,
  tone,
  compactAt,
  noteClassName = "muted text-xs",
}: ContextUsageMeterProps) {
  return (
    <>
      <Meter label={t("chat.contesto_usato")} value={used} max={max ?? 1} tone={tone} />
      <span className={noteClassName}>{t("chat.compattazione_automatica_al", { p: formatPercent(compactAt) })}</span>
    </>
  );
}
