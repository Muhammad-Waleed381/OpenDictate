use std::collections::HashSet;
use std::path::Path;

use sherpa_onnx::{KeywordSpotter, KeywordSpotterConfig, OnlineStream};

use crate::error::{CoreError, Result};

const KWS_SAMPLE_RATE: i32 = 16000;
const KWS_FEATURE_DIM: i32 = 80;

fn load_vocab(tokens_path: &Path) -> HashSet<String> {
    let content = match std::fs::read_to_string(tokens_path) {
        Ok(c) => c,
        Err(_) => return HashSet::new(),
    };
    content
        .lines()
        .filter_map(|l| {
            let parts: Vec<&str> = l.split_whitespace().collect();
            if !parts.is_empty() {
                Some(parts[0].to_string())
            } else {
                None
            }
        })
        .collect()
}

/// How many spellings of one word, and of one phrase, are given to the spotter.
const MAX_WORD_SPELLINGS: usize = 8;
const MAX_PHRASE_SPELLINGS: usize = 32;

/// Every way to write `word` with vocabulary tokens, fewest tokens first.
///
/// The model was trained on one specific BPE segmentation, and its `bpe.model`
/// does not ship with the download. The spotter only fires on the exact token
/// sequence it is given, so a single guessed spelling can leave a clearly spoken
/// wake phrase undetectable ("yellow" was only ever `▁ Y EL LO W`).
fn word_spellings(word: &str, vocab: &HashSet<String>) -> Vec<Vec<String>> {
    fn walk(
        rest: &str,
        pieces: &mut Vec<String>,
        vocab: &HashSet<String>,
        found: &mut Vec<Vec<String>>,
        budget: &mut usize,
    ) {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        if rest.is_empty() {
            found.push(pieces.clone());
            return;
        }
        let boundaries: Vec<usize> = rest.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        for &end in boundaries.iter().rev() {
            let piece = if pieces.is_empty() {
                format!("\u{2581}{}", &rest[..end])
            } else {
                rest[..end].to_string()
            };
            if vocab.contains(&piece) {
                pieces.push(piece);
                walk(&rest[end..], pieces, vocab, found, budget);
                pieces.pop();
            }
        }
    }
    let upper = word.to_uppercase();
    let mut found = Vec::new();
    // Bounds the search on long words; the longest pieces are explored first.
    let mut budget = 20_000;
    walk(&upper, &mut Vec::new(), vocab, &mut found, &mut budget);
    if vocab.contains("\u{2581}") {
        // The model can also start a word with a bare word-boundary token.
        let mut budget = 20_000;
        let mut pieces = vec!["\u{2581}".to_string()];
        walk(&upper, &mut pieces, vocab, &mut found, &mut budget);
    }
    found.sort_by_key(Vec::len);
    found.dedup();
    found.truncate(MAX_WORD_SPELLINGS);
    found
}

/// The token spellings to register for a phrase, most likely first.
///
/// Every word must be spelled completely with vocabulary tokens. A word with
/// characters the model does not know ("привет", "über", "007") cannot be
/// detected; a partial spelling would register a different keyword (`▁` or
/// `▁ BER`) that fires on unrelated speech or never, so it is an error that
/// names the phrase instead.
pub fn phrase_spellings(phrase: &str, vocab: &HashSet<String>) -> Result<Vec<String>> {
    let mut combined: Vec<Vec<String>> = vec![Vec::new()];
    // Punctuation around a word ("hey dictate!") is not spoken.
    let words = phrase
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\''))
        .filter(|word| !word.is_empty());
    for word in words {
        let spellings = word_spellings(word, vocab);
        if spellings.is_empty() {
            return Err(CoreError::Transcription(format!(
                "wake word \"{phrase}\" cannot be detected: the keyword model has no \
                 spelling for \"{word}\". Use English letters only, and write numbers \
                 as words"
            )));
        }
        let mut next = Vec::new();
        for prefix in &combined {
            for spelling in &spellings {
                next.push([prefix.as_slice(), spelling.as_slice()].concat());
            }
        }
        next.sort_by_key(Vec::len);
        next.truncate(MAX_PHRASE_SPELLINGS);
        combined = next;
    }
    Ok(combined
        .into_iter()
        .filter(|tokens| !tokens.is_empty())
        .map(|tokens| tokens.join(" "))
        .collect())
}

/// Decodes queued frames one at a time and stops at the first keyword.
///
/// The spotter's result describes only the frame decoded last, so it must be
/// read after every `decode`: when several chunks are queued (after a stall),
/// a keyword found in an early frame is gone once later frames are decoded.
/// The spotter is reset on a hit, as sherpa-onnx requires; frames still queued
/// are decoded on the next call.
fn decode_until_keyword(
    mut is_ready: impl FnMut() -> bool,
    mut decode: impl FnMut(),
    mut keyword: impl FnMut() -> Option<String>,
    mut reset: impl FnMut(),
) -> Option<String> {
    while is_ready() {
        decode();
        if let Some(found) = keyword() {
            reset();
            return Some(found);
        }
    }
    None
}

/// A configured, reusable keyword spotter engine.
pub struct Spotter {
    spotter: KeywordSpotter,
    keyword_map: std::collections::HashMap<String, String>,
}

/// Active streaming session for the spotter.
pub struct SpotterSession {
    stream: OnlineStream,
}

impl Spotter {
    /// Builds a KeywordSpotter from a model directory containing Zipformer KWS
    /// ONNX files (`encoder`, `decoder`, `joiner`, `tokens.txt`) and a list of keywords.
    pub fn new(model_dir: &Path, keywords: &[String], threshold: f32) -> Result<Self> {
        if !model_dir.exists() {
            return Err(CoreError::Transcription(format!(
                "KWS model directory not found at {}",
                model_dir.display()
            )));
        }

        let mut config = KeywordSpotterConfig::default();
        config.feat_config.sample_rate = KWS_SAMPLE_RATE;
        config.feat_config.feature_dim = KWS_FEATURE_DIM;
        config.keywords_threshold = threshold.clamp(0.01, 1.0);
        config.keywords_score = 1.5;
        config.max_active_paths = 4;
        config.num_trailing_blanks = 2;

        let find = |needle: &str| -> Result<String> {
            super::models::kws_model_file(model_dir, needle)
                .map(|path| path.to_string_lossy().into_owned())
                .ok_or_else(|| {
                    CoreError::Transcription(format!(
                        "no valid '{needle}' ONNX file in {}",
                        model_dir.display()
                    ))
                })
        };

        config.model_config.transducer.encoder = Some(find("encoder")?);
        config.model_config.transducer.decoder = Some(find("decoder")?);
        config.model_config.transducer.joiner = Some(find("joiner")?);

        let tokens_path = model_dir.join("tokens.txt");
        if !super::models::valid_tokens_file(&tokens_path) {
            return Err(CoreError::Transcription(format!(
                "tokens.txt missing from KWS model directory {}",
                model_dir.display()
            )));
        }
        config.model_config.tokens = Some(tokens_path.to_string_lossy().into_owned());
        config.model_config.num_threads = super::cpu::optimal_kws_threads();

        let vocab = load_vocab(&tokens_path);

        // Default or user-configured keywords.
        let default_keywords = vec![
            "hey dictate".to_string(),
            "open dictate".to_string(),
            "computer".to_string(),
            "start dictation".to_string(),
        ];
        let kws_list = if keywords.is_empty() {
            &default_keywords
        } else {
            keywords
        };

        // Format keywords buffer: each keyword must be formatted as space-separated tokens from tokens.txt.
        let mut keyword_map = std::collections::HashMap::new();
        let mut tokenized_keywords = Vec::new();
        for kw in kws_list {
            let trimmed = kw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let spellings = phrase_spellings(trimmed, &vocab)?;
            log::info!(
                "KWS mapped keyword '{trimmed}' -> {} spellings",
                spellings.len()
            );
            for tokenized in spellings {
                if keyword_map
                    .insert(tokenized.clone(), trimmed.to_string())
                    .is_none()
                {
                    tokenized_keywords.push(tokenized);
                }
            }
        }

        if tokenized_keywords.is_empty() {
            return Err(CoreError::Transcription(
                "No valid keyword phrases could be tokenized for KWS".into(),
            ));
        }

        let keywords_buf = tokenized_keywords.join("\n");
        config.keywords_buf = Some(keywords_buf);

        let spotter = KeywordSpotter::create(&config).ok_or_else(|| {
            CoreError::Transcription("failed to instantiate SherpaOnnx KeywordSpotter".into())
        })?;

        Ok(Self {
            spotter,
            keyword_map,
        })
    }

    /// Creates a fresh streaming detection session.
    pub fn create_session(&self) -> SpotterSession {
        SpotterSession {
            stream: self.spotter.create_stream(),
        }
    }

    /// Feeds PCM samples (16kHz mono float) into the keyword spotter stream.
    pub fn accept_waveform(&self, session: &SpotterSession, samples: &[f32]) {
        session.stream.accept_waveform(KWS_SAMPLE_RATE, samples);
    }

    /// Feeds samples, decodes ready frames, and returns any detected keyword trigger.
    pub fn process_samples(&self, session: &SpotterSession, samples: &[f32]) -> Option<String> {
        self.accept_waveform(session, samples);
        let stream = &session.stream;
        let keyword = decode_until_keyword(
            || self.spotter.is_ready(stream),
            || self.spotter.decode(stream),
            || {
                self.spotter
                    .get_result(stream)
                    .map(|result| result.keyword.trim().to_string())
                    .filter(|keyword| !keyword.is_empty())
            },
            || self.spotter.reset(stream),
        )?;
        Some(self.keyword_map.get(&keyword).cloned().unwrap_or(keyword))
    }

    /// Resets the detection state for the given session.
    pub fn reset(&self, session: &SpotterSession) {
        self.spotter.reset(&session.stream);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocab(tokens: &[&str]) -> HashSet<String> {
        tokens.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn a_word_gets_every_vocabulary_spelling_with_the_shortest_first() {
        let v = vocab(&[
            "\u{2581}",
            "\u{2581}Y",
            "ELLOW",
            "E",
            "LLOW",
            "Y",
            "EL",
            "LOW",
        ]);
        let spellings = phrase_spellings("yellow", &v).unwrap();
        assert_eq!(spellings[0], "\u{2581}Y ELLOW");
        assert!(spellings.contains(&"\u{2581}Y EL LOW".to_string()));
        assert!(spellings.contains(&"\u{2581} Y ELLOW".to_string()));
    }

    #[test]
    fn phrases_combine_word_spellings_within_the_limit() {
        let v = vocab(&["\u{2581}A", "\u{2581}B", "A", "B", "AA", "BB"]);
        let spellings = phrase_spellings("aaa bbb", &v).unwrap();
        assert!(spellings.contains(&"\u{2581}A AA \u{2581}B BB".to_string()));
        assert!(spellings.contains(&"\u{2581}A A A \u{2581}B B B".to_string()));
        assert!(spellings.len() <= MAX_PHRASE_SPELLINGS);
    }

    /// Every Latin capital letter, alone and as a word start, plus the bare
    /// word-boundary token: the shape of the English KWS vocabulary.
    fn letters() -> HashSet<String> {
        let mut v: HashSet<String> = ('A'..='Z')
            .flat_map(|c| [c.to_string(), format!("\u{2581}{c}")])
            .collect();
        v.insert("\u{2581}".to_string());
        v
    }

    #[test]
    fn unrepresentable_words_are_an_error_naming_the_phrase() {
        let v = letters();
        for (phrase, word) in [
            ("привет", "привет"),
            ("\u{fc}ber", "\u{fc}ber"),
            ("agent 007", "007"),
            ("hey dictàte", "dictàte"),
        ] {
            let error = phrase_spellings(phrase, &v).unwrap_err().to_string();
            assert!(error.contains(&format!("\"{phrase}\"")), "{error}");
            assert!(error.contains(&format!("\"{word}\"")), "{error}");
        }
        let v = vocab(&["\u{2581}A"]);
        assert!(phrase_spellings("a\u{e9}", &v).is_err());
        assert!(phrase_spellings("", &v).unwrap().is_empty());
    }

    #[test]
    fn spellable_phrases_ignore_surrounding_punctuation() {
        let v = letters();
        let spellings = phrase_spellings("hey, dictate!", &v).unwrap();
        assert!(!spellings.is_empty());
        assert!(spellings
            .iter()
            .all(|s| s.starts_with("\u{2581}H") || s.starts_with("\u{2581} H")));
        assert_eq!(
            phrase_spellings("agent", &v).unwrap(),
            phrase_spellings("\"agent.\"", &v).unwrap()
        );
    }

    /// Needs the KWS model's tokens.txt; skipped when it is not installed.
    #[test]
    fn installed_vocabulary_rejects_untokenizable_wake_words() {
        let tokens = crate::stt::models::kws_model_dir().join("tokens.txt");
        if !tokens.exists() {
            eprintln!("KWS model not installed, skipping test");
            return;
        }
        let v = load_vocab(&tokens);
        for phrase in ["привет", "über", "agent 007"] {
            assert!(phrase_spellings(phrase, &v).is_err(), "{phrase}");
        }
        for phrase in ["hey dictate", "computer", "start dictation"] {
            assert!(
                !phrase_spellings(phrase, &v).unwrap().is_empty(),
                "{phrase}"
            );
        }
    }

    #[test]
    fn a_keyword_in_an_early_queued_frame_is_not_lost() {
        use std::cell::{Cell, RefCell};
        // Three queued frames; the keyword is the result of the second only.
        // The spotter's result reflects the frame decoded last.
        let queued = Cell::new(3);
        let decoded = Cell::new(0);
        let result = RefCell::new(None::<String>);
        let resets = Cell::new(0);
        let found = decode_until_keyword(
            || queued.get() > 0,
            || {
                queued.set(queued.get() - 1);
                decoded.set(decoded.get() + 1);
                *result.borrow_mut() = (decoded.get() == 2).then(|| "hey dictate".to_string());
            },
            || result.borrow().clone(),
            || resets.set(resets.get() + 1),
        );
        assert_eq!(found.as_deref(), Some("hey dictate"));
        assert_eq!(resets.get(), 1);
        // The remaining frame stays queued for the next call.
        assert_eq!(queued.get(), 1);

        let found = decode_until_keyword(
            || queued.get() > 0,
            || queued.set(queued.get() - 1),
            || None,
            || resets.set(resets.get() + 1),
        );
        assert_eq!(found, None);
        assert_eq!(queued.get(), 0);
        assert_eq!(resets.get(), 1);
    }

    #[test]
    fn test_spotter_init_and_feed() {
        let path = crate::stt::models::kws_model_dir();
        if !crate::stt::models::is_kws_ready() {
            eprintln!("KWS model not installed, skipping test");
            return;
        }
        let keywords = vec!["hey dictate".to_string(), "computer".to_string()];
        let spotter = match Spotter::new(&path, &keywords, 0.25) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Spotter::new failed: {e}");
                return;
            }
        };
        let session = spotter.create_session();
        let silence = vec![0.0f32; 16000];
        let res = spotter.process_samples(&session, &silence);
        assert!(res.is_none());
    }
}
