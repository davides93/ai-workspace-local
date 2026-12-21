import { useState } from "react";
import { Button, QueryState } from "../../../shared/ui";
import { seedComposer } from "../../chat/model/composerSeed";
import { useKbCollections, useKbStatus, useKbSync } from "../api";
import { coverageText, pickCollection, runningJobs } from "../model/kb";
import { AddDocuments } from "./AddDocuments";
import { CollectionList } from "./CollectionList";
import { DocumentList } from "./DocumentList";
import { LinkedFolders } from "./LinkedFolders";
import { SearchBox } from "./SearchBox";
import "../documents.css";

import { t } from "../../../shared/i18n";

/**
 * Body of the slide-over Documents drawer mounted over Simple chat: lets beginners create collections,
 * upload and remove files, track indexing progress, and try a search without leaving `/chat`.
 */
export function DocumentsDrawer({ onClose }: { onClose: () => void }) {
  const collections = useKbCollections();
  const status = useKbStatus();
  const [wanted, setWanted] = useState<string | null>(null);
  useKbSync(runningJobs(status.data).length);

  const selectedId = pickCollection(collections.data, wanted);
  const selected = collections.data?.find((c) => c.id === selectedId);
  const keywordsOnly = status.data !== undefined && !status.data.embedding_model;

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
              <section className="kb-drawer-main" aria-label={selected.name}>
                {(selected.description || coverageText(selected)) && (
                  <div className="kb-title">
                    {selected.description && <p className="muted text-sm">{selected.description}</p>}
                    {coverageText(selected) && <p className="faint text-xs">{coverageText(selected)}</p>}
                  </div>
                )}
                <AddDocuments collectionId={selected.id} jobs={status.data?.jobs ?? []} developer={false} />
                <LinkedFolders
                  collectionId={selected.id}
                  jobs={status.data?.jobs ?? []}
                  local={status.data?.local ?? true}
                />
                <DocumentList collectionId={selected.id} />
                <SearchBox collectionName={selected.name} />
              </section>
            )}
          </div>
        )}
      </QueryState>
    </div>
  );
}
