import type { SavedPrompt, SavedPromptCreate, SavedPromptPatch } from "../types";
import { ApiError } from "../http";
import { nid, now } from "./fixtures";

const SLUG_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/;

const SEED_PROMPTS: readonly SavedPrompt[] = [
  {
    id: "prm_summarize",
    slug: "summarize",
    title: "Summarize PDF folder",
    description: "Scan a local directory and produce a structured summary of all PDF documents.",
    body: "Scan the PDF files in {{folder}} and write a structured summary in a {{tone}} tone.",
    tags: ["pdf", "files"],
    pinned: true,
    updated_at: "2026-12-16T09:00:00Z",
  },
  {
    id: "prm_compare_quotes",
    slug: "compare-quotes",
    title: "Compare vendor quotes",
    description: "Extract pricing, delivery terms, and SLA differences across attached proposals.",
    body: "Compare all vendor quotes in {{folder}}, highlighting pricing, delivery timelines, and SLA gaps in a {{tone}} tone.",
    tags: ["quotes", "comparison"],
    pinned: true,
    updated_at: "2026-12-16T08:30:00Z",
  },
  {
    id: "prm_meeting_brief",
    slug: "meeting-brief",
    title: "Meeting room & agenda brief",
    description: "Draft a concise pre-read with attendees, goals, and open action items.",
    body: "Draft a concise meeting pre-read with attendees, goals, and open action items in a {{tone}} tone.",
    tags: ["meetings"],
    pinned: false,
    updated_at: "2026-12-16T08:00:00Z",
  },
  {
    id: "prm_summary_email",
    slug: "summary-email",
    title: "Draft executive summary email",
    description: "Turn recent notes into a crisp status update email.",
    body: "Draft a brief executive summary email tailored for {{audience}} covering key highlights and next steps.",
    tags: ["email"],
    pinned: false,
    updated_at: "2026-12-16T07:30:00Z",
  },
  {
    id: "prm_sum_totals",
    slug: "sum-totals",
    title: "Total invoice amounts",
    description: "Sum line items and flag any mismatched tax totals across invoices.",
    body: "List every invoice in the current workspace, sum the net and gross totals, and flag any tax discrepancies.",
    tags: ["finance"],
    pinned: false,
    updated_at: "2026-12-16T07:00:00Z",
  },
];

function validateSlug(raw: string): string {
  const trimmed = raw.trim().replace(/^\//, "");
  if (!trimmed) throw new ApiError(400, "slug is required");
  if (!SLUG_RE.test(trimmed)) {
    throw new ApiError(400, "slug must be lowercase letters, digits, hyphens, or underscores");
  }
  return trimmed;
}

function validateTitle(raw: string): string {
  const title = raw.trim();
  if (!title) throw new ApiError(400, "title is required");
  if (title.length > 120) throw new ApiError(400, "title is too long (max 120 characters)");
  return title;
}

function validateBody(raw: string): string {
  const body = raw.trim();
  if (!body) throw new ApiError(400, "prompt body is required");
  return body;
}

function normalizeTags(raw?: string[]): string[] {
  if (!raw) return [];
  const out: string[] = [];
  for (const tag of raw) {
    const t = tag.trim();
    if (t && !out.some((x) => x.toLowerCase() === t.toLowerCase())) {
      out.push(t);
      if (out.length >= 16) break;
    }
  }
  return out;
}

function sortPrompts(items: SavedPrompt[]): SavedPrompt[] {
  return [...items].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    if (a.updated_at !== b.updated_at) return b.updated_at.localeCompare(a.updated_at);
    return a.slug.localeCompare(b.slug);
  });
}

export class PromptStore {
  private items: SavedPrompt[];

  constructor(seed: readonly SavedPrompt[] = SEED_PROMPTS) {
    this.items = seed.map((p) => ({ ...p, tags: [...p.tags] }));
  }

  list(): SavedPrompt[] {
    return sortPrompts(this.items).map((p) => ({ ...p, tags: [...p.tags] }));
  }

  create(input: SavedPromptCreate): SavedPrompt {
    const slug = validateSlug(input.slug);
    const title = validateTitle(input.title);
    const body = validateBody(input.body);
    const description = (input.description ?? "").trim();
    if (this.items.some((p) => p.slug === slug)) {
      throw new ApiError(409, `prompt slug '/${slug}' already exists`);
    }
    const created: SavedPrompt = {
      id: nid("prm"),
      slug,
      title,
      description,
      body,
      tags: normalizeTags(input.tags),
      pinned: !!input.pinned,
      updated_at: now(),
    };
    this.items.push(created);
    return { ...created, tags: [...created.tags] };
  }

  patch(id: string, patch: SavedPromptPatch): SavedPrompt {
    const existing = this.items.find((p) => p.id === id);
    if (!existing) throw new ApiError(404, `prompt ${id} not found`);
    if (patch.slug !== undefined) {
      const slug = validateSlug(patch.slug);
      if (slug !== existing.slug && this.items.some((p) => p.id !== id && p.slug === slug)) {
        throw new ApiError(409, `prompt slug '/${slug}' already exists`);
      }
      existing.slug = slug;
    }
    if (patch.title !== undefined) existing.title = validateTitle(patch.title);
    if (patch.description !== undefined) existing.description = patch.description.trim();
    if (patch.body !== undefined) existing.body = validateBody(patch.body);
    if (patch.tags !== undefined) existing.tags = normalizeTags(patch.tags);
    if (patch.pinned !== undefined) existing.pinned = patch.pinned;
    existing.updated_at = now();
    return { ...existing, tags: [...existing.tags] };
  }

  delete(id: string): void {
    const idx = this.items.findIndex((p) => p.id === id);
    if (idx < 0) throw new ApiError(404, `prompt ${id} not found`);
    this.items.splice(idx, 1);
  }
}
