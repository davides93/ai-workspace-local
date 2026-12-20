//! Personal saved prompt library persisted in `Store` (`documents` with `kind = "prompt"`).

use crate::Engine;
use aiw_core::api::{SavedPrompt, SavedPromptCreate, SavedPromptPatch};
use aiw_core::{ids::new_id, now_rfc3339, Error, Result};

const DOC_KIND: &str = "prompt";
const MAX_SLUG_LEN: usize = 64;
const MAX_TITLE_LEN: usize = 120;
const MAX_DESC_LEN: usize = 400;
const MAX_TAGS: usize = 16;
/// A saved prompt is text the person pastes into the composer: same ceiling as a session system prompt.
const MAX_BODY_CHARS: usize = 32_000;
const MAX_TAG_CHARS: usize = 40;

fn validate_slug(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let slug = trimmed.strip_prefix('/').unwrap_or(trimmed);
    if slug.is_empty() {
        return Err(Error::Invalid("slug is required".into()));
    }
    if slug.len() > MAX_SLUG_LEN {
        return Err(Error::Invalid(format!("slug is too long (max {MAX_SLUG_LEN} characters)")));
    }
    let mut chars = slug.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !first_ok || !rest_ok {
        return Err(Error::Invalid("slug must be lowercase letters, digits, hyphens, or underscores".into()));
    }
    Ok(slug.to_string())
}

fn validate_title(raw: &str) -> Result<String> {
    let title = raw.trim();
    if title.is_empty() {
        return Err(Error::Invalid("title is required".into()));
    }
    if title.chars().count() > MAX_TITLE_LEN {
        return Err(Error::Invalid(format!("title is too long (max {MAX_TITLE_LEN} characters)")));
    }
    Ok(title.to_string())
}

fn validate_description(raw: &str) -> Result<String> {
    let desc = raw.trim();
    if desc.chars().count() > MAX_DESC_LEN {
        return Err(Error::Invalid(format!("description is too long (max {MAX_DESC_LEN} characters)")));
    }
    Ok(desc.to_string())
}

fn validate_body(raw: &str) -> Result<String> {
    let body = raw.trim();
    if body.is_empty() {
        return Err(Error::Invalid("prompt body is required".into()));
    }
    if body.chars().count() > MAX_BODY_CHARS {
        return Err(Error::Invalid(format!("prompt body is too long (max {MAX_BODY_CHARS} characters)")));
    }
    Ok(body.to_string())
}

fn normalize_tags(raw: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for tag in raw {
        let t = tag.trim();
        let t = t.char_indices().nth(MAX_TAG_CHARS).map_or(t, |(i, _)| &t[..i]);
        if !t.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
            if out.len() >= MAX_TAGS {
                break;
            }
        }
    }
    out
}

impl Engine {
    /// Lists all saved prompts, pinned first, then most recently updated.
    pub fn prompts(&self) -> Result<Vec<SavedPrompt>> {
        let mut items: Vec<SavedPrompt> = self.0.store.list_docs(DOC_KIND)?;
        items.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.updated_at.cmp(&a.updated_at)).then_with(|| a.slug.cmp(&b.slug)));
        Ok(items)
    }

    /// Creates a new saved prompt after validating fields and slug uniqueness.
    pub fn prompt_create(&self, input: SavedPromptCreate) -> Result<SavedPrompt> {
        let slug = validate_slug(&input.slug)?;
        let title = validate_title(&input.title)?;
        let description = validate_description(&input.description)?;
        let body = validate_body(&input.body)?;
        let tags = normalize_tags(input.tags);

        let existing: Vec<SavedPrompt> = self.0.store.list_docs(DOC_KIND)?;
        if existing.iter().any(|p| p.slug == slug) {
            return Err(Error::Conflict(format!("prompt slug '/{slug}' already exists")));
        }

        let prompt =
            SavedPrompt { id: new_id("prm"), slug, title, description, body, tags, pinned: input.pinned, updated_at: now_rfc3339() };
        self.0.store.put_doc(DOC_KIND, &prompt.id, &prompt)?;
        Ok(prompt)
    }

    /// Updates an existing saved prompt.
    pub fn prompt_patch(&self, id: &str, patch: SavedPromptPatch) -> Result<SavedPrompt> {
        let mut prompt: SavedPrompt =
            self.0.store.get_doc(DOC_KIND, id)?.ok_or_else(|| Error::NotFound(format!("prompt {id} not found")))?;

        if let Some(raw_slug) = patch.slug.as_deref() {
            let slug = validate_slug(raw_slug)?;
            if slug != prompt.slug {
                let existing: Vec<SavedPrompt> = self.0.store.list_docs(DOC_KIND)?;
                if existing.iter().any(|p| p.id != id && p.slug == slug) {
                    return Err(Error::Conflict(format!("prompt slug '/{slug}' already exists")));
                }
                prompt.slug = slug;
            }
        }
        if let Some(raw_title) = patch.title.as_deref() {
            prompt.title = validate_title(raw_title)?;
        }
        if let Some(raw_desc) = patch.description.as_deref() {
            prompt.description = validate_description(raw_desc)?;
        }
        if let Some(raw_body) = patch.body.as_deref() {
            prompt.body = validate_body(raw_body)?;
        }
        if let Some(tags) = patch.tags {
            prompt.tags = normalize_tags(tags);
        }
        if let Some(pinned) = patch.pinned {
            prompt.pinned = pinned;
        }
        prompt.updated_at = now_rfc3339();
        self.0.store.put_doc(DOC_KIND, &prompt.id, &prompt)?;
        Ok(prompt)
    }

    /// Deletes a saved prompt by ID.
    pub fn prompt_delete(&self, id: &str) -> Result<()> {
        let exists: Option<SavedPrompt> = self.0.store.get_doc(DOC_KIND, id)?;
        if exists.is_none() {
            return Err(Error::NotFound(format!("prompt {id} not found")));
        }
        self.0.store.delete_doc(DOC_KIND, id)?;
        Ok(())
    }
}
