import { useEffect, useRef } from "react";
import type { McpPromptInfo, SavedPrompt } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";

export type SlashPromptItem =
  | {
      kind: "saved";
      key: string;
      slug: string;
      title: string;
      description: string;
      varCount: number;
      prompt: SavedPrompt;
    }
  | {
      kind: "mcp";
      key: string;
      slug: string;
      title: string;
      description: string;
      varCount: number;
      mcp: McpPromptInfo;
    }
  | {
      kind: "builtin";
      key: string;
      slug: string;
      title: string;
      description: string;
      varCount: 0;
      command: "temporary";
    };

export function slashOptionId(listboxId: string, index: number): string {
  return `${listboxId}-opt-${index}`;
}

export function SlashCommandPopover({
  listboxId,
  items,
  activeIndex,
  onHover,
  onSelect,
}: {
  listboxId: string;
  items: SlashPromptItem[];
  activeIndex: number;
  onHover: (index: number) => void;
  onSelect: (item: SlashPromptItem) => void;
}) {
  const optionRefs = useRef<(HTMLButtonElement | null)[]>([]);

  useEffect(() => {
    if (activeIndex < 0 || activeIndex >= items.length) return;
    optionRefs.current[activeIndex]?.scrollIntoView?.({ block: "nearest" });
  }, [activeIndex, items.length]);

  if (items.length === 0) return null;

  return (
    <div className="ws-slash-popover">
      <div className="ws-slash-list" id={listboxId} role="listbox" aria-label={t("chat.prompts_slash_label")}>
        {items.map((item, i) => (
          <button
            key={item.key}
            ref={(el) => {
              optionRefs.current[i] = el;
            }}
            id={slashOptionId(listboxId, i)}
            type="button"
            role="option"
            tabIndex={-1}
            aria-selected={i === activeIndex}
            className={`ws-slash-option${i === activeIndex ? " is-active" : ""}`}
            onMouseDown={(e) => e.preventDefault()}
            onMouseEnter={() => onHover(i)}
            onClick={() => onSelect(item)}
          >
            <span className="ws-slash-main">
              <span className="ws-slash-slug mono">/{item.slug}</span>
              <span className="ws-slash-title">{item.title}</span>
            </span>
            <span className="ws-slash-badges">
              {item.kind === "builtin" && <span className="ws-slash-builtin">{t("chat.prompts_builtin_badge")}</span>}
              {item.kind === "mcp" && <span className="ws-slash-mcp">{t("chat.prompts_mcp_badge")}</span>}
              {item.varCount > 0 && (
                <span className="ws-slash-vars">{t("chat.prompts_vars_count", { n: item.varCount })}</span>
              )}
            </span>
          </button>
        ))}
      </div>
      <div className="ws-slash-footer">{t("chat.prompts_slash_footer")}</div>
    </div>
  );
}
