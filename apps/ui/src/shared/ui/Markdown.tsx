import { createElement, Fragment, memo, type ReactNode, useEffect, useMemo, useState } from "react";
import { cx } from "../lib/cx";
import { CodeBlock } from "./CodeBlock";
import { type Block, type Inline, type ListItem, parseMarkdown } from "./markdownParse";
import { ScrollRegion } from "./ScrollRegion";
import "./markdown.css";

import { t as tr } from "../i18n";
export type CitationRenderer = (index: number) => ReactNode | null;

const CITATION_RE = /\[(\d+)\]/g;

function renderTextWithCitations(text: string, renderCitation?: CitationRenderer): ReactNode {
  if (!renderCitation || !text.includes("[")) return text;
  CITATION_RE.lastIndex = 0;
  let last = 0;
  let out: ReactNode[] | null = null;
  for (let match = CITATION_RE.exec(text); match !== null; match = CITATION_RE.exec(text)) {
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

type Katex = { renderToString: typeof import("katex").renderToString };

let katexMod: Katex | undefined;
let katexLoading: Promise<Katex> | undefined;

/** Loads KaTeX on demand (separate lazy chunk); a failed fetch is retried on the next math node. */
export function loadKatex(): Promise<Katex> {
  katexLoading ??= import("katex").then(
    (m) => {
      const resolved = ("default" in m && m.default ? m.default : m) as Katex;
      katexMod = resolved;
      return resolved;
    },
    (e: unknown) => {
      katexLoading = undefined;
      throw e;
    },
  );
  return katexLoading;
}

const MathView = memo(function MathView({ tex, display }: { tex: string; display: boolean }) {
  const [katex, setKatex] = useState<Katex | undefined>(katexMod);
  useEffect(() => {
    if (katex) return;
    let alive = true;
    loadKatex().then(
      (m) => alive && setKatex(m),
      () => {
        /* keep plain TeX fallback */
      },
    );
    return () => {
      alive = false;
    };
  }, [katex]);

  const markup = useMemo(() => {
    if (!katex || !tex) return null;
    try {
      return katex.renderToString(tex, {
        displayMode: display,
        output: "mathml",
        trust: false,
        throwOnError: false,
      });
    } catch {
      return null;
    }
  }, [katex, tex, display]);

  if (display) {
    return markup ? (
      <ScrollRegion
        className="md-math-block"
        label={tr("ui.formula_matematica")}
        // biome-ignore lint/security/noDangerouslySetInnerHtml: KaTeX renderToString with trust: false produces trusted MathML markup
        dangerouslySetInnerHTML={{ __html: markup }}
      />
    ) : (
      <ScrollRegion className="md-math-block md-math-fallback" label={tr("ui.formula_matematica")}>
        {tex}
      </ScrollRegion>
    );
  }
  return markup ? (
    // biome-ignore lint/security/noDangerouslySetInnerHtml: KaTeX renderToString with trust: false produces trusted MathML markup
    <span className="md-math-inline" dangerouslySetInnerHTML={{ __html: markup }} />
  ) : (
    <span className="md-math-inline md-math-fallback">{tex}</span>
  );
});

function renderInline(nodes: Inline[], renderCitation?: CitationRenderer): ReactNode[] {
  return nodes.map((n, i) => {
    switch (n.t) {
      case "text":
        return <Fragment key={i}>{renderTextWithCitations(n.v, renderCitation)}</Fragment>;
      case "code":
        return <code key={i}>{n.v}</code>;
      case "math":
        return <MathView key={i} tex={n.v} display={false} />;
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
        return (
          <a key={i} href={n.href} target="_blank" rel="noopener noreferrer">
            {renderInline(n.c)}
          </a>
        );
      default:
        return null;
    }
  });
}

function ListItemView({
  item,
  tight,
  streaming = false,
  renderCitation,
}: {
  item: ListItem;
  tight: boolean;
  streaming?: boolean;
  renderCitation?: CitationRenderer;
}) {
  const content = item.blocks.map((b, i) =>
    tight && b.t === "p" ? (
      <Fragment key={i}>{renderInline(b.c, renderCitation)}</Fragment>
    ) : (
      <BlockView
        key={i}
        block={b}
        streaming={streaming && i === item.blocks.length - 1}
        renderCitation={renderCitation}
      />
    ),
  );
  if (item.checked === undefined) return <li>{content}</li>;
  return (
    <li className="md-task">
      <input
        type="checkbox"
        checked={item.checked}
        disabled
        aria-label={item.checked ? tr("ui.completato") : tr("ui.da_fare")}
      />
      <div>{content}</div>
    </li>
  );
}

/** One top-level block. Memoized on the block object, which the parse cache keeps stable while a message streams. */
const BlockView = memo(function BlockView({
  block,
  streaming = false,
  renderCitation,
}: {
  block: Block;
  streaming?: boolean;
  renderCitation?: CitationRenderer;
}) {
  switch (block.t) {
    case "p":
      // The role is spelled out (it is the one `<p>` has anyway): in a long conversation the replies far from the end are skipped by
      // `content-visibility: auto` and Chromium then leaves the implicit paragraph role out of the accessibility tree; an explicit one stays.
      return <p role="paragraph">{renderInline(block.c, renderCitation)}</p>;
    case "h":
      // Messages sit under the page's h1/h2: their headings start at h3.
      return createElement(
        `h${block.level + 2}`,
        { className: `md-h md-h${block.level}` },
        renderInline(block.c, renderCitation),
      );
    case "code":
      return <CodeBlock code={block.v} title={block.lang || undefined} lang={block.lang} streaming={streaming} />;
    case "math":
      return <MathView tex={block.v} display />;
    case "list": {
      const items = block.items.map((it, i) => (
        <ListItemView
          key={i}
          item={it}
          tight={block.tight}
          streaming={streaming && i === block.items.length - 1}
          renderCitation={renderCitation}
        />
      ));
      return block.ordered ? <ol start={block.start}>{items}</ol> : <ul>{items}</ul>;
    }
    case "quote":
      return (
        <blockquote>
          {block.c.map((b, i) => (
            <BlockView
              key={i}
              block={b}
              streaming={streaming && i === block.c.length - 1}
              renderCitation={renderCitation}
            />
          ))}
        </blockquote>
      );
    case "hr":
      return <hr />;
    case "table":
      return (
        <ScrollRegion className="md-table" label={tr("ui.tabella")}>
          <table>
            <thead>
              <tr>
                {block.head.map((h, i) => (
                  <th key={i} scope="col" className={block.align[i] ? `md-al-${block.align[i]}` : undefined}>
                    {renderInline(h, renderCitation)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((r, ri) => (
                <tr key={ri}>
                  {r.map((c, i) => (
                    <td key={i} className={block.align[i] ? `md-al-${block.align[i]}` : undefined}>
                      {renderInline(c, renderCitation)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </ScrollRegion>
      );
  }
});

/**
 * Safe Markdown (no HTML passthrough, see `markdownParse.ts`). Parsing is cached per text and
 * incremental, so a message that streams re-parses only its last block and the older messages
 * of the conversation cost nothing.
 */
export const Markdown = memo(function Markdown({
  text,
  streaming = false,
  className,
  renderCitation,
}: {
  text: string;
  streaming?: boolean;
  className?: string;
  renderCitation?: CitationRenderer;
}) {
  const blocks = useMemo(() => parseMarkdown(text, { streaming }), [text, streaming]);
  return (
    <div className={cx("md", streaming && "is-streaming", className)}>
      {blocks.map((b, i) => (
        <BlockView key={i} block={b} streaming={streaming && i === blocks.length - 1} renderCitation={renderCitation} />
      ))}
    </div>
  );
});
