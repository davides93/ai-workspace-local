import { useId, useState } from "react";
import type { KbJob, KbWatchedFolder } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { formatDuration, relTime } from "../../../shared/lib/format";
import { Button, DecisionDialog, Field, Icon, Input, QueryState, Select, Toggle } from "../../../shared/ui";
import {
  useAddWatchedFolder,
  useDeleteWatchedFolder,
  useKbWatchedFolders,
  useSyncWatchedFolder,
  useUpdateWatchedFolder,
} from "../api";
import { isRunning } from "../model/kb";

const CADENCE_PRESETS = [
  { value: 300, labelKey: "documents.ogni_5_min" as const },
  { value: 900, labelKey: "documents.ogni_15_min" as const },
  { value: 3600, labelKey: "documents.ogni_ora" as const },
];

interface Props {
  collectionId: string;
  jobs: KbJob[];
  /** True when talking to the local machine; paired remote devices see a read-only list. */
  local: boolean;
}

function folderMeta(folder: KbWatchedFolder, syncing: boolean): string {
  const files = t("documents.n_file", { n: folder.file_count });
  if (syncing) return `${t("documents.sincronizzazione_in_corso")} · ${files}`;
  if (folder.last_synced_at) {
    return `${t("documents.ultima_sincronizzazione", { time: relTime(folder.last_synced_at) })} · ${files}`;
  }
  return folder.file_count > 0 ? `${t("documents.mai_sincronizzata")} · ${files}` : t("documents.mai_sincronizzata");
}

/** Linked local folders for a collection: auto-sync toggle, cadence selector, Sync now, Unlink, and Add folder. */
export function LinkedFolders({ collectionId, jobs, local }: Props) {
  const folders = useKbWatchedFolders(collectionId);
  const add = useAddWatchedFolder();
  const update = useUpdateWatchedFolder();
  const del = useDeleteWatchedFolder();
  const sync = useSyncWatchedFolder();

  const [path, setPath] = useState("");
  const [unlinkTarget, setUnlinkTarget] = useState<KbWatchedFolder | null>(null);
  const inputId = useId();

  const runningFolderIds = new Set(jobs.filter((j) => isRunning(j) && j.folder_id).map((j) => j.folder_id as string));

  const onAdd = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = path.trim();
    if (!trimmed || !local || add.isPending) return;
    add.mutate(
      { collectionId, body: { path: trimmed, auto_sync: true, interval_secs: 300 } },
      { onSuccess: () => setPath("") },
    );
  };

  const onCadenceChange = (folder: KbWatchedFolder, value: string) => {
    if (value === "manual") {
      update.mutate({ id: folder.id, patch: { auto_sync: false } });
    } else {
      const secs = Number(value);
      if (Number.isFinite(secs)) {
        update.mutate({ id: folder.id, patch: { auto_sync: true, interval_secs: secs } });
      }
    }
  };

  const actionError = update.isError ? errorMessage(update.error) : sync.isError ? errorMessage(sync.error) : undefined;

  return (
    <section className="kb-folders" aria-label={t("documents.cartelle_collegate")}>
      <div className="kb-folders-head">
        <h3>{t("documents.cartelle_collegate")}</h3>
        <p className="faint text-xs">
          {local ? t("documents.cartelle_collegate_hint") : t("documents.cartelle_solo_locale")}
        </p>
      </div>

      <QueryState query={folders}>
        {(list) =>
          list.length > 0 ? (
            <ul className="kb-folder-list">
              {list.map((folder) => {
                const syncing = runningFolderIds.has(folder.id);
                const isCustomPreset =
                  folder.auto_sync && !CADENCE_PRESETS.some((p) => p.value === folder.interval_secs);
                const cadenceValue = folder.auto_sync ? String(folder.interval_secs) : "manual";
                const autoId = `${inputId}-auto-${folder.id}`;

                return (
                  <li key={folder.id} className="kb-folder">
                    <div className="kb-folder-main">
                      <div className="kb-folder-path-row">
                        <Icon name="folder" size={16} />
                        <span className="kb-folder-path mono">{folder.path}</span>
                      </div>
                      <span className="faint text-xs">{folderMeta(folder, syncing)}</span>
                      {folder.last_status === "error" && folder.last_error && (
                        <span className="kb-doc-error text-xs" role="alert">
                          {folder.last_error}
                        </span>
                      )}
                    </div>

                    <div className="kb-folder-controls">
                      <div className="kb-folder-auto">
                        <label htmlFor={autoId} className="text-xs muted">
                          {t("documents.sincronizzazione_automatica")}
                        </label>
                        <Toggle
                          id={autoId}
                          checked={folder.auto_sync}
                          disabled={!local || update.isPending}
                          label={t("documents.sincronizzazione_automatica_per", { path: folder.path })}
                          onChange={(next) => update.mutate({ id: folder.id, patch: { auto_sync: next } })}
                        />
                      </div>

                      <Select
                        className="kb-folder-cadence"
                        aria-label={t("documents.intervallo_sync", { path: folder.path })}
                        value={cadenceValue}
                        disabled={!local || update.isPending}
                        onChange={(e) => onCadenceChange(folder, e.target.value)}
                      >
                        {CADENCE_PRESETS.map((p) => (
                          <option key={p.value} value={String(p.value)}>
                            {t(p.labelKey)}
                          </option>
                        ))}
                        {isCustomPreset && (
                          <option value={String(folder.interval_secs)}>{formatDuration(folder.interval_secs)}</option>
                        )}
                        <option value="manual">{t("documents.manuale")}</option>
                      </Select>

                      <Button
                        size="sm"
                        icon="refresh"
                        pending={sync.isPending && sync.variables === folder.id}
                        disabled={!local || syncing}
                        onClick={() => sync.mutate(folder.id)}
                      >
                        {t("documents.sincronizza_ora")}
                      </Button>

                      <Button
                        size="sm"
                        variant="ghost"
                        icon="trash"
                        aria-label={t("documents.scollega_cartella", { path: folder.path })}
                        disabled={!local}
                        onClick={() => setUnlinkTarget(folder)}
                      />
                    </div>
                  </li>
                );
              })}
            </ul>
          ) : !local ? (
            <p className="faint text-sm">{t("documents.nessuna_cartella_collegata")}</p>
          ) : null
        }
      </QueryState>

      {actionError && (
        <p className="kb-error text-sm" role="alert">
          {actionError}
        </p>
      )}

      {local && (
        <form className="kb-folder-add" onSubmit={onAdd}>
          <div className="kb-folder-add-row">
            <Field
              className="kb-folder-add-field"
              label={t("documents.percorso_cartella")}
              labelHidden
              htmlFor={inputId}
              error={add.isError ? errorMessage(add.error) : undefined}
            >
              <Input
                id={inputId}
                mono
                value={path}
                placeholder={t("documents.esempio_cartella")}
                onChange={(e) => setPath(e.target.value)}
              />
            </Field>
            <Button type="submit" icon="folder" pending={add.isPending} disabled={!path.trim()}>
              {t("documents.aggiungi_cartella")}
            </Button>
          </div>
        </form>
      )}

      {unlinkTarget && (
        <DecisionDialog
          title={t("documents.scollegare_cartella")}
          confirmLabel={t("documents.scollega")}
          pending={del.isPending}
          error={del.error}
          onCancel={() => setUnlinkTarget(null)}
          onConfirm={() => del.mutate(unlinkTarget.id, { onSuccess: () => setUnlinkTarget(null) })}
        >
          <p>{t("documents.scollega_cartella_testo", { path: unlinkTarget.path })}</p>
        </DecisionDialog>
      )}
    </section>
  );
}
