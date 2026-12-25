import { type DragEvent, useEffect, useRef, useState } from "react";
import type { KbJob } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { Button, Field, Icon, Input, LiveStatus, Meter, Textarea } from "../../../shared/ui";
import { useAddFiles, useAddPath, useAddUrls, useCancelJob, useReindex } from "../api";
import { isRunning, jobPercent, jobProgressText, jobSummary } from "../model/kb";

interface Props {
  collectionId: string;
  jobs: KbJob[];
  developer: boolean;
}

/** Adds files (picker or drag and drop) and, in developer mode, a folder by path; shows the jobs of the collection. */
export function AddDocuments({ collectionId, jobs, developer }: Props) {
  const add = useAddFiles();
  const addPath = useAddPath();
  const addUrls = useAddUrls();
  const reindex = useReindex();
  const cancel = useCancelJob();
  const picker = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const [notes, setNotes] = useState<string[]>([]);
  const [urlText, setUrlText] = useState("");
  const [path, setPath] = useState("");
  const live = useLiveAnnouncement();
  const { announce } = live;
  const activeCollectionRef = useRef<string | null>(collectionId);
  useEffect(() => {
    activeCollectionRef.current = collectionId;
    return () => {
      activeCollectionRef.current = null;
    };
  }, [collectionId]);

  const prevJobsRef = useRef<{ collectionId: string; states: Map<string, KbJob["state"]> } | null>(null);
  useEffect(() => {
    const collectionJobs = jobs.filter((j) => j.collection_id === collectionId);
    const nextStates = new Map(collectionJobs.map((j) => [j.id, j.state]));
    const prev = prevJobsRef.current;
    prevJobsRef.current = { collectionId, states: nextStates };
    if (!prev || prev.collectionId !== collectionId) return;

    const finished: string[] = [];
    let started = false;
    for (const j of collectionJobs) {
      const was = prev.states.get(j.id);
      if (!isRunning(j) && (was === undefined || was === "running")) {
        finished.push(jobSummary(j));
      } else if (isRunning(j) && was === undefined) {
        started = true;
      }
    }
    if (finished.length > 0) announce(finished.join(" "));
    else if (started) announce(t("documents.indicizzazione_avviata"));
  }, [collectionId, jobs, announce]);

  const send = (files: File[]) => {
    if (files.length === 0) return;
    const targetCollectionId = collectionId;
    add.mutate(
      { collectionId: targetCollectionId, files },
      {
        onSuccess: (r) => {
          if (activeCollectionRef.current !== targetCollectionId) return;
          setNotes(r.errors);
          if (r.errors.length > 0) {
            announce(`${t("documents.file_lasciati_fuori_n", { n: r.errors.length })}: ${r.errors.join(" ")}`);
          }
        },
      },
    );
  };
  const carriesFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes("Files");
  const onDrop = (e: DragEvent) => {
    if (!carriesFiles(e)) return;
    e.preventDefault();
    setDragging(false);
    send(Array.from(e.dataTransfer.files));
  };
  const mine = jobs.filter((j) => j.collection_id === collectionId).slice(0, 3);
  const running = mine.some(isRunning);
  const parsedUrls = urlText
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  const submitUrls = () => {
    if (parsedUrls.length === 0 || addUrls.isPending) return;
    addUrls.mutate({ collectionId, urls: parsedUrls }, { onSuccess: () => setUrlText("") });
  };

  return (
    <section className="kb-add" aria-label={t("documents.aggiungi_documenti")}>
      <LiveStatus message={live.message} />
      <div
        className={`kb-drop${dragging ? " is-dragging" : ""}`}
        onDragOver={(e) => {
          if (carriesFiles(e)) {
            e.preventDefault();
            setDragging(true);
          }
        }}
        onDragLeave={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false);
        }}
        onDrop={onDrop}
      >
        <Icon name="file" size={20} />
        <p>{t("documents.trascina_qui_i_file_oppure")}</p>
        <p className="faint text-xs">{t("documents.testo_markdown_codice_e_pdf")}</p>
        <input
          ref={picker}
          type="file"
          multiple
          hidden
          tabIndex={-1}
          aria-hidden="true"
          data-testid="kb-picker"
          onChange={(e) => {
            send(Array.from(e.target.files ?? []));
            e.target.value = "";
          }}
        />
        <Button icon="plus" disabled={add.isPending} onClick={() => picker.current?.click()}>
          {add.isPending ? t("documents.invio_in_corso") : t("documents.scegli_file")}
        </Button>
      </div>
      {add.isError && (
        <p className="kb-error text-sm" role="alert">
          {errorMessage(add.error)}
        </p>
      )}
      {notes.length > 0 && (
        <ul className="kb-notes text-sm" aria-label={t("documents.file_lasciati_fuori")}>
          {notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      )}

      <form
        className="kb-url-card"
        onSubmit={(e) => {
          e.preventDefault();
          submitUrls();
        }}
      >
        <Field
          label={t("documents.aggiungi_pagina_web")}
          htmlFor="kb-url"
          hint={t("documents.hint_pagina_web")}
          error={addUrls.isError ? errorMessage(addUrls.error) : undefined}
        >
          <div className="kb-url-row">
            <Textarea
              id="kb-url"
              rows={urlText.includes("\n") ? Math.min(4, urlText.split("\n").length) : 1}
              className="kb-url-input mono"
              value={urlText}
              placeholder={t("documents.esempio_url")}
              onChange={(e) => {
                setUrlText(e.target.value);
                if (addUrls.isError) addUrls.reset();
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
                  e.preventDefault();
                  submitUrls();
                }
              }}
            />
            <Button type="submit" variant="primary" pending={addUrls.isPending} disabled={parsedUrls.length === 0}>
              {t("documents.aggiungi_url")}
            </Button>
          </div>
        </Field>
      </form>

      {developer && (
        <form
          className="kb-path"
          onSubmit={(e) => {
            e.preventDefault();
            if (!path.trim()) return;
            const targetCollectionId = collectionId;
            addPath.mutate(
              { collectionId: targetCollectionId, path },
              {
                onSuccess: () => {
                  if (activeCollectionRef.current !== targetCollectionId) return;
                  setPath("");
                },
              },
            );
          }}
        >
          <Field
            label={t("documents.aggiungi_una_cartella_o_un")}
            htmlFor="kb-path"
            hint={t("documents.percorso_assoluto_ad_esempio_home")}
            error={addPath.isError ? errorMessage(addPath.error) : undefined}
          >
            <Input
              id="kb-path"
              mono
              value={path}
              placeholder={t("documents.esempio_cartella")}
              onChange={(e) => setPath(e.target.value)}
            />
          </Field>
          <div className="kb-path-actions">
            <Button type="submit" icon="file" pending={addPath.isPending} disabled={!path.trim()}>
              {t("documents.aggiungi_cartella")}
            </Button>
            <Button
              type="button"
              variant="ghost"
              icon="refresh"
              pending={reindex.isPending}
              disabled={running}
              onClick={() => reindex.mutate(collectionId)}
            >
              {t("documents.reindicizza")}
            </Button>
          </div>
          {reindex.isError && (
            <p className="kb-error text-sm" role="alert">
              {errorMessage(reindex.error)}
            </p>
          )}
        </form>
      )}

      {mine.length > 0 && (
        <ul className="kb-jobs" aria-label={t("documents.operazioni")}>
          {mine.map((j) => (
            <li key={j.id} className="kb-job">
              {isRunning(j) ? (
                <>
                  <div className="kb-job-head">
                    <b>{t("documents.in_corso")}</b>
                    <span className="faint text-sm">{jobProgressText(j)}</span>
                    <span className="grow" />
                    <Button size="sm" variant="ghost" onClick={() => cancel.mutate(j.id)}>
                      {t("documents.interrompi")}
                    </Button>
                  </div>
                  <Meter value={jobPercent(j)} max={100} label={t("documents.avanzamento")} />
                </>
              ) : (
                <>
                  <p className="text-sm">{jobSummary(j)}</p>
                  {j.skipped.length > 0 && (
                    <ul className="kb-notes text-xs">
                      {j.skipped.map((s) => (
                        <li key={`${s.name}|${s.reason}`}>
                          <b>{s.name}</b>: {s.reason}
                        </li>
                      ))}
                      {j.skipped_total > j.skipped.length && (
                        <li>{t("documents.e_altri", { p: j.skipped_total - j.skipped.length })}</li>
                      )}
                    </ul>
                  )}
                </>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
