import { useState } from "react";
import type { McpServer } from "../../../shared/api/types";
import { t, tNode } from "../../../shared/i18n";
import { useSystem } from "../../../shared/query/system";
import { Button, Dialog, EmptyState, Icon, QueryState, Section } from "../../../shared/ui";
import {
  useApproveMcp,
  useMcpServers,
  useMcpSignIn,
  useMcpSignOut,
  useReconnectMcp,
  useRemoveMcpServer,
  useSaveMcpServer,
  useSetToolsEnabled,
  useTools,
} from "../api";
import { draftFromServer, draftToPayload } from "../model/mcpForm";
import { McpServerCard } from "./McpServerCard";
import { McpServerDrawer } from "./McpServerDrawer";
/** MCP servers: list with state and tools, add/edit drawer, remove with confirmation. */
export function McpTab() {
  const servers = useMcpServers();
  const tools = useTools();
  const save = useSaveMcpServer();
  const remove = useRemoveMcpServer();
  const setTools = useSetToolsEnabled();
  const reconnect = useReconnectMcp();
  const signIn = useMcpSignIn();
  const signOut = useMcpSignOut();
  const approve = useApproveMcp();
  const system = useSystem();
  const isolationAvailable = system.data?.mcp_sandbox ?? false;
  // `"new"` opens an empty form, a server opens it for editing.
  const [editing, setEditing] = useState<McpServer | "new" | null>(null);
  const [removing, setRemoving] = useState<McpServer | null>(null);

  const isolate = (s: McpServer) =>
    save.mutate({ ...draftToPayload(draftFromServer(s)), sandbox: "workspace-write", sandbox_network: true });
  const toggleServer = (s: McpServer, enabled: boolean) =>
    save.mutate(draftToPayload({ ...draftFromServer(s), enabled }));

  return (
    <Section
      title={t("capabilities.server_mcp")}
      hint={<>{tNode("capabilities.stdio_o_streamable_http_i", { code: <code>mcp__server__tool</code> })}</>}
      actions={
        <Button variant="primary" icon="plus" onClick={() => setEditing("new")}>
          {t("capabilities.aggiungi_server")}
        </Button>
      }
    >
      <div className="panel cap-notice">
        <div className="row nowrap cap-notice-body">
          <Icon name="alert" size={20} />
          <p className="text-sm">
            <b>{t("capabilities.un_server_stdio_e_un_2")}</b>{" "}
            {isolationAvailable
              ? t("capabilities.i_nuovi_server_partono_isolati")
              : t("capabilities.su_questo_sistema_l_isolamento")}{" "}
            {t("capabilities.confirm_before_start")}
          </p>
        </div>
      </div>

      <QueryState
        query={servers}
        isEmpty={(l) => l.length === 0}
        empty={
          <EmptyState
            icon="plug"
            title={t("capabilities.nessun_server_mcp")}
            description={t("capabilities.un_server_mcp_aggiunge_tool")}
            action={
              <Button variant="primary" icon="plus" onClick={() => setEditing("new")}>
                {t("capabilities.aggiungi_il_primo_server")}
              </Button>
            }
          />
        }
      >
        {(list) => (
          <div className="stack stack-lg">
            {list.map((s) => (
              <McpServerCard
                key={s.id}
                server={s}
                tools={tools.data ?? []}
                onToggleServer={(enabled) => toggleServer(s, enabled)}
                onToggleTool={(name, enabled) => setTools.mutate({ names: [name], enabled })}
                onEdit={() => setEditing(s)}
                onRemove={() => setRemoving(s)}
                onReconnect={() => reconnect.mutate(s)}
                onSignIn={() => signIn.mutate(s)}
                onSignOut={() => signOut.mutate(s)}
                onApprove={() => approve.mutate(s)}
                onIsolate={() => isolate(s)}
                isolationAvailable={isolationAvailable}
                busy={
                  approve.isPending || save.isPending || reconnect.isPending || signIn.isPending || signOut.isPending
                }
              />
            ))}
          </div>
        )}
      </QueryState>

      {editing && (
        <McpServerDrawer
          key={editing === "new" ? "new" : editing.id}
          server={editing === "new" ? null : editing}
          others={(servers.data ?? []).filter((s) => editing === "new" || s.id !== editing.id).map((s) => s.name)}
          saving={save.isPending}
          onSave={async (payload) => {
            try {
              await save.mutateAsync(payload);
              setEditing(null);
              return true;
            } catch {
              return false;
            }
          }}
          onClose={() => setEditing(null)}
        />
      )}
      {removing && (
        <Dialog
          title={t("capabilities.rimuovi_il_server_mcp")}
          size="sm"
          onClose={() => setRemoving(null)}
          footer={
            <>
              <Button onClick={() => setRemoving(null)}>{t("capabilities.annulla")}</Button>
              <Button
                variant="danger"
                icon="trash"
                disabled={remove.isPending}
                onClick={() => remove.mutate(removing, { onSettled: () => setRemoving(null) })}
              >
                {t("capabilities.rimuovi_2")}
              </Button>
            </>
          }
        >
          <p>
            {tNode("capabilities.confirm_remove", { name: <b>{removing.name}</b> }, { count: removing.tools.length })}
          </p>
        </Dialog>
      )}
    </Section>
  );
}
