import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type ChangeEvent, useRef, useState } from "react";
import { useUiMode } from "../../../app/useUiMode";
import { useApi } from "../../../shared/api/context";
import type { ChatImportReport } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { downloadBase64, downloadFile } from "../../../shared/lib/download";
import { errorMessage } from "../../../shared/lib/errors";
import { formatBytes } from "../../../shared/lib/format";
import { toast } from "../../../shared/lib/toast";
import { qk } from "../../../shared/query/keys";
import { Button, Pill, Section, Select } from "../../../shared/ui";
import { useAgents } from "../../agents/api";

/** Backup of the data folder, portable chat export/import, and diagnostics. Restore of full backups is CLI-only (daemon stopped). */
export function BackupPanel() {
  const api = useApi();
  const qc = useQueryClient();
  const agents = useAgents();
  const [uiMode] = useUiMode();
  const [withSecrets, setWithSecrets] = useState(false);
  const [includeArchived, setIncludeArchived] = useState(false);
  const [importAgent, setImportAgent] = useState("");
  const [importReport, setImportReport] = useState<ChatImportReport | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const backup = useMutation({
    mutationFn: () => api.createBackup(withSecrets),
    onSuccess: (f) => {
      downloadBase64(f.file_name, f.data, "application/gzip");
      toast(t("settings.backup_creato", { p: `${f.file_name} (${formatBytes(f.size)})` }));
    },
  });
  const diag = useMutation({
    mutationFn: () => api.diagnostics(),
    onSuccess: (d) => {
      downloadFile("aiw-diagnostics.json", JSON.stringify(d, null, 2));
      toast(t("settings.diagnostica_scaricata"));
    },
  });
  const exportChats = useMutation({
    mutationFn: () => api.exportAllSessions({ include_archived: includeArchived }),
    onSuccess: (f) => {
      downloadFile(f.file_name, f.content, f.mime_type);
      toast(t("settings.chat_esportate", { n: f.session_count, file: f.file_name }));
    },
  });
  const importChats = useMutation({
    mutationFn: (content: string) => api.importSessions({ content, agent_id: importAgent || undefined }),
    onSuccess: (rep) => {
      setImportError(null);
      setImportReport(rep);
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
      toast(t("settings.chat_importa_riepilogo", { format: rep.format, imported: rep.imported, failed: rep.failed }));
    },
    onError: (err) => {
      setImportReport(null);
      setImportError(errorMessage(err));
    },
  });

  const onFileSelected = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setImportError(null);
    void file
      .text()
      .then((content) => importChats.mutate(content))
      .catch((err) => setImportError(errorMessage(err)));
  };

  const error =
    (backup.error && errorMessage(backup.error)) ||
    (diag.error && errorMessage(diag.error)) ||
    (exportChats.error && errorMessage(exportChats.error)) ||
    importError ||
    null;

  return (
    <Section
      title={t("settings.backup_titolo")}
      hint={t("settings.backup_hint")}
      actions={<Pill tone="info">{t("settings.scope_local_data")}</Pill>}
    >
      <div className="panel bkp stack">
        <p className="set-hint">{t("settings.backup_cosa_contiene")}</p>
        <p className="set-hint">{t("settings.backup_cosa_esclude")}</p>
        <label className="bkp-check">
          <input type="checkbox" checked={withSecrets} onChange={(e) => setWithSecrets(e.target.checked)} />
          <span>{t("settings.backup_includi_segreti")}</span>
          {withSecrets && <Pill tone="warn">{t("settings.backup_sensibile")}</Pill>}
        </label>
        {withSecrets && (
          <p className="set-warn">
            <span>{t("settings.backup_segreti_avviso")}</span>
          </p>
        )}
        <div className="bkp-actions">
          <Button variant="primary" disabled={backup.isPending} onClick={() => backup.mutate()}>
            {t("settings.backup_crea")}
          </Button>
        </div>
        {uiMode === "developer" && (
          <p className="set-hint">
            <b>{t("settings.backup_ripristino_titolo")}.</b> {t("settings.backup_ripristino_testo")}
          </p>
        )}

        <div className="bkp-divider" />
        <div className="stack stack-sm" data-testid="portable-chats-panel">
          <h3 className="set-bg-title">{t("settings.chat_portabili_titolo")}</h3>
          <p className="set-hint">{t("settings.chat_portabili_descrizione")}</p>
          <label className="bkp-check">
            <input type="checkbox" checked={includeArchived} onChange={(e) => setIncludeArchived(e.target.checked)} />
            <span>{t("settings.chat_includi_archiviate")}</span>
          </label>
          <div className="bkp-actions">
            <Button icon="download" disabled={exportChats.isPending} onClick={() => exportChats.mutate()}>
              {t("settings.chat_esporta_tutte")}
            </Button>
          </div>
          {(agents.data?.length ?? 0) > 0 && (
            <label className="bkp-agent-row">
              <span className="set-hint">{t("settings.chat_importa_agente")}</span>
              <Select
                aria-label={t("settings.chat_importa_agente")}
                value={importAgent}
                onChange={(e) => setImportAgent(e.target.value)}
              >
                <option value="">{t("settings.chat_importa_agente_default")}</option>
                {agents.data!.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))}
              </Select>
            </label>
          )}
          <div className="bkp-actions">
            <input
              ref={fileInputRef}
              type="file"
              accept=".json,application/json"
              className="sr-only"
              aria-label={t("settings.chat_importa_pulsante")}
              onChange={onFileSelected}
            />
            <Button disabled={importChats.isPending} onClick={() => fileInputRef.current?.click()}>
              {t("settings.chat_importa_pulsante")}
            </Button>
          </div>
          {importReport && (
            <div className="bkp-report" role="status" data-testid="chat-import-report">
              <p className="set-note">
                <span>
                  {t("settings.chat_importa_riepilogo", {
                    format: importReport.format,
                    imported: importReport.imported,
                    failed: importReport.failed,
                  })}
                </span>
              </p>
              {importReport.failures.length > 0 && (
                <ul className="bkp-failures">
                  {importReport.failures.map((f) => (
                    <li key={`${f.index}-${f.reason}`}>
                      {f.title ? `${f.title}: ` : `#${f.index + 1}: `}
                      {f.reason}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </div>

        <div className="bkp-divider" />
        <p className="set-hint">{t("settings.diagnostica_descrizione")}</p>
        <div className="bkp-actions">
          <Button disabled={diag.isPending} onClick={() => diag.mutate()}>
            {t("settings.diagnostica_scarica")}
          </Button>
        </div>
        {error && (
          <p role="alert" className="set-warn">
            <span>{error}</span>
          </p>
        )}
      </div>
    </Section>
  );
}
