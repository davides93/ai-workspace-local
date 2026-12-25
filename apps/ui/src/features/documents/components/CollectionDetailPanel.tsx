import type { KbCollection, KbJob } from "../../../shared/api/types";
import { coverageText } from "../model/kb";
import { AddDocuments } from "./AddDocuments";
import { DocumentList } from "./DocumentList";
import { LinkedFolders } from "./LinkedFolders";
import { SearchBox } from "./SearchBox";

interface Props {
  collection: KbCollection;
  jobs: KbJob[];
  /** True when talking to the local machine; paired remote devices see the linked folders read-only. */
  local: boolean;
  developer: boolean;
  showHeading: boolean;
}

/** Shared collection metadata, upload controls, linked folders, document list, and search box for both document surfaces. */
export function CollectionDetailPanel({ collection, jobs, local, developer, showHeading }: Props) {
  const coverage = coverageText(collection);
  const showTitle = showHeading || Boolean(collection.description || coverage);

  return (
    <>
      {showTitle && (
        <div className="kb-title">
          {showHeading && <h2>{collection.name}</h2>}
          {collection.description && <p className="muted text-sm">{collection.description}</p>}
          {coverage && <p className="faint text-xs">{coverage}</p>}
        </div>
      )}
      <AddDocuments collectionId={collection.id} jobs={jobs} developer={developer} />
      <LinkedFolders collectionId={collection.id} jobs={jobs} local={local} />
      <DocumentList collectionId={collection.id} />
      <SearchBox collectionName={collection.name} />
    </>
  );
}
