//! Request and UI locale resolution shared across core, runtimes, engine, and server.

/// Supported backend locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Locale {
    #[default]
    It,
    En,
}

impl Locale {
    /// Canonical BCP 47 primary subtag used in localization tables and HTML `lang` attributes.
    pub fn as_str(self) -> &'static str {
        match self {
            Locale::It => "it",
            Locale::En => "en",
        }
    }

    /// Maps a BCP 47 language tag (e.g. `it-IT`, `en-US`, `fr`) to a supported locale:
    /// Italian tags resolve to [`Locale::It`]; any other concrete language tag resolves to [`Locale::En`].
    /// Returns `None` for empty strings or wildcards (`*`).
    pub fn parse_tag(tag: &str) -> Option<Self> {
        let primary = tag.trim().split(['-', '_']).next().unwrap_or("").trim();
        if primary.is_empty() || primary == "*" {
            return None;
        }
        if primary.eq_ignore_ascii_case("it") {
            Some(Locale::It)
        } else {
            Some(Locale::En)
        }
    }

    /// Parses an HTTP `Accept-Language` header, honoring quality weights (`q=0.0..=1.0`).
    /// Returns `None` if the header is missing, empty, or only contains wildcards/zero-weight entries.
    pub fn parse_accept_language(header: Option<&str>) -> Option<Self> {
        let raw = header?.trim();
        if raw.is_empty() {
            return None;
        }
        let mut best: Option<(f32, usize, Locale)> = None;
        for (idx, part) in raw.split(',').enumerate() {
            let mut pieces = part.split(';');
            let Some(tag) = pieces.next() else {
                continue;
            };
            let Some(locale) = Self::parse_tag(tag) else {
                continue;
            };
            let mut q = 1.0_f32;
            for param in pieces {
                let param = param.trim();
                if let Some(val) = param.strip_prefix("q=").or_else(|| param.strip_prefix("Q=")) {
                    if let Ok(parsed) = val.trim().parse::<f32>() {
                        q = parsed.clamp(0.0, 1.0);
                    }
                }
            }
            if q <= 0.0 {
                continue;
            }
            let replace = match best {
                None => true,
                Some((best_q, best_idx, _)) => q > best_q || (q == best_q && idx < best_idx),
            };
            if replace {
                best = Some((q, idx, locale));
            }
        }
        best.map(|(_, _, l)| l)
    }

    /// Resolves the effective locale for a request:
    /// 1. `Accept-Language` header when present and concrete (`it*` -> Italian, any other language -> English);
    /// 2. explicit `ui.language` configuration (`"en"` -> English, `"it"` -> Italian);
    /// 3. fallback when neither specifies a concrete locale (`Locale::It` for non-HTTP / `auto` defaults).
    pub fn resolve(accept_language: Option<&str>, ui_language: Option<&str>) -> Self {
        if let Some(l) = Self::parse_accept_language(accept_language) {
            return l;
        }
        match ui_language.map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("en") => Locale::En,
            Some(s) if s.eq_ignore_ascii_case("it") => Locale::It,
            Some(s) if !s.is_empty() && !s.eq_ignore_ascii_case("auto") => Self::parse_tag(s).unwrap_or(Locale::En),
            _ => Locale::It,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_accept_language_with_quality_and_fallback() {
        assert_eq!(Locale::parse_accept_language(Some("en-US,en;q=0.9")), Some(Locale::En));
        assert_eq!(Locale::parse_accept_language(Some("it-IT,it;q=0.9,en;q=0.8")), Some(Locale::It));
        assert_eq!(Locale::parse_accept_language(Some("it;q=0.5, en-GB;q=0.9")), Some(Locale::En));
        assert_eq!(Locale::parse_accept_language(Some("fr-FR,fr;q=0.9")), Some(Locale::En));
        assert_eq!(Locale::parse_accept_language(Some("de")), Some(Locale::En));
        assert_eq!(Locale::parse_accept_language(Some("*")), None);
        assert_eq!(Locale::parse_accept_language(Some("en;q=0")), None);
        assert_eq!(Locale::parse_accept_language(None), None);
    }

    #[test]
    fn resolves_header_then_explicit_ui_language() {
        assert_eq!(Locale::resolve(Some("en-US"), Some("auto")), Locale::En);
        assert_eq!(Locale::resolve(Some("fr-FR"), Some("auto")), Locale::En);
        assert_eq!(Locale::resolve(Some("it-IT"), Some("auto")), Locale::It);
        assert_eq!(Locale::resolve(None, Some("en")), Locale::En);
        assert_eq!(Locale::resolve(None, Some("it")), Locale::It);
        assert_eq!(Locale::resolve(None, Some("auto")), Locale::It);
        assert_eq!(Locale::resolve(Some("*"), Some("en")), Locale::En);
    }
}
