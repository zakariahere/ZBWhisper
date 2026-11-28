//! The personal dictionary: "when the model writes X, write Y instead".
//!
//! Two halves. `apply` rewrites a transcript with the rules. `learn` looks at a transcript
//! before and after the user fixed it and works out which replacements they made, so one
//! correction can become a rule.

use serde::{Deserialize, Serialize};

/// Longest phrase, in words, that a learned rule may cover on either side. Anything
/// longer is the user rewriting a sentence, not fixing a misheard word.
const MAX_PHRASE_WORDS: usize = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    /// What the model writes ("the carrier"). Matched as whole words, ignoring case.
    pub from: String,
    /// What should be written instead ("Zakaria").
    pub to: String,
    pub enabled: bool,
    /// How many times this rule has changed a transcript.
    pub hits: u64,
    /// `learned` (from a correction) or `manual`.
    pub source: String,
    pub created_at: String,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: String::new(),
            from: String::new(),
            to: String::new(),
            enabled: true,
            hits: 0,
            source: "manual".into(),
            created_at: String::new(),
        }
    }
}

/// A replacement the user made while correcting a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    pub from: String,
    pub to: String,
}

fn same_ignoring_case(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// Is position `i` the first letter of a sentence?
fn starts_sentence(text: &[char], i: usize) -> bool {
    match text[..i].iter().rev().find(|c| !c.is_whitespace()) {
        None => true,
        Some(c) => matches!(c, '.' | '!' | '?' | '…'),
    }
}

/// Rewrite `text` with every enabled rule, counting a hit on each rule that changed something.
pub fn apply(text: &str, rules: &mut [Rule]) -> String {
    // Longest phrase first, so "the carrier" is tried before a rule for "carrier".
    let mut order: Vec<usize> = (0..rules.len()).filter(|&i| rules[i].enabled && !rules[i].from.trim().is_empty()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(rules[i].from.chars().count()));

    let mut chars: Vec<char> = text.chars().collect();
    for index in order {
        let from: Vec<char> = rules[index].from.trim().chars().collect();
        let to: Vec<char> = rules[index].to.trim().chars().collect();
        let mut out: Vec<char> = Vec::with_capacity(chars.len());
        let mut changed = false;
        let mut i = 0;
        while i < chars.len() {
            let end = i + from.len();
            let whole_word = (i == 0 || !chars[i - 1].is_alphanumeric())
                && end <= chars.len()
                && (end == chars.len() || !chars[end].is_alphanumeric());
            if whole_word && chars[i..end].iter().zip(&from).all(|(a, b)| same_ignoring_case(*a, *b)) {
                let mut replacement = to.clone();
                // "Scalar is…" → "Scala is…", not "scala is…": keep a sentence's capital.
                if let Some(first) = replacement.first_mut() {
                    if first.is_lowercase() && chars[i].is_uppercase() && starts_sentence(&chars, i) {
                        *first = first.to_uppercase().next().unwrap_or(*first);
                    }
                }
                changed |= replacement[..] != chars[i..end];
                out.extend(replacement);
                i = end;
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        if changed {
            rules[index].hits += 1;
            chars = out;
        }
    }
    chars.into_iter().collect()
}

/// The spellings the dictionary insists on, for telling a language model to leave them alone.
pub fn vocabulary(rules: &[Rule]) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let word = rule.to.trim();
        if !word.is_empty() && !words.iter().any(|w| w == word) {
            words.push(word.to_string());
        }
    }
    words
}

/// A word without the punctuation stuck to it.
fn bare(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

fn ends_sentence(word: &str) -> bool {
    word.ends_with(['.', '!', '?', '…'])
}

/// Work out which replacements turn `before` into `after`.
///
/// Both texts are split into words and aligned on their longest common subsequence
/// (compared without case or punctuation). Each stretch that differs on both sides is a
/// replacement: "…it's [the carrier] and…" against "…it's [Zakaria] and…". Words that
/// only gained a capital in mid-sentence count too ("kafka" → "Kafka").
pub fn learn(before: &str, after: &str) -> Vec<Suggestion> {
    let a: Vec<&str> = before.split_whitespace().collect();
    let b: Vec<&str> = after.split_whitespace().collect();
    let key = |w: &str| bare(w).to_lowercase();
    let (ka, kb): (Vec<String>, Vec<String>) = (a.iter().map(|w| key(w)).collect(), b.iter().map(|w| key(w)).collect());

    // lcs[i][j] = length of the longest common subsequence of a[i..] and b[j..].
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if ka[i] == kb[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }

    let mut found: Vec<Suggestion> = Vec::new();
    let mut add = |from: String, to: String| {
        let suggestion = Suggestion { from, to };
        if !suggestion.from.is_empty() && !suggestion.to.is_empty() && suggestion.from != suggestion.to && !found.contains(&suggestion) {
            found.push(suggestion);
        }
    };

    let (mut i, mut j) = (0, 0);
    let (mut gap_a, mut gap_b) = (0, 0); // where the current stretch of differences began
    loop {
        let aligned = i < a.len() && j < b.len() && ka[i] == kb[j];
        if aligned || (i == a.len() && j == b.len()) {
            // A stretch of differences just ended: a[gap_a..i] became b[gap_b..j].
            let (old, new) = (&a[gap_a..i], &b[gap_b..j]);
            if !old.is_empty() && !new.is_empty() && old.len() <= MAX_PHRASE_WORDS && new.len() <= MAX_PHRASE_WORDS {
                add(bare(&old.join(" ")).to_string(), bare(&new.join(" ")).to_string());
            }
            if !aligned {
                break;
            }
            // Same word, different capitals: worth a rule unless it only opens a sentence.
            let mid_sentence = j > 0 && !ends_sentence(b[j - 1]);
            if mid_sentence && bare(a[i]) != bare(b[j]) {
                add(bare(a[i]).to_string(), bare(b[j]).to_string());
            }
            i += 1;
            j += 1;
            (gap_a, gap_b) = (i, j);
        } else if j == b.len() || (i < a.len() && lcs[i + 1][j] >= lcs[i][j + 1]) {
            i += 1;
        } else {
            j += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: &str, to: &str) -> Rule {
        Rule { from: from.into(), to: to.into(), ..Default::default() }
    }

    fn pairs(before: &str, after: &str) -> Vec<(String, String)> {
        learn(before, after).into_iter().map(|s| (s.from, s.to)).collect()
    }

    fn pair(from: &str, to: &str) -> (String, String) {
        (from.into(), to.into())
    }

    #[test]
    fn learns_the_misheard_name() {
        assert_eq!(
            pairs("Hey it's the carrier and I'm a cartoon now.", "Hey it's Zakaria and I'm a cartoon now."),
            vec![pair("the carrier", "Zakaria")]
        );
    }

    #[test]
    fn learns_several_fixes_and_leaves_punctuation_out_of_them() {
        assert_eq!(
            pairs(
                "I want to write a little scalar up, with cats effect.",
                "I want to write a little Scala app, with Cats Effect."
            ),
            vec![pair("scalar up", "Scala app"), pair("cats", "Cats"), pair("effect", "Effect")]
        );
    }

    #[test]
    fn learns_a_fix_at_the_very_end_and_in_french() {
        assert_eq!(pairs("On déploie sur cube net", "On déploie sur Kubernetes"), vec![pair("cube net", "Kubernetes")]);
    }

    #[test]
    fn ignores_edits_that_are_not_replacements() {
        // Only punctuation changed.
        assert!(pairs("Hello how are you", "Hello, how are you?").is_empty());
        // Words added or removed, nothing swapped.
        assert!(pairs("so I think we ship it", "I think we ship it today").is_empty());
        // A capital that merely opens a sentence is not a spelling.
        assert!(pairs("ok. thanks for that", "Ok. Thanks for that").is_empty());
        // A rewritten sentence is not a misheard word.
        assert!(pairs("the quick brown fox jumps over it", "a lazy old dog sleeps under them").is_empty());
        assert!(pairs("same text", "same text").is_empty());
    }

    #[test]
    fn applies_whole_words_ignoring_case() {
        let mut rules = vec![rule("the carrier", "Zakaria"), rule("carrier", "courier")];
        assert_eq!(apply("Hey it's The Carrier, and a carrier.", &mut rules), "Hey it's Zakaria, and a courier.");
        assert_eq!((rules[0].hits, rules[1].hits), (1, 1));
        // "carriers" and "miscarrier" are other words.
        assert_eq!(apply("Two carriers.", &mut rules), "Two carriers.");
        assert_eq!((rules[0].hits, rules[1].hits), (1, 1), "no change, no hit");
    }

    #[test]
    fn keeps_the_capital_that_opens_a_sentence() {
        let mut rules = vec![rule("scalar", "scala")];
        assert_eq!(apply("Scalar is fun. I like scalar. Scalar too", &mut rules), "Scala is fun. I like scala. Scala too");
    }

    #[test]
    fn skips_disabled_rules_and_counts_only_real_changes() {
        let mut rules = vec![Rule { enabled: false, ..rule("kafka", "Kafka") }, rule("scala", "Scala")];
        assert_eq!(apply("kafka and Scala", &mut rules), "kafka and Scala");
        assert_eq!(rules[1].hits, 0, "it already said Scala");
    }

    #[test]
    fn a_learned_rule_fixes_the_next_dictation() {
        let learned = learn("Send it to the carrier today", "Send it to Zakaria today");
        let mut rules: Vec<Rule> = learned.iter().map(|s| rule(&s.from, &s.to)).collect();
        assert_eq!(apply("Ask the carrier about Kafka.", &mut rules), "Ask Zakaria about Kafka.");
    }

    #[test]
    fn lists_each_spelling_once() {
        let rules = vec![rule("the carrier", "Zakaria"), rule("zachariah", "Zakaria"), Rule { enabled: false, ..rule("x", "Y") }];
        assert_eq!(vocabulary(&rules), vec!["Zakaria".to_string()]);
    }
}
