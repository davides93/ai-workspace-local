import { createElement, Fragment, memo, useMemo, type ReactNode } from "react";
import { cx } from "../lib/cx";
import { CodeBlock } from "./CodeBlock";
import { parseMarkdown, type Block, type Inline, type ListItem } from "./markdownParse";
import "./markdown.css";

import { t as tr } from "../i18n";
export type CitationRenderer = (index: number) => ReactNode | null;

const CITATION_RE = /\[(\d+)\]/g;

function renderTextWithCitations(text: string, renderCitation?: CitationRenderer): ReactNode {
  if (!renderCitation || !text.includes("[")) return text;
  CITATION_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  let last = 0;
  let out: ReactNode[] | null = null;
  while ((match = CITATION_RE.exec(text)) !== null) {
    const idx = Number(match[1]);
    const rendered = idx >= 1 ? renderCitation(idx) : null;
    if (rendered === null || rendered === undefined) continue;
    if (!out) out = [];
    if (match.index > last) out.push(text.slice(last, match.index));
    out.push(<Fragment key={`c-${match.index}-${idx}`}>{rendered}</Fragment>);
    last = match.index + match[0].length;
  }
  if (!out) return text;
  if (last < text.length) out.push(text.slice(last));
  return out;
}

function renderInline(nodes: Inline[], renderCitation?: CitationRenderer): ReactNode[] {
  return nodes.map((n, i) => {
    switch (n.t) {
      case "text":
        return <Fragment key={i}>{renderTextWithCitations(n.v, renderCitation)}</Fragment>;
      case "code":
        return <code key={i}>{n.v}</code>;
      case "strong":
        return <strong key={i}>{renderInline(n.c, renderCitation)}</strong>;
      case "em":
        return <em key={i}>{renderInline(n.c, renderCitation)}</em>;
      case "del":
        return <del key={i}>{renderInline(n.c, renderCitation)}</del>;
      case "br":
        return <br key={i} />;
      case "link":
        // Never transform `[N]` inside standard Markdown link labels.
        return <a key={i} href={n.href} target="_blank" rel="noopener noreferrer">{renderInline(n.c)}</a>;
    }
  });
}

function ListItemView({ item, tight, renderCitation }: { item: ListItem; tight: boolean; renderCitation?: CitationRenderer }) {
  const content = item.blocks.map((b, i) =>
    tight && b.t === "p" ? <Fragment key={i}>{renderInline(b.c, renderCitation)}</Fragment> : <BlockView key={i} block={b} renderCitation={renderCitation} />,
  );
  if (item.checked === undefined) return <li>{content}</li>;
  return (
    <li className="md-task">
      <input type="checkbox" checked={item.checked} disabled aria-label={item.checked ? tr("ui.completato") : tr("ui.da_fare")} />
      <div>{content}</div>
    </li>
  );
}

/** One top-level block. Memoized on the block object, which the parse cache keeps stable while a message streams. */
const BlockView = memo(function BlockView({ block, renderCitation }: { block: Block; renderCitation?: CitationRenderer }) {
  switch (block.t) {
    case "p":
      // The role is spelled out (it is the one `<p>` has anyway): in a long conversation the replies far from the end are skipped by
      // `content-visibility: auto` and Chromium then leaves the implicit paragraph role out of the accessibility tree; an explicit one stays.
      return <p role="paragraph">{renderInline(block.c, renderCitation)}</p>;
    case "h":
      // Messages sit under the page's h1/h2: their headings start at h3.
      return createElement(`h${block.level + 2}`, { className: `md-h md-h${block.level}` }, renderInline(block.c, renderCitation));
    case "code":
      return <CodeBlock code={block.v} title={block.lang || undefined} lang={block.lang} />;
    case "list": {
      const items = block.items.map((it, i) => <ListItemView key={i} item={it} tight={block.tight} renderCitation={renderCitation} />);
      return block.ordered ? <ol start={block.start}>{items}</ol> : <ul>{items}</ul>;
    }
    case "quote":
      return <blockquote>{block.c.map((b, i) => <BlockView key={i} block={b} renderCitation={renderCitation} />)}</blockquote>;
    case "hr":
      return <hr />;
    case "table":
      return (
        <div className="md-table">
          <table>
            <thead>
              <tr>{block.head.map((h, i) => <th key={i} scope="col" className={block.align[i] ? `md-al-${block.align[i]}` : undefined}>{renderInline(h, renderCitation)}</th>)}</tr>
            </thead>
            <tbody>
              {block.rows.map((r, ri) => (
                <tr key={ri}>{r.map((c, i) => <td key={i} className={block.align[i] ? `md-al-${block.align[i]}` : undefined}>{renderInline(c, renderCitation)}</td>)}</tr>
              ))}
            </tbody>
          </table>
        </div>
      );
  }
});

/**
 * Safe Markdown (no HTML passthrough, see `markdownParse.ts`). Parsing is cached per text and
 * incremental, so a message that streams re-parses only its last block and the older messages
 * of the conversation cost nothing.
 */
export const Markdown = memo(function Markdown({ text, streaming = false, className, renderCitation }: { text: string; streaming?: boolean; className?: string; renderCitation?: CitationRenderer }) {
  const blocks = useMemo(() => parseMarkdown(text), [text]);
  return (
    <div className={cx("md", streaming && "is-streaming", className)}>
      {blocks.map((b, i) => <BlockView key={i} block={b} renderCitation={renderCitation} />)}
    </div>
  );
});
