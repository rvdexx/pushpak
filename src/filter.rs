use crate::model::Card;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Text,
    Source,
    Repo,
    Kind,
    State,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Term {
    scope: Scope,
    value: String,
    negated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardFilter {
    terms: Vec<Term>,
}

impl CardFilter {
    pub fn parse(text: &str) -> Self {
        let terms = text.split_whitespace().filter_map(parse_term).collect();
        CardFilter { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn matches(&self, card: &Card) -> bool {
        self.terms
            .iter()
            .all(|term| term_matches(term, card) != term.negated)
    }
}

fn parse_term(token: &str) -> Option<Term> {
    let (negated, rest) = match token.strip_prefix('-') {
        Some(rest) if !rest.is_empty() => (true, rest),
        _ => (false, token),
    };
    let (scope, value) = match rest.split_once(':') {
        Some(("src" | "source", value)) => (Scope::Source, value),
        Some(("repo", value)) => (Scope::Repo, value),
        Some(("kind", value)) => (Scope::Kind, value),
        Some(("state", value)) => (Scope::State, value),
        _ => (Scope::Text, rest),
    };
    let value = value.trim().to_lowercase();
    if value.is_empty() {
        return None;
    }
    Some(Term {
        scope,
        value,
        negated,
    })
}

fn term_matches(term: &Term, card: &Card) -> bool {
    let value = term.value.as_str();
    let has = |text: &str| text.to_lowercase().contains(value);
    match term.scope {
        Scope::Text => has(&card.title) || has(&card.id) || card.repo.as_deref().is_some_and(has),
        Scope::Source => card.source.to_lowercase().starts_with(value),
        Scope::Repo => card.repo.as_deref().is_some_and(has),
        Scope::Kind => card.kind.as_str().starts_with(value),
        Scope::State => {
            let state = card.state.as_str();
            state.starts_with(value) || state.replace('_', "").starts_with(value)
        }
    }
}

pub fn matches_both(saved: &CardFilter, quick: &CardFilter, card: &Card) -> bool {
    saved.matches(card) && quick.matches(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CardKind, CardState};

    fn card(
        title: &str,
        source: &str,
        repo: Option<&str>,
        kind: CardKind,
        state: CardState,
    ) -> Card {
        Card {
            id: format!("{source}:{}", title.to_lowercase().replace(' ', "-")),
            source: source.into(),
            title: title.into(),
            repo: repo.map(str::to_string),
            kind,
            state,
            ..Card::default()
        }
    }

    fn review() -> Card {
        card(
            "Review search retry",
            "github",
            Some("acme/web"),
            CardKind::Review,
            CardState::Inbox,
        )
    }

    fn mail() -> Card {
        card(
            "Renew the domain",
            "gmail",
            None,
            CardKind::Reply,
            CardState::NeedsYou,
        )
    }

    #[test]
    fn an_empty_filter_matches_everything() {
        let filter = CardFilter::parse("   ");
        assert!(filter.is_empty());
        assert!(filter.matches(&review()));
    }

    #[test]
    fn free_words_match_title_repo_and_id_without_case() {
        assert!(CardFilter::parse("SEARCH").matches(&review()));
        assert!(CardFilter::parse("acme").matches(&review()));
        assert!(CardFilter::parse("github:review").matches(&review()));
        assert!(!CardFilter::parse("acme").matches(&mail()));
    }

    #[test]
    fn scoped_tokens_match_their_own_field() {
        assert!(CardFilter::parse("src:git").matches(&review()));
        assert!(!CardFilter::parse("src:gmail").matches(&review()));
        assert!(CardFilter::parse("repo:web").matches(&review()));
        assert!(!CardFilter::parse("repo:web").matches(&mail()));
        assert!(CardFilter::parse("kind:review").matches(&review()));
        assert!(CardFilter::parse("state:needs").matches(&mail()));
        assert!(CardFilter::parse("state:needsyou").matches(&mail()));
        assert!(!CardFilter::parse("state:inbox").matches(&mail()));
    }

    #[test]
    fn a_dash_leaves_matches_out_and_all_tokens_must_hold() {
        assert!(!CardFilter::parse("-src:github").matches(&review()));
        assert!(CardFilter::parse("-src:github").matches(&mail()));
        assert!(CardFilter::parse("src:github retry").matches(&review()));
        assert!(!CardFilter::parse("src:github domain").matches(&review()));
        assert!(CardFilter::parse("-").matches(&review()));
    }

    #[test]
    fn saved_and_quick_filters_combine_with_and() {
        let saved = CardFilter::parse("src:github");
        assert!(matches_both(&saved, &CardFilter::parse("retry"), &review()));
        assert!(!matches_both(
            &saved,
            &CardFilter::parse("domain"),
            &review()
        ));
        assert!(!matches_both(&saved, &CardFilter::default(), &mail()));
    }
}
