import { type KeyboardEvent, useId, useMemo, useRef, useState } from "react";
import { useSessionSearch } from "../../features/chat/api";
import type { SessionSearchHit } from "../../shared/api/types";
import { t } from "../../shared/i18n";
import { relTime } from "../../shared/lib/format";
import { HighlightedSnippet } from "../../shared/lib/snippet";
import { Icon, ModalShell } from "../../shared/ui";
import { chatSessionPath, navigate } from "../router";
import { type Command, filterCommands } from "./commands";

type PaletteGroup = "chats" | "go" | "actions";
type PaletteEntry =
  { kind: "chat"; id: string; hit: SessionSearchHit } | { kind: "command"; id: string; command: Command };

/** Ctrl/Cmd+K palette: jump to any section, search past messages, or run a global action without leaving the keyboard. */
const groupName = (g: PaletteGroup) =>
  t(g === "chats" ? "shell.palette_chats" : g === "go" ? "shell.palette_go" : "shell.palette_actions");

export function CommandPalette({ commands, onClose }: { commands: Command[]; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const listId = useId();
  const listRef = useRef<HTMLDivElement>(null);

  const trimmed = query.trim();
  const chatSearch = useSessionSearch(query, { limit: 8, debounceMs: 180, enabled: trimmed.length > 0 });
  const commandResults = useMemo(() => filterCommands(commands, query), [commands, query]);

  const groups = useMemo(() => {
    const out: { g: PaletteGroup; items: PaletteEntry[] }[] = [];
    if (trimmed.length > 0 && chatSearch.hits.length > 0) {
      out.push({
        g: "chats",
        items: chatSearch.hits.map((hit) => ({
          kind: "chat" as const,
          id: `chat-${hit.session_id}-${hit.message_id || "title"}`,
          hit,
        })),
      });
    }
    const commandGroupOrder: readonly ("go" | "actions")[] =
      trimmed.length > 0 && commandResults[0]?.group === "actions" ? ["actions", "go"] : ["go", "actions"];
    for (const g of commandGroupOrder) {
      const items = commandResults
        .filter((c) => c.group === g)
        .map((command) => ({ kind: "command" as const, id: command.id, command }));
      if (items.length > 0) out.push({ g, items });
    }
    return out;
  }, [trimmed, chatSearch.hits, commandResults]);

  const flatEntries = useMemo(() => groups.flatMap((x) => x.items), [groups]);
  const index = Math.min(active, Math.max(0, flatEntries.length - 1));
  const activeEntry = flatEntries[index];
  const optionId = (i: number) => `${listId}-opt-${i}`;

  const runEntry = (entry: PaletteEntry) => {
    onClose();
    if (entry.kind === "chat") {
      navigate(chatSessionPath(entry.hit.session_id, entry.hit.message_id || undefined));
    } else {
      entry.command.run();
    }
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next =
        flatEntries.length === 0
          ? 0
          : (index + (e.key === "ArrowDown" ? 1 : -1) + flatEntries.length) % flatEntries.length;
      setActive(next);
      listRef.current?.querySelector(`#${CSS.escape(optionId(next))}`)?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (flatEntries[index]) runEntry(flatEntries[index]);
    }
  };

  let flat = -1;

  return (
    <ModalShell variant="palette" title={t("shell.cerca_e_comandi")} onClose={onClose}>
      <div className="palette-input">
        <Icon name="search" size={18} />
        <input
          data-autofocus
          type="text"
          role="combobox"
          aria-expanded="true"
          aria-controls={listId}
          aria-activedescendant={flatEntries.length ? optionId(index) : undefined}
          aria-autocomplete="list"
          aria-label={t("shell.cerca_una_sezione_o_un")}
          placeholder={t("shell.cerca_chat_sezioni_comandi")}
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setActive(0);
          }}
          onKeyDown={onKey}
        />
        <kbd>Esc</kbd>
      </div>
      <div id={listId} role="listbox" aria-label={t("shell.risultati")} className="palette-list" ref={listRef}>
        {groups.map(({ g, items }) => (
          <div key={g} role="group" aria-label={groupName(g)}>
            <div className="palette-group eyebrow" aria-hidden="true">
              {groupName(g)}
            </div>
            {items.map((entry) => {
              flat += 1;
              const i = flat;
              if (entry.kind === "chat") {
                const { hit } = entry;
                return (
                  <div
                    key={entry.id}
                    id={optionId(i)}
                    role="option"
                    aria-selected={i === index}
                    className="palette-item palette-item-chat"
                    onMouseMove={() => setActive(i)}
                    onClick={() => runEntry(entry)}
                  >
                    <Icon name="chat" size={16} className="palette-chat-icon" />
                    <div className="palette-chat-body">
                      <div className="palette-chat-head">
                        <span className="palette-chat-title">{hit.session_title}</span>
                        <span className="palette-chat-meta">
                          {hit.match_count > 1 && (
                            <span className="palette-match-badge">
                              {t("shell.palette_matches_count", { n: hit.match_count })}
                            </span>
                          )}
                          <span className="faint text-xs">{relTime(hit.updated_at)}</span>
                        </span>
                      </div>
                      {hit.snippet && (
                        <div className="palette-chat-snippet">
                          <HighlightedSnippet text={hit.snippet} />
                        </div>
                      )}
                    </div>
                  </div>
                );
              }
              const c = entry.command;
              return (
                <div
                  key={entry.id}
                  id={optionId(i)}
                  role="option"
                  aria-selected={i === index}
                  className="palette-item"
                  onMouseMove={() => setActive(i)}
                  onClick={() => runEntry(entry)}
                >
                  <Icon name={c.icon} size={16} />
                  <span className="grow">{c.label}</span>
                  {c.hint && <span className="faint text-xs">{c.hint}</span>}
                </div>
              );
            })}
          </div>
        ))}
      </div>
      <div role="status" aria-live="polite" aria-atomic="true">
        {flatEntries.length === 0 && !chatSearch.isLoading && (
          <div className="palette-empty muted">{t("shell.nessun_risultato_per", { query })}</div>
        )}
      </div>
      <div className="palette-footer" aria-hidden="true">
        <span className="palette-hint">
          <kbd>↑/↓</kbd>
          <span>{t("shell.palette_hint_navigate")}</span>
        </span>
        <span className="palette-hint">
          <kbd>Enter</kbd>
          <span>
            {activeEntry?.kind === "chat" && activeEntry.hit.message_id
              ? t("shell.palette_hint_open_message")
              : t("shell.palette_hint_open")}
          </span>
        </span>
        <span className="palette-hint">
          <kbd>Esc</kbd>
          <span>{t("shell.palette_hint_close")}</span>
        </span>
      </div>
    </ModalShell>
  );
}
