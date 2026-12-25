import { useState } from "react";
import { Link } from "../../app/router";
import { useUiMode } from "../../app/useUiMode";
import { t } from "../../shared/i18n";
import { Button, Icon, QueryState } from "../../shared/ui";
import { CollectionDetailPanel } from "./components/CollectionDetailPanel";
import { CollectionList } from "./components/CollectionList";
import { RagSettingsDrawer } from "./components/RagSettingsDrawer";
import { isRunning, keywordsOnlyBanner } from "./model/kb";
import { useDocumentsWorkspace } from "./useDocumentsWorkspace";
import "./documents.css";

/**
 * `#/documents` — "Documenti": the local knowledge base. Collections of files the assistant can search, with
 * what is indexed, a box to try the search and (developer mode) a folder added by path.
 */
export function DocumentsView() {
  const { collections, jobs, selectedId, selected, setWanted, keywordsOnly } = useDocumentsWorkspace();
  const [uiMode] = useUiMode();
  const [ragOpen, setRagOpen] = useState(false);
  const selectedRunning = selected !== undefined && jobs.some((j) => j.collection_id === selected.id && isRunning(j));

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
                  <CollectionDetailPanel
                    key={selected.id}
                    collection={selected}
                    jobs={jobs}
                    developer={uiMode === "developer"}
                    showHeading
                    headingAction={
                      <Button icon="sliders" size="sm" onClick={() => setRagOpen(true)}>
                        {t("documents.rag_settings")}
                      </Button>
                    }
                  />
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
