// @vitest-environment jsdom
/// <reference types="node" />
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { UseQueryResult } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { hasNavigation } from "../../app/navigation";
import { Rail } from "../../app/shell/Rail";

vi.mock("../../app/navigation", async (importOriginal) => {
  const mod = await importOriginal<typeof import("../../app/navigation")>();
  return { ...mod, hasNavigation: vi.fn(mod.hasNavigation) };
});

import { ChatHeader } from "../../features/chat/components/ChatHeader";
import { SessionList } from "../../features/chat/components/SessionList";
import { InboxBadge } from "../../features/inbox/components/InboxBadge";
import { MockTransport } from "../../shared/api/mock";
import type { Proposal, Session } from "../../shared/api/types";
import { renderIn } from "../../test-utils/render";
import { AccessibleText, BackLink, Button, Chip, Chips } from "./index";

afterEach(cleanup);

const makeOpenProposal = (id: string): Proposal => ({
  id,
  kind: "proposal",
  source: "heartbeat",
  title: `Proposta ${id}`,
  noticed: "Qualcosa di utile",
  instruction: "Fai questo",
  agent_id: "operator",
  status: "open",
  created_at: "2026-12-14T12:00:00.000Z",
  expires_at: "2026-12-15T12:00:00.000Z",
});

const emptySessionsQuery = (): UseQueryResult<Session[]> =>
  ({
    data: [],
    isPending: false,
    isError: false,
    error: null,
    refetch: vi.fn(),
  }) as unknown as UseQueryResult<Session[]>;

describe("accessible-name primitives", () => {
  it("BackLink keeps the visible label at the start of the accessible name with trailing sr-only context", () => {
    render(<BackLink to="/teams" label="Team" srSuffix="Back to teams" />);
    const link = screen.getByRole("link", { name: "Team — Back to teams" });
    expect(link).toHaveAttribute("href", "#/teams");
    expect(link).not.toHaveAttribute("aria-label");
    expect(link.querySelector(".sr-only")?.textContent).toBe("— Back to teams");
  });

  it("BackLink omits the sr-only span when srSuffix is not provided", () => {
    render(<BackLink to="/agents" label="Agents" />);
    const link = screen.getByRole("link", { name: "Agents" });
    expect(link.querySelector(".sr-only")).toBeNull();
  });

  it("Button appends srSuffix with a leading space so visible text stays first across dynamic states", () => {
    const { rerender } = render(<Button srSuffix="Ollama">Start</Button>);
    const btn = screen.getByRole("button", { name: "Start Ollama" });
    expect(btn).not.toHaveAttribute("aria-label");
    expect(btn.querySelector(".sr-only")?.textContent).toBe("Ollama");

    rerender(
      <Button disabled srSuffix="Ollama">
        Starting…
      </Button>,
    );
    expect(screen.getByRole("button", { name: "Starting… Ollama" })).toBeDisabled();
  });

  it("AccessibleText hides visual content from assistive technology and exposes spoken text via .sr-only", () => {
    const { container } = render(
      <button type="button">
        <AccessibleText className="mono" label="Pagina 2 di 5" title="Pagina 2 di 5">
          2 / 5
        </AccessibleText>
      </button>,
    );
    const btn = screen.getByRole("button", { name: "Pagina 2 di 5" });
    const outer = container.querySelector("span.mono");
    expect(outer).not.toBeNull();
    expect(outer).not.toHaveAttribute("aria-label");
    expect(outer).toHaveAttribute("title", "Pagina 2 di 5");
    expect(outer?.querySelector('[aria-hidden="true"]')?.textContent).toBe("2 / 5");
    expect(outer?.querySelector(".sr-only")?.textContent).toBe("Pagina 2 di 5");
    expect(btn).toBeInTheDocument();
  });

  it("Chips sets role='group' and aria-label only when label is provided and merges className", () => {
    const { rerender, container } = render(
      <Chips className="peer-models" label="Runtime condivisi">
        <Chip>ollama</Chip>
      </Chips>,
    );
    const group = screen.getByRole("group", { name: "Runtime condivisi" });
    expect(group).toHaveClass("chips", "peer-models");

    rerender(
      <Chips className="peer-models">
        <Chip>ollama</Chip>
      </Chips>,
    );
    expect(screen.queryByRole("group")).toBeNull();
    const div = container.querySelector(".chips.peer-models");
    expect(div).not.toBeNull();
    expect(div).not.toHaveAttribute("role");
    expect(div).not.toHaveAttribute("aria-label");
  });

  it("InboxBadge renders nothing for 0 proposals, AccessibleText by default, and aria-hidden when decorative", async () => {
    const emptyApi = new MockTransport();
    vi.spyOn(emptyApi, "proposals").mockResolvedValue([]);
    const { container: emptyContainer, unmount: unmountEmpty } = renderIn(<InboxBadge />, emptyApi);
    await waitFor(() => expect(emptyApi.proposals).toHaveBeenCalled());
    expect(emptyContainer.querySelector(".nav-badge")).toBeNull();
    unmountEmpty();

    const oneApi = new MockTransport();
    vi.spyOn(oneApi, "proposals").mockResolvedValue([makeOpenProposal("p1")]);
    const { container: oneContainer, unmount: unmountOne } = renderIn(
      <a href="#/inbox">
        <span>Inbox</span> <InboxBadge />
      </a>,
      oneApi,
    );
    await waitFor(() => expect(oneContainer.querySelector(".nav-badge")).not.toBeNull());
    const badgeOne = oneContainer.querySelector(".nav-badge")!;
    expect(badgeOne).not.toHaveAttribute("aria-label");
    expect(badgeOne.querySelector('[aria-hidden="true"]')?.textContent).toBe("1");
    expect(badgeOne.querySelector(".sr-only")?.textContent).toBe("1 proposta in attesa");
    expect(screen.getByRole("link", { name: "Inbox 1 proposta in attesa" })).toBeInTheDocument();
    unmountOne();

    const multiApi = new MockTransport();
    vi.spyOn(multiApi, "proposals").mockResolvedValue([makeOpenProposal("p1"), makeOpenProposal("p2")]);
    const { container: decoContainer } = renderIn(<InboxBadge decorative />, multiApi);
    await waitFor(() => expect(decoContainer.querySelector(".nav-badge")).not.toBeNull());
    const decoBadge = decoContainer.querySelector(".nav-badge")!;
    expect(decoBadge).toHaveAttribute("aria-hidden", "true");
    expect(decoBadge).not.toHaveAttribute("aria-label");
    expect(decoBadge.querySelector(".sr-only")).toBeNull();
    expect(decoBadge.textContent).toBe("2");
  });

  it("simple-mode menu buttons in SessionList, ChatHeader, and Rail announce pending proposal count without duplicating InboxBadge", async () => {
    const withProposals = new MockTransport();
    vi.spyOn(withProposals, "proposals").mockResolvedValue([makeOpenProposal("p1"), makeOpenProposal("p2")]);

    const { container: c1, unmount: u1 } = renderIn(
      <SessionList
        sessions={emptySessionsQuery()}
        agents={[]}
        defaultAgent="assistant"
        simple
        activeId={null}
        creating={false}
        query=""
        onQueryChange={vi.fn()}
        showArchived={false}
        onToggleArchived={vi.fn()}
        onCreate={vi.fn()}
        onSelect={vi.fn()}
        onPin={vi.fn()}
        onArchive={vi.fn()}
        onBranch={vi.fn()}
        onDeleted={vi.fn()}
      />,
      withProposals,
    );
    await waitFor(() => expect(screen.getByRole("button", { name: "Altro 2 proposte in attesa" })).toBeInTheDocument());
    const sessionMenuBtn = screen.getByRole("button", { name: "Altro 2 proposte in attesa" });
    expect(sessionMenuBtn).not.toHaveAttribute("aria-label");
    expect(c1.querySelector(".ws-foot-menu-wrap .nav-badge")).toHaveAttribute("aria-hidden", "true");
    u1();

    const { container: c2, unmount: u2 } = renderIn(
      <ChatHeader
        session={null}
        agent={null}
        profile={null}
        running={false}
        simple
        inspectorOpen={false}
        onToggleInspector={vi.fn()}
        onOpenWorktree={vi.fn()}
        onOpenMenu={vi.fn()}
      />,
      withProposals,
    );
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Altro · 2 proposte in attesa" })).toBeInTheDocument(),
    );
    expect(c2.querySelector(".ws-menu-wrap .nav-badge")).toHaveAttribute("aria-hidden", "true");
    u2();

    vi.mocked(hasNavigation).mockReturnValue(false);
    try {
      const { container: c3, unmount: u3 } = renderIn(
        <Rail onKill={vi.fn()} onOpenPalette={vi.fn()} onOpenMenu={vi.fn()} />,
        withProposals,
      );
      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Strumenti rapidi 2 proposte in attesa" })).toBeInTheDocument(),
      );
      const railMenuBtn = screen.getByRole("button", { name: "Strumenti rapidi 2 proposte in attesa" });
      expect(railMenuBtn).not.toHaveAttribute("aria-label");
      expect(c3.querySelector(".rail-menu-wrap .nav-badge")).toHaveAttribute("aria-hidden", "true");
      u3();
    } finally {
      vi.mocked(hasNavigation).mockReset();
    }

    const noProposals = new MockTransport();
    vi.spyOn(noProposals, "proposals").mockResolvedValue([]);
    const { unmount: u4 } = renderIn(
      <ChatHeader
        session={null}
        agent={null}
        profile={null}
        running={false}
        simple
        inspectorOpen={false}
        onToggleInspector={vi.fn()}
        onOpenWorktree={vi.fn()}
        onOpenMenu={vi.fn()}
      />,
      noProposals,
    );
    await waitFor(() => expect(noProposals.proposals).toHaveBeenCalled());
    expect(screen.getByRole("button", { name: "Altro" })).toBeInTheDocument();
    u4();
  });
});

/** Walks a directory recursively and returns all `.tsx` source files (excluding test files). */
function collectTsxFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectTsxFiles(full));
    } else if (entry.isFile() && entry.name.endsWith(".tsx") && !entry.name.endsWith(".test.tsx")) {
      out.push(full);
    }
  }
  return out;
}

/**
 * Finds `<div ...>` and `<span ...>` opening tags in TSX source code (handling multiline tags,
 * strings, and nested `{...}` JSX expressions) and returns any that set `aria-label` without
 * an explicit non-generic `role`.
 */
function findProhibitedAriaLabels(source: string): Array<{ line: number; tag: string }> {
  const violations: Array<{ line: number; tag: string }> = [];
  const len = source.length;
  let i = 0;

  const lineAt = (idx: number) => source.slice(0, idx).split("\n").length;

  while (i < len) {
    // Skip single-line comments.
    if (source[i] === "/" && source[i + 1] === "/") {
      const nl = source.indexOf("\n", i + 2);
      i = nl === -1 ? len : nl + 1;
      continue;
    }
    // Skip block comments.
    if (source[i] === "/" && source[i + 1] === "*") {
      const end = source.indexOf("*/", i + 2);
      i = end === -1 ? len : end + 2;
      continue;
    }
    // Match `<div` or `<span` followed by whitespace, `/`, or `>`.
    if (source[i] === "<") {
      const slice = source.slice(i);
      const match = /^<(div|span)(?=[\s/>])/.exec(slice);
      if (match) {
        const start = i;
        let j = i + match[0].length;
        let braceDepth = 0;
        let quote: string | null = null;
        while (j < len) {
          const ch = source[j];
          if (quote) {
            if (ch === "\\" && quote !== "`") {
              j += 2;
              continue;
            }
            if (ch === quote) quote = null;
            j += 1;
            continue;
          }
          if (ch === '"' || ch === "'" || ch === "`") {
            quote = ch;
            j += 1;
            continue;
          }
          if (ch === "{") {
            braceDepth += 1;
            j += 1;
            continue;
          }
          if (ch === "}") {
            braceDepth = Math.max(0, braceDepth - 1);
            j += 1;
            continue;
          }
          if (ch === ">" && braceDepth === 0) {
            j += 1;
            break;
          }
          j += 1;
        }
        const openingTag = source.slice(start, j);
        const hasAriaLabel = /\baria-label\s*=|["']aria-label["']\s*:/.test(openingTag);
        if (hasAriaLabel) {
          const hasExplicitRole = /\brole\s*=|\brole\s*:/.test(openingTag);
          const hasGenericRole = /\brole\s*[:=]\s*["'](generic|none|presentation)["']/.test(openingTag);
          if (!hasExplicitRole || hasGenericRole) {
            violations.push({ line: lineAt(start), tag: openingTag.replace(/\s+/g, " ").trim() });
          }
        }
        i = j;
        continue;
      }
    }
    i += 1;
  }

  return violations;
}

describe("static ARIA guard", () => {
  it("flags zero <div> or <span> elements with aria-label and no explicit non-generic role across apps/ui/src", () => {
    const srcRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
    const files = collectTsxFiles(srcRoot);
    expect(files.length).toBeGreaterThan(0);

    const violations: string[] = [];
    for (const file of files) {
      const content = fs.readFileSync(file, "utf8");
      for (const v of findProhibitedAriaLabels(content)) {
        const rel = path.relative(srcRoot, file);
        violations.push(`${rel}:${v.line} -> ${v.tag}`);
      }
    }
    expect(violations).toEqual([]);
  });

  it("detects prohibited aria-label on generic div/span in synthetic snippets", () => {
    expect(findProhibitedAriaLabels(`<span className="badge" aria-label="3 items">3</span>`)).toHaveLength(1);
    expect(findProhibitedAriaLabels(`<div\n  className="box"\n  aria-label="Box"\n/>`)).toHaveLength(1);
    expect(findProhibitedAriaLabels(`<div role="generic" aria-label="Box" />`)).toHaveLength(1);
    expect(findProhibitedAriaLabels(`<div role="group" aria-label="Box" />`)).toHaveLength(0);
    expect(
      findProhibitedAriaLabels(`<div {...(ok ? { role: "application", "aria-label": "Viewer" } : {})} />`),
    ).toHaveLength(0);
  });
});
