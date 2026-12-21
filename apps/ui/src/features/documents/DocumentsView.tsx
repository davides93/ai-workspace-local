import { useState } from "react";
import { Link } from "../../app/router";
import { useUiMode } from "../../app/useUiMode";
import { Button, Icon, QueryState } from "../../shared/ui";
import { useKbCollections, useKbStatus, useKbSync } from "./api";
import { AddDocuments } from "./components/AddDocuments";
import { CollectionList } from "./components/CollectionList";
import { DocumentList } from "./components/DocumentList";
import { RagSettingsDrawer } from "./components/RagSettingsDrawer";
import { SearchBox } from "./components/SearchBox";
import { coverageText, isRunning, keywordsOnlyBanner, pickCollection, runningJobs } from "./model/kb";
import "./documents.css";

import { t } from "../../shared/i18n";
/**
 * `#/documents` — "Documenti": the local knowledge base. Collections of files the assistant can search, with
 * what is indexed, a box to try the search and (developer mode) a folder added by path.
 */
export function DocumentsView() {
  const collections = useKbCollections();
  const status = useKbStatus();
  const [uiMode] = useUiMode();
  const [wanted, setWanted] = useState<string | null>(null);
  const [ragOpen, setRagOpen] = useState(false);
  useKbSync(runningJobs(status.data).length);
  const selectedId = pickCollection(collections.data, wanted);
  const selected = collections.data?.find((c) => c.id === selectedId);
  const selectedRunning =
    selected !== undefined && (status.data?.jobs ?? []).some((j) => j.collection_id === selected.id && isRunning(j));
  const keywordsOnly = status.data !== undefined && !status.data.embedding_model;

  return (
    <div className="kb">
      <header className="kb-head">
        <Icon name="file" size={20} />
        <div>
          <h1>{t("documents.documenti")}</h1>
          <p className="muted text-sm">{t("documents.i_file_che_l_assistente")}</p>
        </div>
      </header>
      {keywordsOnly && (
        <div className="banner" role="status">
          <span>{keywordsOnlyBanner()}</span>
          <Link to="/models" className="btn btn-sm banner-cta">
            {t("documents.vai_a_modelli")}
          </Link>
        </div>
      )}
      <QueryState query={collections}>
        {(list) => (
          <div className="kb-body">
            <aside className="kb-side" aria-label={t("documents.raccolte")}>
              <CollectionList collections={list} selected={selectedId} onSelect={setWanted} />
            </aside>
            <section className="kb-main">
              {selected ? (
                <>
                  <div className="kb-title">
                    <div className="kb-title-row">
                      <h2>{selected.name}</h2>
                      <Button icon="sliders" size="sm" onClick={() => setRagOpen(true)}>
                        {t("documents.rag_settings")}
                      </Button>
                    </div>
                    {selected.description && <p className="muted text-sm">{selected.description}</p>}
                    {coverageText(selected) && <p className="faint text-xs">{coverageText(selected)}</p>}
                  </div>
                  <AddDocuments
                    collectionId={selected.id}
                    jobs={status.data?.jobs ?? []}
                    developer={uiMode === "developer"}
                  />
                  <DocumentList collectionId={selected.id} />
                  <SearchBox collectionName={selected.name} topK={selected.top_k} />
                  {ragOpen && (
                    <RagSettingsDrawer
                      key={selected.id}
                      collection={selected}
                      running={selectedRunning}
                      onClose={() => setRagOpen(false)}
                    />
                  )}
                </>
              ) : (
                <p className="muted">{t("documents.crea_la_prima_raccolta_qui")}</p>
              )}
            </section>
          </div>
        )}
      </QueryState>
    </div>
  );
}
