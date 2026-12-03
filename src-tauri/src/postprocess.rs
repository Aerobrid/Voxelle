//! Deterministic local dictation post-processing (P0 §0.4): filler-word removal,
//! auto-capitalization, and punctuation toggles. Pure text transforms with no LLM or network.

#[derive(Debug, Clone, Copy)]
pub struct CleanupOptions {
    pub punctuation: bool,
    pub auto_capitalize: bool,
    pub remove_filler_words: bool,
}

const FILLERS: &[&str] = &[
    "uh", "uhh", "uhhh", "um", "umm", "ummm", "erm", "er", "ah", "ahh", "hmm", "hmmm",
];

/// Apply P0 deterministic cleanup rules. The caller keeps the raw transcript intact and stores
/// any modified output separately.
pub fn apply(raw: &str, opts: CleanupOptions) -> String {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return text;
    }

    if opts.remove_filler_words {
        text = strip_fillers(&text);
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

fn strip_fillers(input: &str) -> String {
    let mut out = Vec::new();
    let mut prev_ended_sentence = true;
    for token in input.split_whitespace() {
        let trimmed_start = token.trim_start_matches(['"', '\'', '(', '[']);
        let core = trimmed_start.trim_end_matches([',', '.', ';', ':', '!', '?', '"', '\'', ')', ']']);
        let lower = core.to_ascii_lowercase();
        let is_filler = !core.is_empty() && FILLERS.contains(&lower.as_str());
        if is_filler {
            if token.ends_with(['.', '!', '?']) {
                prev_ended_sentence = true;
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
    // Preserve acronyms like "API" or "NASA".
    let next_upper = rest.chars().next().is_some_and(|c| c.is_uppercase());
    if first.is_uppercase() && !next_upper {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn default_opts() -> CleanupOptions {
        CleanupOptions {
            punctuation: true,
            auto_capitalize: true,
            remove_filler_words: false,
        }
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
        };
        assert_eq!(apply("Hello world.", opts), "hello world");
        assert_eq!(apply("NASA launches.", opts), "NASA launches");
    }
}
