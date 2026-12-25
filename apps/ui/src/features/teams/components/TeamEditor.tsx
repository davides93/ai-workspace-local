import { Link } from "../../../app/router";
import type { TeamDef } from "../../../shared/api/types";
import { tNode, t as tr } from "../../../shared/i18n";
import { useEntityEditor } from "../../../shared/lib/useEntityEditor";
import { useMediaQuery } from "../../../shared/lib/useMediaQuery";
import {
  BackLink,
  Button,
  CopyButton,
  DecisionDialog,
  EmptyState,
  Field,
  FormSection,
  FormSections,
  Icon,
  Input,
  Panel,
  QueryState,
  SaveBar,
  Skeleton,
  Textarea,
  UnsavedChangesDialog,
} from "../../../shared/ui";
import { BudgetSection } from "../../agents/components/BudgetSection";
import { OutputSection } from "../../agents/components/OutputSection";
import { useAgentOptions, useDeleteTeam, useSaveTeam, useTeams } from "../api";
import { blankTeam, duplicateTeam, idForNew, NEW_TEAM, normalizeTeam, validateTeam } from "../model/teams";
import { MembersSection } from "./MembersSection";
/** The detail of `#/teams/:teamId`: a form in sections (identity, members, response, budget). */
export function TeamEditor({ teamId, from }: { teamId: string; from?: string }) {
  const teams = useTeams();
  const { options, loaded } = useAgentOptions();
  const save = useSaveTeam();
  const del = useDeleteTeam();
  const isPhone = useMediaQuery("(max-width: 700px)");

  const {
    isNew,
    scope,
    saved,
    draft,
    setDraft,
    dirty,
    schemaKey,
    setSchemaError,
    discard,
    guard,
    shown,
    canSave,
    confirmDelete,
    setConfirmDelete,
    cancelDelete,
    submit,
    remove,
  } = useEntityEditor({
    data: teams.data,
    id: teamId,
    newId: NEW_TEAM,
    from,
    blank: blankTeam,
    duplicate: duplicateTeam,
    normalize: normalizeTeam,
    validate: (d) =>
      validateTeam(d, {
        agentIds: options.filter((o) => !o.remote).map((o) => o.id),
        agentsLoaded: loaded,
        otherNames: (teams.data ?? []).filter((t) => t.id !== d.id).map((t) => t.name),
      }),
    onSave: (d) =>
      save.mutateAsync(normalizeTeam(teamId === NEW_TEAM ? { ...d, id: idForNew(d.name, teams.data ?? []) } : d)),
    onDelete: (id, onSuccess) => del.mutate(id, { onSuccess }),
    onDeleteReset: del.reset,
    itemPath: (id) => `/teams/${encodeURIComponent(id)}`,
    listPath: "/teams",
  });

  if (teams.isPending)
    return (
      <Panel>
        <Skeleton height={220} />
      </Panel>
    );
  if (teams.isError && !teams.data) return <QueryState query={teams}>{() => null}</QueryState>;
  if (!draft || !saved) {
    return (
      <Panel>
        <EmptyState
          icon="team"
          headingLevel={isPhone ? 1 : 3}
          title={tr("teams.team_non_trovato")}
          description={tr("teams.questo_team_non_esiste_piu")}
          action={
            <Link to="/teams" className="btn">
              {tr("teams.torna_ai_team")}
            </Link>
          }
        />
      </Panel>
    );
  }

  const change = (patch: Partial<TeamDef>) => setDraft((d) => ({ ...d, ...patch }));
  const nameError = shown.find((i) => i.field === "name" && i.level === "error")?.message;
  const nameWarn = shown.find((i) => i.field === "name" && i.level === "warn")?.message;
  return (
    <div className="stack stack-lg">
      <Panel
        headingLevel={isPhone ? 1 : 2}
        backAction={<BackLink to="/teams" label={tr("teams.team")} srSuffix={tr("teams.torna_ai_team")} />}
        title={
          <span className="agent-title">
            {draft.name.trim() || (isNew ? tr("teams.nuovo_team") : tr("teams.senza_nome"))}
          </span>
        }
        actions={
          !isNew && (
            <div className="detail-actions">
              <Link to={`/teams/${NEW_TEAM}?from=${encodeURIComponent(teamId)}`} className="btn">
                <Icon name="copy" size={15} /> {tr("teams.duplica")}
              </Link>
              <Button variant="danger" icon="trash" onClick={() => setConfirmDelete(true)}>
                {tr("teams.elimina")}
              </Button>
            </div>
          )
        }
      >
        {from && isNew && <p className="faint text-sm mb-3">{tr("teams.copia_di_un_team_esistente")}</p>}
        <FormSections headingLevel={isPhone ? 2 : 3}>
          <FormSection id="identity" title={tr("teams.identita")} hint={tr("teams.come_si_chiama_e_a")}>
            <div className="form-grid">
              <div className="cols-2">
                <Field label={tr("teams.nome")} htmlFor="tm-name" error={nameError} hint={nameWarn}>
                  <Input
                    id="tm-name"
                    value={draft.name}
                    onChange={(e) => change({ name: e.target.value })}
                    placeholder={tr("teams.revisione_del_codice")}
                    aria-invalid={!!nameError}
                    autoComplete="off"
                  />
                </Field>
                <Field
                  label={tr("teams.identificativo")}
                  htmlFor="tm-id"
                  hint={isNew ? tr("teams.si_ricava_dal_nome_al") : tr("teams.lo_usano_le_sessioni_team")}
                >
                  <div className="copyfield-row">
                    <Input id="tm-id" mono readOnly value={draft.id || "—"} />
                    {draft.id && <CopyButton text={draft.id} />}
                  </div>
                </Field>
              </div>
              <Field label={tr("teams.descrizione")} htmlFor="tm-desc" hint={tr("teams.compare_nell_elenco_e_per")}>
                <Textarea
                  id="tm-desc"
                  rows={3}
                  value={draft.description}
                  onChange={(e) => change({ description: e.target.value })}
                  placeholder={tr("teams.che_cosa_fa_il_team")}
                />
              </Field>
            </div>
          </FormSection>
          <FormSection id="members" title={tr("teams.composizione")} hint={tr("teams.strategia_membri_e_chi_li")}>
            <MembersSection team={draft} options={options} issues={shown} onChange={change} />
          </FormSection>
          <FormSection id="output" title={tr("teams.risposta")} hint={tr("teams.il_formato_della_risposta_finale")}>
            <OutputSection key={`${scope}|${schemaKey}`} agent={draft} onChange={change} onError={setSchemaError} />
          </FormSection>
          <FormSection id="budget" title={tr("teams.budget")} hint={tr("teams.quanto_puo_consumare_un_run")}>
            <BudgetSection agent={draft} issues={shown} onChange={change} />
          </FormSection>
        </FormSections>
      </Panel>

      <SaveBar
        dirty={dirty}
        isNew={isNew}
        saving={save.isPending}
        canSave={canSave}
        blocker={tr("teams.correggi_i_campi_evidenziati")}
        saveLabel={isNew ? tr("teams.crea_team") : tr("teams.salva")}
        onSave={() => void submit()}
        onDiscard={discard}
      />

      <UnsavedChangesDialog
        guard={guard}
        subject={tr("teams.il_team", { name: draft.name.trim() || tr("teams.senza_nome_inline") })}
        onSave={submit}
        saving={save.isPending}
        canSave={canSave}
      />
      {confirmDelete && (
        <DecisionDialog
          title={tr("teams.elimina_il_team")}
          confirmLabel={tr("teams.elimina")}
          icon="trash"
          pending={del.isPending}
          error={del.error}
          onCancel={cancelDelete}
          onConfirm={remove}
        >
          <p>{tNode("teams.vuoi_eliminare", { name: <b>{saved.name}</b> })}</p>
        </DecisionDialog>
      )}
    </div>
  );
}
