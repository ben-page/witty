//! Catalogue search: which entries match the dialog's search box, and which
//! pages drawn by hand it finds by their search terms.

use witty_config::{Category, Entry, entries};

/// Whether `e` matches `query`: a case-insensitive substring of its label,
/// hint or key. An empty query matches everything.
pub(crate) fn matches(e: &Entry, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    e.label.to_lowercase().contains(&q)
        || e.hint.is_some_and(|h| h.to_lowercase().contains(&q))
        || e.key.to_lowercase().contains(&q)
}

/// Whether `query` finds `c` by its [`Category::search_terms`]: a word of
/// it starts a term ("short" finds `shortcut`) or starts with one
/// ("Bindings" finds `binding`), case-insensitively.
pub(crate) fn matches_terms(c: Category, query: &str) -> bool {
    let q = query.to_lowercase();
    q.split_whitespace().any(|word| {
        c.search_terms()
            .iter()
            .any(|t| t.starts_with(word) || word.starts_with(t))
    })
}

/// The matching entries grouped by category, in catalogue order. A
/// category found only by its search terms comes with no entries;
/// categories with no match are left out.
pub(crate) fn search(query: &str) -> Vec<(Category, Vec<&'static Entry>)> {
    Category::ALL
        .iter()
        .filter_map(|&c| {
            let found: Vec<&'static Entry> = entries()
                .iter()
                .filter(|e| e.category == c && matches(e, query))
                .collect();
            (!found.is_empty() || matches_terms(c, query)).then_some((c, found))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_config::entry;

    fn found(query: &str, key: &str) -> bool {
        search(query)
            .iter()
            .flat_map(|(_, es)| es)
            .any(|e| e.key == key)
    }

    #[test]
    fn search_is_case_insensitive_over_label_hint_and_key() {
        assert!(found("LIGAT", "font.ligatures"));
        assert!(found("scrollback", "scrollback_lines"));
        let hint = entry("font.family").and_then(|e| e.hint).unwrap();
        assert!(found(hint, "font.family"));
        assert!(found(&hint.to_uppercase(), "font.family"));
    }

    #[test]
    fn search_groups_by_category_in_order() {
        let groups = search("");
        assert!(groups.len() >= 2);
        let order: Vec<usize> = groups
            .iter()
            .map(|(c, _)| Category::ALL.iter().position(|a| a == c).unwrap())
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        let total: usize = groups.iter().map(|(_, es)| es.len()).sum();
        assert_eq!(total, entries().len());
        assert!(search("zzz").is_empty());
    }

    #[test]
    fn a_page_is_found_by_its_terms_with_no_entries() {
        for q in [
            "shortcut",
            "Shortcuts",
            "short",
            "key",
            "KEYS",
            "binding",
            "Bindings",
            "menu bindings",
        ] {
            let found = search(q);
            let page = found.iter().find(|(c, _)| *c == Category::Shortcuts);
            assert!(page.is_some_and(|(_, es)| es.is_empty()), "{q}: {found:?}");
        }
        for q in ["", "font", "zzz", "monkey"] {
            assert!(
                !search(q).iter().any(|(c, _)| *c == Category::Shortcuts),
                "{q}"
            );
        }
    }

    #[test]
    fn the_list_and_template_rows_are_found() {
        assert!(found("fallback", "font.fallbacks"));
        assert!(found("shell", "shell"));
        assert!(found("editor", "links.editor"));
        assert!(found("open files", "links.editor"));
    }
}
