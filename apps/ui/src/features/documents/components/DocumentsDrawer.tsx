import { t } from "../../../shared/i18n";
import { Button, QueryState } from "../../../shared/ui";
import { seedComposer } from "../../chat/model/composerSeed";
import { useDocumentsWorkspace } from "../useDocumentsWorkspace";
import { CollectionDetailPanel } from "./CollectionDetailPanel";
import { CollectionList } from "./CollectionList";
import "../documents.css";

/**
 * Body of the slide-over Documents drawer mounted over Simple chat: lets beginners create collections,
 * upload and remove files, track indexing progress, and try a search without leaving `/chat`.
 */
export function DocumentsDrawer({ onClose }: { onClose: () => void }) {
  const { collections, jobs, local, selectedId, selected, setWanted, keywordsOnly } = useDocumentsWorkspace();

  const askForEmbeddingModel = () => {
    seedComposer(t("documents.scarica_modello_embedding_prompt"));
    onClose();
  };

  return (
    <div className="kb-drawer">
      {keywordsOnly && (
        <div className="banner kb-drawer-banner" role="status">
          <span>{t("documents.la_ricerca_funziona_per_parole_semplice")}</span>
          <Button size="sm" className="banner-cta" onClick={askForEmbeddingModel}>
            {t("documents.scarica_modello_embedding")}
          </Button>
        </div>
      )}
      <QueryState query={collections}>
        {(list) => (
          <div className="kb-drawer-stack">
            <CollectionList collections={list} selected={selectedId} onSelect={setWanted} />
            {selected && (
              <section key={selected.id} className="kb-drawer-main" aria-label={selected.name}>
                <CollectionDetailPanel
                  collection={selected}
                  jobs={jobs}
                  local={local}
                  developer={false}
                  showHeading={false}
                />
              </section>
            )}
          </div>
        )}
      </QueryState>
    </div>
  );
}
