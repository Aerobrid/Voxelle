//! P3 — Personal vocabulary and speech coach (docs/priorities/p3-vocabulary-coach.md).
//! Runs separately from the dictation path (zero added latency). Analyzes only transcripts the
//! user chose to retain. Uses plain code for counts/stats and combines built-in lexical
//! entries and an optional local model for usage examples.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};

use crate::asr::CancelToken;
use crate::llm::LlmProvider;
use crate::storage::db::VocabWord;
use crate::storage::{HistoryEntry, Store};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CountItem {
    pub term: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechCoachReport {
    pub transcripts_analyzed: usize,
    pub total_words: usize,
    pub unique_words: usize,
    pub type_token_ratio: f32,
    pub diversity_formula: &'static str,
    pub sentence_count: usize,
    pub avg_sentence_words: f32,
    pub min_sentence_words: usize,
    pub max_sentence_words: usize,
    pub top_words: Vec<CountItem>,
    pub fillers: Vec<CountItem>,
    pub vague_words: Vec<CountItem>,
    pub repeated_phrases: Vec<CountItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LexiconEntry {
    pub word: String,
    #[serde(default)]
    pub pos: String,
    #[serde(default)]
    pub definition: String,
    #[serde(default)]
    pub register: String,
    #[serde(default)]
    pub replaces: Vec<String>,
    #[serde(default)]
    pub contexts: Vec<String>,
    #[serde(default)]
    pub example: String,
    #[serde(default)]
    pub differences: String,
    #[serde(skip)]
    pub rarity: u8,
    #[serde(skip)]
    pub uncommon: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryFile {
    pub file_name: String,
    pub entry_count: usize,
    pub error: Option<String>,
}

const STOP_WORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "in", "on", "at", "to", "for", "of", "with", "by", "is",
    "are", "was", "were", "be", "been", "being", "have", "has", "had", "do", "does", "did", "this",
    "that", "these", "those", "it", "its", "i", "you", "he", "she", "we", "they", "my", "your",
    "our", "their", "me", "him", "her", "us", "them", "as", "if", "so", "not", "no", "from", "up",
    "out", "about", "into", "over", "after", "just", "will", "would", "can", "could", "should",
    "there", "here", "what", "when", "where", "which", "who", "how", "all", "one",
];

// Generic adverbs, auxiliaries, conjunctions, and definition glue that often appear in WordNet
// glosses ("baked again until it is...") and must never count as topical cues on their own.
const TOPIC_NOISE_WORDS: &[&str] = &[
    "again", "until", "only", "mean", "means", "true", "false", "also", "still", "even", "then",
    "than", "such", "more", "most", "much", "many", "some", "each", "every", "other", "another",
    "same", "different", "while", "since", "before", "between", "under", "above", "below",
    "within", "without", "through", "because", "though", "although", "might", "must", "shall",
    "never", "always", "often", "sometimes", "usually", "almost", "quite", "rather", "used",
    "using", "made", "making", "become", "becomes", "became", "becoming", "someone", "something",
    "anything", "nothing", "everything", "person", "people", "place", "time", "kind", "sort",
    "type", "form", "part", "half", "whole", "initial", "later", "earlier", "first", "last",
    "next", "away", "back", "down", "goes", "went", "going", "come", "comes", "came", "taken",
    "given", "kept", "either", "neither", "both", "however", "therefore", "whether",
];

const VAGUE_WORDS: &[&str] = &[
    "very",
    "really",
    "super",
    "pretty",
    "quite",
    "good",
    "bad",
    "nice",
    "great",
    "awesome",
    "terrible",
    "cool",
    "weird",
    "crazy",
    "wild",
    "thing",
    "things",
    "stuff",
    "big",
    "small",
    "tiny",
    "huge",
    "fast",
    "slow",
    "long",
    "short",
    "hard",
    "easy",
    "important",
    "interesting",
    "help",
    "make",
    "get",
    "give",
    "take",
    "put",
    "use",
    "try",
    "say",
    "tell",
    "talk",
    "think",
    "know",
    "feel",
    "seem",
    "look",
    "show",
    "fix",
    "change",
    "work",
    "need",
    "want",
    "problem",
    "issue",
    "idea",
    "way",
    "part",
    "lot",
    "lots",
    "many",
];

const FILLER_TERMS: &[&str] = &[
    "um",
    "uh",
    "erm",
    "hmm",
    "like",
    "basically",
    "actually",
    "literally",
];

fn stop_words() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| STOP_WORDS.iter().copied().collect())
}

fn topic_noise_words() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| TOPIC_NOISE_WORDS.iter().copied().collect())
}

fn vague_words() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| VAGUE_WORDS.iter().copied().collect())
}

fn filler_terms() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| FILLER_TERMS.iter().copied().collect())
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphabetic() && c != '\'')
        .map(|w| w.trim_matches('\'').to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

fn split_sentences(text: &str) -> impl Iterator<Item = &str> {
    text.split(['.', '!', '?', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Pure deterministic speech profile & habits report from retained transcripts.
pub fn analyze_history(entries: &[HistoryEntry]) -> SpeechCoachReport {
    let stops = stop_words();
    let fillers = filler_terms();
    let vagues = vague_words();

    let mut total_words = 0usize;
    // Count every token once here, then derive top_words / fillers / vague_words without cloning
    // each word string into four separate hash tables.
    let mut all_counts: HashMap<String, usize> = HashMap::new();
    let mut bigram_counts: HashMap<String, usize> = HashMap::new();
    let mut sentence_lengths: Vec<usize> = Vec::new();

    for entry in entries {
        // Always analyze the user's actual spoken words, never AI rewrites or translated edits.
        for sent in split_sentences(&entry.raw_transcript) {
            let tokens = tokenize(sent);
            if tokens.is_empty() {
                continue;
            }
            sentence_lengths.push(tokens.len());
            total_words += tokens.len();
            for pair in tokens.windows(2) {
                if !stops.contains(pair[0].as_str()) || !stops.contains(pair[1].as_str()) {
                    let mut phrase = String::with_capacity(pair[0].len() + 1 + pair[1].len());
                    phrase.push_str(&pair[0]);
                    phrase.push(' ');
                    phrase.push_str(&pair[1]);
                    *bigram_counts.entry(phrase).or_default() += 1;
                }
            }
            for w in tokens {
                if let Some(c) = all_counts.get_mut(&w) {
                    *c += 1;
                } else {
                    all_counts.insert(w, 1);
                }
            }
        }
    }

    let sort_top = |mut items: Vec<CountItem>, min_count: usize, limit: usize| -> Vec<CountItem> {
        items.retain(|i| i.count >= min_count);
        items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.term.cmp(&b.term)));
        items.truncate(limit);
        items
    };

    let unique_words = all_counts.len();
    let mut top_words = Vec::new();
    let mut filler_counts = Vec::new();
    let mut vague_counts = Vec::new();
    for (term, count) in all_counts {
        let key = term.as_str();
        let is_filler = fillers.contains(key);
        let is_vague = vagues.contains(key);
        let is_top = term.len() > 2 && !stops.contains(key) && !is_filler;
        if is_filler {
            if is_vague {
                vague_counts.push(CountItem { term: term.clone(), count });
            }
            filler_counts.push(CountItem { term, count });
        } else if is_vague {
            if is_top {
                top_words.push(CountItem { term: term.clone(), count });
            }
            vague_counts.push(CountItem { term, count });
        } else if is_top {
            top_words.push(CountItem { term, count });
        }
    }
    let ttr = if total_words > 0 {
        unique_words as f32 / total_words as f32
    } else {
        0.0
    };
    let sentence_count = sentence_lengths.len();
    let avg_sentence_words = if sentence_count > 0 {
        sentence_lengths.iter().sum::<usize>() as f32 / sentence_count as f32
    } else {
        0.0
    };
    let min_sentence_words = sentence_lengths.iter().copied().min().unwrap_or(0);
    let max_sentence_words = sentence_lengths.iter().copied().max().unwrap_or(0);
    let repeated_phrases = bigram_counts
        .into_iter()
        .map(|(term, count)| CountItem { term, count })
        .collect();

    SpeechCoachReport {
        transcripts_analyzed: entries.len(),
        total_words,
        unique_words,
        type_token_ratio: (ttr * 1000.0).round() / 1000.0,
        diversity_formula:
            "unique words ÷ total words (Type-Token Ratio across retained transcripts)",
        sentence_count,
        avg_sentence_words: (avg_sentence_words * 10.0).round() / 10.0,
        min_sentence_words,
        max_sentence_words,
        top_words: sort_top(top_words, 1, 10),
        fillers: sort_top(filler_counts, 1, 10),
        vague_words: sort_top(vague_counts, 1, 10),
        repeated_phrases: sort_top(repeated_phrases, 2, 10),
    }
}

static BUILTIN_LEXICON_GZ: &[u8] = include_bytes!("builtin_lexicon.tsv.gz");
/// Held weakly so the ~25–40 MB parsed thesaurus is freed immediately after discovery finishes
/// instead of staying pinned in RAM while Voxelle sits idle in the tray.
static EMBEDDED_DATA: Mutex<Weak<EmbeddedData>> = Mutex::new(Weak::new());
static BUILTIN_ENTRY_COUNT: OnceLock<usize> = OnceLock::new();

pub struct EmbeddedData {
    pub entries: Vec<LexiconEntry>,
    word_index: HashMap<String, usize>,
    trigger_index: HashMap<String, Vec<usize>>,
    phrase_lengths: Vec<usize>,

    topic_index: HashMap<String, Vec<usize>>,
}

/// Built-in offline English thesaurus (~22,000 WordNet 3.0 entries with register & rarity
/// scores) embedded directly into the app so Word Coach works immediately with zero setup.
pub struct Lexicon {
    data: Arc<EmbeddedData>,
    pub files: Vec<DictionaryFile>,
}

fn format_definition(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    let mut chars = s.chars();
    let mut out = match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

fn load_embedded_data() -> Arc<EmbeddedData> {
    let mut slot = EMBEDDED_DATA.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = slot.upgrade() {
        return existing;
    }
    let data = build_embedded_data();
    let _ = BUILTIN_ENTRY_COUNT.set(data.entries.len());
    *slot = Arc::downgrade(&data);
    data
}

fn build_embedded_data() -> Arc<EmbeddedData> {
    let uncommon: HashSet<&str> = include_str!("uncommon-en.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    let mut entries: Vec<LexiconEntry> = Vec::with_capacity(22_100);
    let mut word_index: HashMap<String, usize> = HashMap::with_capacity(23_000);

    let mut decoder = GzDecoder::new(BUILTIN_LEXICON_GZ);
    let mut tsv = String::new();
    if decoder.read_to_string(&mut tsv).is_ok() {
        for line in tsv.lines() {
            if line.is_empty() {
                continue;
            }
            let mut cols = line.split('\t');
            let Some(word) = cols.next().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let key = word.to_ascii_lowercase();
            if word_index.contains_key(&key) {
                continue;
            }
            let pos = cols.next().unwrap_or("").trim().to_string();
            let register = cols.next().unwrap_or("everyday").trim().to_string();
            let rarity: u8 = cols.next().unwrap_or("40").trim().parse().unwrap_or(40);
            let replaces: Vec<String> = cols
                .next()
                .unwrap_or("")
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            let contexts: Vec<String> = cols
                .next()
                .unwrap_or("")
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            let definition = format_definition(cols.next().unwrap_or(""));
            let example = cols.next().unwrap_or("").trim().to_string();
            let differences = cols.next().unwrap_or("").trim().to_string();
            if definition.is_empty() || replaces.is_empty() {
                continue;
            }
            let idx = entries.len();
            word_index.insert(key, idx);
            entries.push(LexiconEntry {
                word: word.to_string(),
                pos,
                definition,
                register,
                replaces,
                contexts,
                example,
                differences,
                rarity,
                uncommon: uncommon.contains(word),
            });
        }
    }

    let mut trigger_index: HashMap<String, Vec<usize>> = HashMap::with_capacity(24_000);

    let stops = stop_words();
    let vagues = vague_words();
    let noise = topic_noise_words();
    let mut topic_index = HashMap::<String, Vec<usize>>::new();
    for (idx, e) in entries.iter().enumerate() {
        for cue in &e.contexts {
            if cue.len() > 3
                && !stops.contains(cue.as_str())
                && !vagues.contains(cue.as_str())
                && !noise.contains(cue.as_str())
            {
                topic_index.entry(cue.clone()).or_default().push(idx);
            }
        }
        for rep in &e.replaces {
            trigger_index.entry(rep.clone()).or_default().push(idx);
        }
    }

    let mut phrase_lengths: Vec<_> = trigger_index
        .keys()
        .map(|key| key.split_whitespace().count())
        .filter(|&n| n > 1)
        .collect();
    phrase_lengths.sort_unstable();
    phrase_lengths.dedup();
    Arc::new(EmbeddedData {
        phrase_lengths,
        topic_index,
        entries,
        word_index,
        trigger_index,
    })
}

impl Lexicon {
    pub fn builtin_dictionaries() -> Vec<DictionaryFile> {
        let entry_count = match BUILTIN_ENTRY_COUNT.get().copied() {
            Some(n) => n,
            None => load_embedded_data().entries.len(),
        };
        vec![DictionaryFile {
            file_name: "Built-in English Thesaurus (WordNet 3.0)".into(),
            entry_count,
            error: None,
        }]
    }

    pub fn load(_dict_dir: Option<&Path>) -> Self {
        let data = load_embedded_data();
        let files = vec![DictionaryFile {
            file_name: "Built-in English Thesaurus (WordNet 3.0)".into(),
            entry_count: data.entries.len(),
            error: None,
        }];
        Self { data, files }
    }

    pub fn entry_count(&self) -> usize {
        self.data.entries.len()
    }

    pub fn contains_word(&self, word: &str) -> bool {
        self.data
            .word_index
            .contains_key(&word.to_ascii_lowercase())
    }

    pub fn find(&self, word: &str) -> Option<&LexiconEntry> {
        let idx = *self.data.word_index.get(&word.to_ascii_lowercase())?;
        self.data.entries.get(idx)
    }
}

#[derive(Debug, Clone)]
struct Candidate<'a> {
    clip: usize,
    lex: &'a LexiconEntry,
    sentence: &'a str,
    trigger: String,
    score: i32,
}

fn rank_candidates(mut candidates: Vec<Candidate>, target: &str, now: &str) -> Vec<VocabWord> {
    let shuffle = RandomState::new();
    for c in &mut candidates {
        let rarity = i32::from(c.lex.rarity);
        if target == "advanced" {
            c.score += rarity / 2;
        } else {
            c.score += i32::from(c.lex.register == target) * 30;
            if target == "everyday" {
                c.score += (100 - rarity) / 6;
            }
        }
    }
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| {
                shuffle
                    .hash_one(&a.lex.word)
                    .cmp(&shuffle.hash_one(&b.lex.word))
            })
            .then_with(|| a.sentence.cmp(b.sentence))
    });
    let mut picked = Vec::with_capacity(10);
    let mut words = HashSet::new();
    let mut clips = HashSet::new();
    let mut phrases = HashMap::<&str, usize>::new();
    for first_per_clip in [true, false] {
        for c in &candidates {
            let phrase = c.sentence;
            if words.contains(&c.lex.word)
                || phrases.get(phrase).copied().unwrap_or(0) >= 2
                || (first_per_clip && clips.contains(&c.clip))
            {
                continue;
            }
            let lex = c.lex;
            picked.push(dictionary_card(
                lex,
                phrase,
                format!("Related to “{}” in this passage.", c.trigger),
                now,
            ));
            words.insert(&c.lex.word);
            clips.insert(c.clip);
            *phrases.entry(phrase).or_default() += 1;
            if picked.len() == 3 {
                return picked;
            }
        }
    }
    picked
}

fn dictionary_card(lex: &LexiconEntry, source: &str, reason: String, now: &str) -> VocabWord {
    VocabWord {
        word: lex.word.clone(),
        lemma: lex.word.clone(),
        pos: lex.pos.clone(),
        definition: lex.definition.clone(),
        register: lex.register.clone(),
        example: if usable_example(lex) {
            lex.example.clone()
        } else {
            String::new()
        },
        ai_example: false,
        original_phrase: source.into(),
        reason,
        differences: lex.differences.clone(),
        status: "suggested".into(),
        practice_count: 0,
        updated_at: now.into(),
    }
}

const BATCH_SIZE: usize = 6;

fn fits_register(entry: &LexiconEntry, target: &str) -> bool {
    match target {
        "any" => true,
        "advanced" => entry.uncommon,
        register => entry.register == register,
    }
}

fn add_practice_words(
    words: &mut Vec<VocabWord>,
    lexicon: &Lexicon,
    target: &str,
    blocked: &HashSet<String>,
    seen: &HashMap<String, i64>,
    now: &str,
) {
    let shuffle = RandomState::new();
    let mut pool: Vec<_> = lexicon
        .data
        .entries
        .iter()
        .filter(|entry| {
            fits_register(entry, target)
                && !blocked.contains(&entry.word)
                && !words.iter().any(|w| w.word == entry.word)
        })
        .map(|entry| {
            (
                seen.get(&entry.word).copied().unwrap_or(0),
                shuffle.hash_one(&entry.word),
                entry,
            )
        })
        .collect();
    pool.sort_unstable_by_key(|&(batch, draw, _)| (batch, draw));
    for (_, _, entry) in pool
        .into_iter()
        .take(BATCH_SIZE.saturating_sub(words.len()))
    {
        words.push(dictionary_card(
            entry,
            "",
            "A standalone word to practice.".into(),
            now,
        ));
    }
}

fn token_stems(tok: &str) -> Vec<String> {
    let mut out = vec![tok.to_string()];
    let len = tok.len();
    if len <= 3 {
        return out;
    }
    if let Some(stem) = tok.strip_suffix("ies") {
        if stem.len() >= 2 {
            out.push(format!("{stem}y"));
        }
    } else if let Some(stem) = tok.strip_suffix("ied") {
        if stem.len() >= 2 {
            out.push(format!("{stem}y"));
        }
    } else if let Some(stem) = tok.strip_suffix("es") {
        if stem.len() >= 3 {
            out.push(stem.to_string());
        }
    }
    if let Some(stem) = tok.strip_suffix('s') {
        if !tok.ends_with("ss") && stem.len() >= 3 {
            out.push(stem.to_string());
        }
    }
    if let Some(stem) = tok.strip_suffix("ing") {
        if stem.len() >= 3 {
            out.push(stem.to_string());
            out.push(format!("{stem}e"));
        }
    } else if let Some(stem) = tok.strip_suffix("ed") {
        if stem.len() >= 3 {
            out.push(stem.to_string());
            out.push(format!("{stem}e"));
        }
    }
    out
}

fn usable_example(entry: &LexiconEntry) -> bool {
    let tokens = tokenize(&entry.example);
    tokens.len() >= 4 && tokens.iter().any(|t| token_stems(t).contains(&entry.word))
}

// Only examples may come from the model. Each belongs to a specific dictionary sense.
fn add_model_examples(words: &mut [VocabWord], provider: &dyn LlmProvider, cancel: &CancelToken) {
    if words.is_empty() || cancel.is_cancelled() {
        return;
    }
    let cards: Vec<_> = words.iter().map(|w| serde_json::json!({
        "word": w.word, "meaning": w.definition, "partOfSpeech": w.pos, "register": w.register
    })).collect();
    let system = "For each dictionary card write one natural, standalone English sentence that uses the exact word in the supplied sense and part of speech. Give a concrete situation. Do not define the word. Reply only with a JSON array of objects with keys word and example.";
    let Ok(reply) = provider.complete(system, &serde_json::Value::Array(cards).to_string(), cancel)
    else {
        return;
    };
    let Ok(items) =
        serde_json::from_str::<Vec<serde_json::Value>>(extract_json_array(&reply).unwrap_or(""))
    else {
        return;
    };
    for item in items {
        let (Some(head), Some(raw)) = (item["word"].as_str(), item["example"].as_str()) else {
            continue;
        };
        let sentence = raw.trim();
        if sentence.len() > 320
            || sentence.contains(['\n', '<', '>'])
            || !sentence.ends_with(['.', '!', '?'])
        {
            continue;
        }
        let Some(card) = words
            .iter_mut()
            .find(|w| w.word.eq_ignore_ascii_case(head) && !w.ai_example)
        else {
            continue;
        };
        let tokens = tokenize(sentence);
        let head_tokens = tokenize(&card.word);
        if !head_tokens.is_empty()
            && (5..=45).contains(&tokens.len())
            && tokens
                .windows(head_tokens.len())
                .any(|part| part == head_tokens)
            && sentence != card.example
            && sentence != card.definition
        {
            card.example = sentence.into();
            card.ai_example = true;
        }
    }
}

pub fn discover_words(
    store: &Store,
    lexicon: &Lexicon,
    target_register: &str,
    provider: Option<&dyn LlmProvider>,
    cancel: &CancelToken,
) -> Result<Vec<VocabWord>, String> {
    let reset = store
        .get_meta("vocab_reset_at")
        .map_err(|e| e.to_string())?;
    let entries = store
        .recent_history_for_vocab(500)
        .map_err(|e| e.to_string())?;
    let stored = store.list_vocab_words(None).map_err(|e| e.to_string())?;
    let mut blocked = HashSet::new();
    let seen = store.vocab_seen().map_err(|e| e.to_string())?;
    for w in stored {
        if w.status != "suggested" {
            blocked.insert(w.word.to_ascii_lowercase());
        }
    }
    let mut clips = Vec::new();
    for entry in &entries {
        for t in tokenize(&entry.raw_transcript) {
            blocked.extend(token_stems(&t));
        }
        clips.push(
            entry
                .raw_transcript
                .split(['.', '!', '?', '\n'])
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        );
    }

    let mut candidates = Vec::new();
    let now = chrono::Utc::now().to_rfc3339();
    // Visit one sentence per clip per round. Give each eligible clip a first turn.
    let mut remaining = 600usize;
    while remaining > 0 {
        let before = remaining;
        for (clip, sentences) in clips.iter_mut().enumerate() {
            let Some(sentence) = sentences.next() else {
                continue;
            };
            let tokens = tokenize(sentence);
            let stops = stop_words();
            let noise = topic_noise_words();
            let stems: HashSet<_> = tokens
                .iter()
                .filter(|t| !stops.contains(t.as_str()))
                .flat_map(|t| token_stems(t))
                .collect();
            let mut triggers: Vec<_> = stems.iter().map(String::as_str).collect();
            let phrases: Vec<_> = lexicon
                .data
                .phrase_lengths
                .iter()
                .flat_map(|&n| tokens.windows(n).map(|w| w.join(" ")))
                .collect();
            triggers.extend(phrases.iter().map(String::as_str));
            triggers.sort_unstable();
            let mut matches = HashMap::new();
            // Two distinct dictionary context terms can establish a topic even when
            // the speaker did not use a listed synonym. Count each spoken term once.
            let mut cues_by_entry = HashMap::<usize, &str>::new();
            for cue in tokens.iter().collect::<std::collections::BTreeSet<_>>() {
                if let Some(indices) = lexicon.data.topic_index.get(cue) {
                    for &idx in indices {
                        if blocked.contains(&lexicon.data.entries[idx].word) {
                            continue;
                        }
                        if let Some(first) = cues_by_entry.insert(idx, cue) {
                            if first != cue {
                                matches.entry(idx).or_insert((24, first));
                            }
                        }
                    }
                }
            }
            for trigger in triggers {
                let Some(indices) = lexicon.data.trigger_index.get(trigger) else {
                    continue;
                };
                for &idx in indices {
                    let lex = &lexicon.data.entries[idx];
                    if blocked.contains(&lex.word) {
                        continue;
                    }

                    let cues = lex
                        .contexts
                        .iter()
                        .filter(|c| {
                            c.as_str() != trigger
                                && !stops.contains(c.as_str())
                                && !noise.contains(c.as_str())
                                && stems.contains(*c)
                        })
                        .count();
                    if cues == 0 {
                        continue;
                    }
                    let score = 40 + 12 * cues.min(3) as i32;
                    let best = matches.entry(idx).or_insert((score, trigger));
                    if score > best.0 {
                        *best = (score, trigger);
                    }
                }
            }
            for (idx, (score, trigger)) in matches {
                let lex = &lexicon.data.entries[idx];
                if seen.contains_key(&lex.word) || (target_register == "advanced" && !lex.uncommon)
                {
                    continue;
                }
                candidates.push(Candidate {
                    clip,
                    sentence,
                    lex,
                    trigger: trigger.into(),
                    score,
                });
            }
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
        if remaining == before {
            break;
        }
    }

    let mut ranked = rank_candidates(candidates, target_register, &now);
    add_practice_words(&mut ranked, lexicon, target_register, &blocked, &seen, &now);
    if let Some(llm) = provider {
        add_model_examples(&mut ranked, llm, cancel);
    }
    if cancel.is_cancelled() {
        return Err("Word discovery cancelled.".into());
    }
    store
        .replace_vocab_suggestions(ranked, reset.as_deref())
        .map_err(|e| e.to_string())
}

fn extract_json_array(s: &str) -> Option<&str> {
    let start = s.find('[')?;
    let end = s.rfind(']')?;
    s.get(start..=end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, text: &str) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            created_at: "2026-12-02T10:00:00Z".into(),
            raw_transcript: text.into(),
            edited_text: None,
            duration_ms: 2000,
            language: Some("en".into()),
        }
    }

    #[test]
    fn analyzes_fillers_vague_words_and_diversity() {
        let mut e1 = entry("1", "Um this is a very good thing. This is a good thing.");
        e1.edited_text = Some("This is an exceptional solution.".into());
        let entries = vec![e1, entry("2", "Uh, the latency was really bad.")];
        let rep = analyze_history(&entries);
        assert_eq!(rep.transcripts_analyzed, 2);
        assert!(rep.fillers.iter().any(|f| f.term == "um" && f.count == 1));
        assert!(rep
            .vague_words
            .iter()
            .any(|v| v.term == "good" && v.count == 2));
        assert!(rep
            .repeated_phrases
            .iter()
            .any(|p| p.term == "good thing" && p.count == 2));
        assert!(rep.type_token_ratio > 0.0 && rep.type_token_ratio <= 1.0);
    }

    #[test]
    fn profile_deletion_wipes_vocab_table() {
        let store = Store::open_in_memory().unwrap();
        store
            .insert_history(&entry("h1", "This is a good thing and a big problem."))
            .unwrap();
        let lex = Lexicon::load(None);
        let found =
            discover_words(&store, &lex, "everyday", None, &CancelToken::default()).unwrap();
        assert!(!found.is_empty());
        assert!(!store.list_vocab_words(None).unwrap().is_empty());
        store.delete_vocab_profile().unwrap();
        assert!(store.list_vocab_words(None).unwrap().is_empty());
        // Speech report resets to 0 while History itself remains intact.
        assert_eq!(
            analyze_history(&store.list_history_for_vocab().unwrap()).transcripts_analyzed,
            0
        );
        assert_eq!(store.list_history().unwrap().len(), 1);
    }

    #[test]
    fn embedded_dictionary_loads_thousands_of_real_words_with_definitions() {
        let lex = Lexicon::load(None);
        assert!(lex.entry_count() > 20_000);
        assert!(lex.contains_word("abate"));
        assert!(lex.contains_word("placid"));
        assert!(lex.contains_word("candor"));
        let abate = lex.find("abate").unwrap();
        assert!(!abate.definition.is_empty());
        assert!(abate.definition.ends_with('.'));
        assert!(abate.definition.chars().next().unwrap().is_uppercase());
        assert!(!lex.find("placid").unwrap().example.is_empty());
        assert_eq!(lex.files.len(), 1);
        assert!(lex.files[0].error.is_none());
        assert!(lex.files[0].entry_count > 20_000);
    }

    #[test]
    fn register_and_rarity_steer_suggestions_across_tones() {
        let discover = |register: &str| {
            let store = Store::open_in_memory().unwrap();
            discover_words(
                &store,
                &Lexicon::load(None),
                register,
                None,
                &CancelToken::default(),
            )
            .unwrap()
        };
        for register in ["everyday", "literary"] {
            assert!(discover(register).iter().all(|w| w.register == register));
        }
        let lex = Lexicon::load(None);
        assert!(discover("advanced")
            .iter()
            .all(|w| lex.find(&w.word).unwrap().uncommon));
    }

    #[test]
    fn model_can_add_examples_but_cannot_replace_a_word_or_supply_an_unrelated_example() {
        struct Partial;
        impl LlmProvider for Partial {
            fn is_local(&self) -> bool {
                true
            }
            fn complete(
                &self,
                _: &str,
                _: &str,
                _: &CancelToken,
            ) -> Result<String, crate::llm::LlmError> {
                Ok(r#"[{"word":"placid","example":"We crossed the placid lake just before noon."},{"word":"abate","example":"We ate a rather good dinner."},{"word":"invented","example":"An invented entry."}]"#.into())
            }
        }
        let lex = Lexicon::load(None);
        let mut cards: Vec<_> = ["placid", "abate"]
            .iter()
            .map(|w| dictionary_card(lex.find(w).unwrap(), "", String::new(), ""))
            .collect();
        let original = cards.clone();
        add_model_examples(&mut cards, &Partial, &CancelToken::default());
        assert!(cards[0].ai_example);
        assert_eq!(cards[0].word, original[0].word);
        assert_eq!(cards[1], original[1]);
    }

    #[test]
    fn polysemous_speech_keeps_examples_grounded_even_with_invalid_model_output() {
        struct Faulty;
        impl LlmProvider for Faulty {
            fn is_local(&self) -> bool {
                true
            }
            fn complete(
                &self,
                _: &str,
                _: &str,
                _: &CancelToken,
            ) -> Result<String, crate::llm::LlmError> {
                Ok(r#"[{"word":"tarry","example":"I tarryd too flustered"}]"#.into())
            }
        }
        let store = Store::open_in_memory().unwrap();
        store
            .insert_history(&entry(
                "1",
                "Hello, hello, this is Raj Patel, and if you can, that would be pretty cool",
            ))
            .unwrap();
        store.insert_history(&entry("2", "It's like he was already listening to me, but I was too flustered to, you know, leave it be")).unwrap();
        let lex = Lexicon::load(None);
        for model in [None, Some(&Faulty as &dyn LlmProvider)] {
            let batch =
                discover_words(&store, &lex, "literary", model, &CancelToken::default()).unwrap();
            assert!(batch.len() >= 3);
            for w in &batch {
                assert!(
                    w.original_phrase.is_empty()
                        || !["aplomb", "reasonably", "chill", "heed", "tarry"]
                            .contains(&w.word.as_str())
                );
                assert!(!w.ai_example);
                if !w.example.is_empty() {
                    assert_eq!(w.example, lex.find(&w.word).unwrap().example);
                }
            }
            assert_eq!(store.list_vocab_words(Some("suggested")).unwrap(), batch);
        }
        let saved = store.list_vocab_words(Some("suggested")).unwrap()[0]
            .word
            .clone();
        assert!(store.set_vocab_status(&saved, "saved", false).unwrap());
        let next = discover_words(&store, &lex, "everyday", None, &CancelToken::default()).unwrap();
        assert!(next.iter().all(|w| w.word != saved));
        assert_eq!(
            store.get_vocab_word(&saved).unwrap().unwrap().status,
            "saved"
        );
    }

    #[test]
    fn malformed_brackets_do_not_panic() {
        assert_eq!(extract_json_array("] some text ["), None);
    }

    #[test]
    fn short_dictation_finds_dictionary_context_and_labels_independent_practice() {
        let store = Store::open_in_memory().unwrap();
        store
            .insert_history(&entry("1", "The engine has a weak battery."))
            .unwrap();
        let batch = discover_words(
            &store,
            &Lexicon::load(None),
            "everyday",
            None,
            &CancelToken::default(),
        )
        .unwrap();
        let word = batch.iter().find(|w| w.word == "jumpstart").unwrap();
        assert!(word.original_phrase.contains("battery"));
        assert!(["battery", "engine", "weak"]
            .iter()
            .any(|cue| word.reason.contains(cue)));
        assert!(batch.len() >= 3);
        assert!(batch
            .iter()
            .filter(|w| w.original_phrase.is_empty())
            .all(|w| w.reason.contains("standalone")));
    }

    #[test]
    fn practice_rotates_for_sparse_history_and_honors_word_status_and_tone() {
        let store = Store::open_in_memory().unwrap();
        let lex = Lexicon::load(None);
        let run =
            || discover_words(&store, &lex, "technical", None, &CancelToken::default()).unwrap();
        let first = run();
        assert_eq!(first.len(), BATCH_SIZE);
        assert!(first
            .iter()
            .all(|w| w.original_phrase.is_empty() && w.register == "technical"));
        store
            .set_vocab_status(&first[0].word, "dismissed", false)
            .unwrap();
        store.insert_history(&entry("1", "Hi.")).unwrap();
        let second = run();
        assert_eq!(second.len(), BATCH_SIZE);
        assert!(second
            .iter()
            .all(|w| w.original_phrase.is_empty() && first.iter().all(|old| old.word != w.word)));
        assert_eq!(store.list_vocab_words(Some("suggested")).unwrap(), second);
    }

    #[test]
    fn discovery_remembers_twenty_batches_across_reopen() {
        let lex = Lexicon::load(None);
        let path =
            std::env::temp_dir().join(format!("voxelle-discovery-{}.sqlite", std::process::id()));
        let mut encountered = HashSet::new();
        for _ in 0..20 {
            let store = Store::open(&path).unwrap();
            let batch =
                discover_words(&store, &lex, "advanced", None, &CancelToken::default()).unwrap();
            assert_eq!(batch.len(), BATCH_SIZE);
            for card in batch {
                assert!(lex.find(&card.word).unwrap().uncommon);
                assert!(encountered.insert(card.word));
            }
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.vocab_seen().unwrap().len(), encountered.len());
        store.delete_vocab_profile().unwrap();
        assert!(store.vocab_seen().unwrap().is_empty());
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn context_guard_avoids_mismatched_technical_words_on_casual_speech() {
        let store = Store::open_in_memory().unwrap();
        store
            .insert_history(&entry("c1", "Still, it's wild to think about, right?"))
            .unwrap();
        let lex = Lexicon::load(None);
        let found =
            discover_words(&store, &lex, "everyday", None, &CancelToken::default()).unwrap();
        assert!(!found
            .iter()
            .any(|w| w.word == "diagnose" && !w.original_phrase.is_empty()));
    }

    #[test]
    fn discovers_words_across_all_dictations_not_only_latest() {
        let store = Store::open_in_memory().unwrap();
        let mut older = entry(
            "old1",
            "The heavy waves stopped and the water looked quiet across the bay.",
        );
        older.created_at = "2026-12-01T10:00:00Z".into();
        let mut newer = entry("new1", "The old engine would shake and vibrate rapidly.");
        newer.raw_transcript.push_str(&" No.".repeat(650));
        newer.created_at = "2026-12-05T10:00:00Z".into();
        store.insert_history(&older).unwrap();
        store.insert_history(&newer).unwrap();

        let lex = Lexicon::load(None);
        let found =
            discover_words(&store, &lex, "everyday", None, &CancelToken::default()).unwrap();
        let has_older = found.iter().any(|w| w.original_phrase.contains("waves"));
        let has_newer = found.iter().any(|w| w.original_phrase.contains("engine"));
        assert!(
            has_older && has_newer,
            "expected suggestions from both older and newer dictations: {found:?}"
        );
    }

    #[test]
    fn zwieback_false_topic_match_is_blocked() {
        let store = Store::open_in_memory().unwrap();
        store
            .insert_history(&entry(
                "z1",
                "I mean, if it's true, then we can only go so far until he lies again",
            ))
            .unwrap();
        let lex = Lexicon::load(None);
        let found = discover_words(&store, &lex, "advanced", None, &CancelToken::default()).unwrap();
        assert!(
            !found
                .iter()
                .any(|w| w.word == "zwieback" && !w.original_phrase.is_empty()),
            "zwieback must not match generic glue words like 'again'/'until': {found:?}"
        );
    }
}
