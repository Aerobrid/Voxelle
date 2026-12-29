//! Deterministic local dictation post-processing (P0 §0.4): filler-word removal,
//! auto-capitalization, and punctuation toggles. Pure text transforms with no LLM or network.

#[derive(Debug, Clone, Copy)]
pub struct CleanupOptions {
    pub punctuation: bool,
    pub auto_capitalize: bool,
    pub remove_filler_words: bool,
    /// The speech is English (or its language is unknown). Some fillers are real words elsewhere.
    pub english: bool,
}

const FILLERS: &[&str] = &["uh", "uhh", "uhhh", "umm", "ummm", "erm", "hmm", "hmmm"];
/// Fillers in English that are real words in other languages (German "er", "um"; Portuguese "um").
const ENGLISH_ONLY_FILLERS: &[&str] = &["um", "er", "ah", "ahh"];

/// Apply P0 deterministic cleanup rules. The caller keeps the raw transcript intact and stores
/// any modified output separately.
pub fn apply(raw: &str, opts: CleanupOptions) -> String {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return text;
    }

    if opts.remove_filler_words {
        text = strip_fillers(&text, opts.english);
    }

    if !opts.punctuation {
        text = strip_trailing_punctuation(&text);
    }

    if !opts.auto_capitalize {
        text = lowercase_leading(&text);
    } else if opts.remove_filler_words {
        // Removing a leading filler (e.g. "Um, hello" -> "hello") may expose a lowercase start.
        text = capitalize_leading(&text);
    }

    text
}

fn strip_fillers(input: &str, english: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut prev_ended_sentence = true;
    for token in input.split_whitespace() {
        let trimmed_start = token.trim_start_matches(['"', '\'', '(', '[']);
        let core = trimmed_start.trim_end_matches([',', '.', ';', ':', '!', '?', '"', '\'', ')', ']']);
        let lower = core.to_ascii_lowercase();
        let is_filler = !core.is_empty()
            && (FILLERS.contains(&lower.as_str()) || english && ENGLISH_ONLY_FILLERS.contains(&lower.as_str()));
        if is_filler {
            if let Some(end) = token.chars().rev().find(|c| matches!(c, '.' | '!' | '?')) {
                prev_ended_sentence = true;
                // "Hello, um." keeps its sentence end: "Hello."
                if let Some(last) = out.last_mut() {
                    let kept = last.trim_end_matches([',', ';', ':']).len();
                    last.truncate(kept);
                    if !last.ends_with(['.', '!', '?']) {
                        last.push(end);
                    }
                }
            }
            continue;
        }
        let mut word = token.to_string();
        if prev_ended_sentence {
            word = capitalize_leading(&word);
        }
        prev_ended_sentence = word.ends_with(['.', '!', '?']);
        out.push(word);
    }
    let joined = out.join(" ");
    // Tidy stray comma before sentence end or orphaned leading comma.
    joined
        .trim_start_matches([',', ' '])
        .replace(" ,", ",")
        .replace(" .", ".")
        .trim()
        .to_string()
}

fn strip_trailing_punctuation(input: &str) -> String {
    input
        .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'))
        .trim()
        .to_string()
}

fn lowercase_leading(input: &str) -> String {
    let mut chars = input.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest: String = chars.collect();
    // Preserve acronyms like "API" or "NASA", and the pronoun "I" ("I", "I'm", "I'll").
    let next = rest.chars().next();
    let next_upper = next.is_some_and(|c| c.is_uppercase());
    let pronoun_i = first == 'I' && !next.is_some_and(|c| c.is_alphanumeric());
    if first.is_uppercase() && !next_upper && !pronoun_i {
        let mut s = first.to_lowercase().to_string();
        s.push_str(&rest);
        s
    } else {
        input.to_string()
    }
}

fn capitalize_leading(input: &str) -> String {
    let mut chars = input.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if first.is_lowercase() {
        let mut s = first.to_uppercase().to_string();
        s.push_str(chars.as_str());
        s
    } else {
        input.to_string()
    }
}

#[derive(Debug, Clone)]
pub struct DictionaryRule {
    pub spoken: String,
    pub term: String,
}

#[derive(Debug, Clone)]
pub struct SnippetRule {
    pub trigger: String,
    pub expansion: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetMatch {
    Exact(String),
    Expanded(String),
    Unchanged(String),
}

impl SnippetMatch {
    pub fn into_text(self) -> String {
        match self {
            Self::Exact(s) | Self::Expanded(s) | Self::Unchanged(s) => s,
        }
    }
}

fn is_boundary_char(ch: Option<char>) -> bool {
    match ch {
        None => true,
        Some(c) => !c.is_alphanumeric() && c != '_',
    }
}

struct MatchRule<'a> {
    pattern_lc: String,
    replacement: &'a str,
    cap_at_sentence_start: bool,
    strip_trailing_dot: bool,
}

/// Single-pass leftmost-longest phrase replacer over `input`. Replaces each matched span once so
/// one rule's expansion can never be re-matched and corrupted by a later rule.
/// `to_ascii_lowercase()` preserves UTF-8 byte indices 1-to-1.
fn apply_rules_single_pass(input: &str, rules: &[MatchRule<'_>]) -> (String, bool) {
    if rules.is_empty() || input.is_empty() {
        return (input.to_string(), false);
    }
    let hay_lc = input.to_ascii_lowercase();
    let hay_bytes = hay_lc.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let mut changed = false;

    while cursor < input.len() {
        let mut best: Option<(&MatchRule<'_>, usize)> = None;
        let prev = input[..cursor].chars().next_back();
        if is_boundary_char(prev) {
            for rule in rules {
                let pat = rule.pattern_lc.as_bytes();
                if pat.is_empty() || cursor + pat.len() > hay_bytes.len() {
                    continue;
                }
                if !hay_bytes[cursor..].starts_with(pat) {
                    continue;
                }
                let end = cursor + pat.len();
                if !input.is_char_boundary(end) {
                    continue;
                }
                let next = input[end..].chars().next();
                if is_boundary_char(next) {
                    if best.is_none_or(|(b, _)| pat.len() > b.pattern_lc.len()) {
                        best = Some((rule, end));
                    }
                }
            }
        }
        if let Some((rule, end)) = best {
            let at_sentence_start = out.trim().is_empty()
                || out.trim_end().ends_with(['.', '!', '?', '\n']);
            if rule.cap_at_sentence_start && at_sentence_start {
                out.push_str(&capitalize_leading(rule.replacement));
            } else {
                out.push_str(rule.replacement);
            }
            if rule.strip_trailing_dot && input[end..].starts_with('.') {
                cursor = end + 1;
            } else {
                cursor = end;
            }
            changed = true;
        } else {
            let ch = input[cursor..].chars().next().unwrap();
            out.push(ch);
            cursor += ch.len_utf8();
        }
    }
    (out, changed)
}

/// Apply personal dictionary spelling corrections & spoken-to-written replacements in a single
/// pass so expansions never cascade into other rules.
pub fn apply_dictionary(input: &str, rules: &[DictionaryRule]) -> String {
    if input.trim().is_empty() || rules.is_empty() {
        return input.to_string();
    }
    let mut expanded: Vec<MatchRule<'_>> = Vec::new();
    for r in rules {
        let term = r.term.trim();
        if term.is_empty() {
            continue;
        }
        let spoken = r.spoken.trim();
        if !spoken.is_empty() {
            expanded.push(MatchRule {
                pattern_lc: spoken.to_ascii_lowercase(),
                replacement: term,
                cap_at_sentence_start: true,
                strip_trailing_dot: false,
            });
        } else {
            let lc = term.to_ascii_lowercase();
            expanded.push(MatchRule {
                pattern_lc: lc.clone(),
                replacement: term,
                cap_at_sentence_start: false,
                strip_trailing_dot: false,
            });
            if lc.contains(' ') || lc.contains('-') {
                let hyphen = lc.replace(' ', "-");
                if hyphen != lc {
                    expanded.push(MatchRule {
                        pattern_lc: hyphen,
                        replacement: term,
                        cap_at_sentence_start: false,
                        strip_trailing_dot: false,
                    });
                }
                let spaced = lc.replace('-', " ");
                if spaced != lc {
                    expanded.push(MatchRule {
                        pattern_lc: spaced,
                        replacement: term,
                        cap_at_sentence_start: false,
                        strip_trailing_dot: false,
                    });
                }
                let collapsed = lc.replace([' ', '-'], "");
                if collapsed.len() >= 6 {
                    expanded.push(MatchRule {
                        pattern_lc: collapsed,
                        replacement: term,
                        cap_at_sentence_start: false,
                        strip_trailing_dot: false,
                    });
                }
            }
        }
    }
    expanded.sort_by(|a, b| b.pattern_lc.len().cmp(&a.pattern_lc.len()));
    apply_rules_single_pass(input, &expanded).0
}

/// Normalize spacing and strip trailing utterance punctuation for exact snippet trigger matching.
fn normalize_trigger_candidate(text: &str) -> String {
    let trimmed = text
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'))
        .trim();
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase()
}

/// Expand saved voice snippets either as an exact full-utterance trigger or inline within prose
/// in a single pass (so an expansion never re-triggers another snippet).
pub fn apply_snippets(input: &str, rules: &[SnippetRule]) -> SnippetMatch {
    if input.trim().is_empty() || rules.is_empty() {
        return SnippetMatch::Unchanged(input.to_string());
    }
    let mut sorted: Vec<&SnippetRule> = rules
        .iter()
        .filter(|r| !r.trigger.trim().is_empty() && !r.expansion.trim().is_empty())
        .collect();
    sorted.sort_by(|a, b| b.trigger.trim().len().cmp(&a.trigger.trim().len()));

    let norm_whole = normalize_trigger_candidate(input);
    for r in &sorted {
        let trig_norm = normalize_trigger_candidate(&r.trigger);
        if !trig_norm.is_empty() && norm_whole == trig_norm {
            return SnippetMatch::Exact(r.expansion.trim().to_string());
        }
    }

    let match_rules: Vec<MatchRule<'_>> = sorted
        .into_iter()
        .map(|r| {
            let expansion = r.expansion.trim();
            let strip_trailing_dot = expansion.ends_with(['.', '!', '?'])
                || expansion.contains("http://")
                || expansion.contains("https://")
                || expansion.ends_with(".com")
                || expansion.contains('@');
            MatchRule {
                pattern_lc: r.trigger.trim().to_ascii_lowercase(),
                replacement: expansion,
                cap_at_sentence_start: false,
                strip_trailing_dot,
            }
        })
        .collect();

    let (text, changed) = apply_rules_single_pass(input, &match_rules);
    if changed {
        SnippetMatch::Expanded(text)
    } else {
        SnippetMatch::Unchanged(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_opts() -> CleanupOptions {
        CleanupOptions {
            punctuation: true,
            auto_capitalize: true,
            remove_filler_words: false,
            english: true,
        }
    }

    #[test]
    fn filler_removal_keeps_sentence_ends_and_respects_language() {
        let en = CleanupOptions { remove_filler_words: true, ..default_opts() };
        assert_eq!(apply("I think so, um. Next one.", en), "I think so. Next one.");
        let de = CleanupOptions { english: false, ..en };
        assert_eq!(apply("Er kommt um fünf, uh, Uhr.", de), "Er kommt um fünf, Uhr.");
    }

    #[test]
    fn pronoun_i_stays_capital_without_auto_capitalize() {
        let opts = CleanupOptions { auto_capitalize: false, ..default_opts() };
        assert_eq!(apply("I think so.", opts), "I think so.");
        assert_eq!(apply("I'm here.", opts), "I'm here.");
        assert_eq!(apply("It works.", opts), "it works.");
    }

    #[test]
    fn default_options_leave_text_intact() {
        assert_eq!(apply("Um, hello world.", default_opts()), "Um, hello world.");
    }

    #[test]
    fn removes_fillers_without_touching_real_words() {
        let opts = CleanupOptions {
            remove_filler_words: true,
            ..default_opts()
        };
        assert_eq!(apply("Um, I need an umbrella, uh, today.", opts), "I need an umbrella, today.");
        assert_eq!(apply("Uh hello. Hmm, how are you?", opts), "Hello. How are you?");
    }

    #[test]
    fn punctuation_and_auto_capitalize_toggles_work() {
        let opts = CleanupOptions {
            punctuation: false,
            auto_capitalize: false,
            remove_filler_words: false,
            english: true,
        };
        assert_eq!(apply("Hello world.", opts), "hello world");
        assert_eq!(apply("NASA launches.", opts), "NASA launches");
    }

    #[test]
    fn dictionary_fixes_spellings_and_spoken_aliases() {
        let rules = vec![
            DictionaryRule { spoken: "".into(), term: "Acme Cloud".into() },
            DictionaryRule { spoken: "".into(), term: "Raj Patel".into() },
            DictionaryRule { spoken: "btw".into(), term: "by the way".into() },
        ];
        assert_eq!(
            apply_dictionary("Btw, raj patel uses acme-cloud every day.", &rules),
            "By the way, Raj Patel uses Acme Cloud every day."
        );
        // Never corrupt substrings inside unrelated words.
        assert_eq!(
            apply_dictionary("Rajesh kept walking.", &[DictionaryRule { spoken: "".into(), term: "Raj".into() }]),
            "Rajesh kept walking."
        );
    }

    #[test]
    fn snippets_expand_exact_and_inline_without_stray_period_on_urls() {
        let rules = vec![
            SnippetRule {
                trigger: "my email address".into(),
                expansion: "user@example.com".into(),
            },
            SnippetRule {
                trigger: "my referral".into(),
                expansion: "Check this out: https://example.com/ref".into(),
            },
        ];
        assert_eq!(
            apply_snippets("My email address.", &rules),
            SnippetMatch::Exact("user@example.com".into())
        );
        assert_eq!(
            apply_snippets("Send it to my email address.", &rules),
            SnippetMatch::Expanded("Send it to user@example.com".into())
        );
        assert_eq!(
            apply_snippets("Hey, use my referral.", &rules),
            SnippetMatch::Expanded("Hey, use Check this out: https://example.com/ref".into())
        );
    }

    #[test]
    fn dictionary_and_snippets_do_not_cascade_into_other_rules() {
        let dict = vec![
            DictionaryRule { spoken: "nyc".into(), term: "New York City".into() },
            DictionaryRule { spoken: "city".into(), term: "Town".into() },
        ];
        assert_eq!(apply_dictionary("visit nyc and the city", &dict), "visit New York City and the Town");

        let snippets = vec![
            SnippetRule { trigger: "my link".into(), expansion: "https://example.com/email".into() },
            SnippetRule { trigger: "email".into(), expansion: "me@example.com".into() },
        ];
        assert_eq!(
            apply_snippets("open my link or email.", &snippets),
            SnippetMatch::Expanded("open https://example.com/email or me@example.com".into())
        );
    }
}
