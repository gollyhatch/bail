use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;

/// Every whitespace-separated token must fuzzy-match. Scores accumulate so
/// callers can rank the best matches first.
pub fn fuzzy_score(matcher: &SkimMatcherV2, haystack: &str, query: &str) -> Option<i64> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.is_empty() {
        return Some(0);
    }
    let normalized_haystack = normalize(haystack);
    let mut total = 0;
    for token in tokens {
        let score = matcher.fuzzy_match(haystack, token).or_else(|| {
            let normalized = normalize(token);
            if normalized.is_empty() {
                None
            } else {
                matcher.fuzzy_match(&normalized_haystack, &normalized)
            }
        })?;
        total += score;
    }
    Some(total)
}

pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
