//! Turns a recognised segment into timed words and speaker turns.
//!
//! GigaAM v3 e2e writes an em-dash at every change of speaker ("- A!- B?"), which is a free,
//! accurate turn boundary. Every word also carries its own start/end and the recogniser's
//! confidence in it, which the app uses to flag doubtful words and to split overlong lines.

use crate::gigaam::{detokenize, Token};

#[derive(Debug, Clone)]
pub struct Word {
    /// The word with any punctuation attached ("нет,").
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// Lowest probability the recogniser gave any of the word's letters (0..1).
    pub prob: f32,
}

#[derive(Debug, Clone)]
pub struct RawTurn {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// True when the recogniser marked a speaker change immediately before this turn.
    pub after_marker: bool,
    /// Mean probability the recogniser gave the words of this turn (0..1); low = a guess.
    pub confidence: f32,
    pub words: Vec<Word>,
}

// A token emission lags the start of the word it belongs to; shift boundaries back a little.
const EMISSION_LAG: f64 = 0.15;
// A word's last letter is emitted before its sound has fully ended.
const TAIL: f64 = 0.25;

fn mean_prob<'a>(probs: impl Iterator<Item = &'a f32>) -> f32 {
    let (sum, n) = probs.fold((0f32, 0usize), |(s, n), p| (s + p, n + 1));
    if n == 0 {
        0.0
    } else {
        sum / n as f32
    }
}

fn is_punctuation(piece: &str) -> bool {
    !piece.is_empty() && piece.chars().all(|c| !c.is_alphanumeric())
}

/// Groups recogniser pieces into words with times (absolute, in seconds) and confidences.
fn build_words(tokens: &[&Token], seg_start: f64, seg_end: f64) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut last_time: Vec<f64> = Vec::new(); // time of the latest piece of each word
    let mut pending_space = false;
    for token in tokens {
        let piece = token.text.trim();
        let time = seg_start + token.time as f64;
        if piece.is_empty() {
            pending_space = true;
            continue;
        }
        let new_word = words.is_empty() || pending_space || token.text.starts_with(char::is_whitespace);
        pending_space = false;
        if !new_word && is_punctuation(piece) {
            if let Some(word) = words.last_mut() {
                word.text.push_str(piece);
            }
            continue;
        }
        if new_word {
            words.push(Word {
                text: piece.to_string(),
                start: (time - EMISSION_LAG).max(seg_start),
                end: time,
                prob: token.prob,
            });
            last_time.push(time);
        } else if let Some(word) = words.last_mut() {
            word.text.push_str(piece);
            word.prob = word.prob.min(token.prob);
            *last_time.last_mut().expect("parallel to words") = time;
        }
    }
    let n = words.len();
    for i in 0..n {
        let natural_end = last_time[i] + TAIL;
        words[i].end = if i + 1 < n { natural_end.min(words[i + 1].start) } else { natural_end.min(seg_end) };
        if words[i].end < words[i].start {
            words[i].end = words[i].start;
        }
    }
    words
}

/// One turn for the whole segment, for recognisers that don't mark speaker changes (their text
/// may contain genuine dashes, which must not be mistaken for a change of speaker).
pub fn whole_segment(seg_start: f64, seg_end: f64, text: &str, tokens: &[Token]) -> Vec<RawTurn> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let refs: Vec<&Token> = tokens.iter().collect();
    vec![RawTurn {
        start: seg_start,
        end: seg_end,
        text: text.to_string(),
        after_marker: false,
        confidence: mean_prob(tokens.iter().map(|t| &t.prob)),
        words: build_words(&refs, seg_start, seg_end),
    }]
}

pub fn split_segment(seg_start: f64, seg_end: f64, tokens: &[Token]) -> Vec<RawTurn> {
    // (first token time, tokens, preceded-by-marker)
    let mut groups: Vec<(f64, Vec<&Token>, bool)> = vec![(0.0, Vec::new(), false)];
    for token in tokens {
        if token.text.trim() == "\u{2014}" {
            groups.push((0.0, Vec::new(), true));
            continue;
        }
        let group = groups.last_mut().expect("at least one group");
        if group.1.is_empty() {
            group.0 = token.time as f64;
        }
        group.1.push(token);
    }

    let mut kept: Vec<(f64, String, bool, Vec<&Token>)> = Vec::new();
    let mut carried_marker = false;
    for (first_time, group_tokens, marker) in groups {
        let pieces: Vec<&str> = group_tokens.iter().map(|t| t.text.as_str()).collect();
        let text = detokenize(&pieces).trim().to_string();
        if text.is_empty() {
            carried_marker |= marker;
            continue;
        }
        kept.push((first_time, text, marker || carried_marker, group_tokens));
        carried_marker = false;
    }

    let n = kept.len();
    let mut starts: Vec<f64> = Vec::with_capacity(n);
    for (i, (first_time, _, _, _)) in kept.iter().enumerate() {
        starts.push(if i == 0 { seg_start } else { (seg_start + first_time - EMISSION_LAG).max(starts[i - 1]) });
    }
    kept.into_iter()
        .enumerate()
        .map(|(i, (_, text, after_marker, group_tokens))| {
            let end = if i + 1 < n { starts[i + 1] } else { seg_end };
            RawTurn {
                start: starts[i],
                end,
                text,
                after_marker,
                confidence: mean_prob(group_tokens.iter().map(|t| &t.prob)),
                words: build_words(&group_tokens, seg_start, end.max(starts[i])),
            }
        })
        .collect()
}

fn ends_sentence(word: &str) -> bool {
    word.trim_end_matches(['"', '\u{ab}', '\u{bb}', ')']).ends_with(['.', '!', '?', '\u{2026}'])
}

/// Splits turns that would sit on screen too long as one subtitle into sentence-sized pieces,
/// cutting only at sentence ends and using the words' own timestamps.
pub fn split_long(turn: RawTurn, max_seconds: f64, target_seconds: f64) -> Vec<RawTurn> {
    if turn.end - turn.start <= max_seconds || turn.words.len() < 6 {
        return vec![turn];
    }
    let mut cuts: Vec<usize> = Vec::new(); // word index where a new piece starts
    let mut piece_start = turn.words[0].start;
    for (i, word) in turn.words.iter().enumerate() {
        let remaining = turn.end - word.end;
        let more_words = i + 1 < turn.words.len();
        if more_words && ends_sentence(&word.text) && word.end - piece_start >= target_seconds && remaining >= 1.0 {
            cuts.push(i + 1);
            piece_start = turn.words[i + 1].start;
        }
    }
    if cuts.is_empty() {
        return vec![turn];
    }

    let mut bounds = vec![0usize];
    bounds.extend(cuts);
    bounds.push(turn.words.len());
    let mut pieces = Vec::new();
    for (k, pair) in bounds.windows(2).enumerate() {
        let words: Vec<Word> = turn.words[pair[0]..pair[1]].to_vec();
        let start = if k == 0 { turn.start } else { words[0].start.max(turn.start) };
        let end = if pair[1] == turn.words.len() { turn.end } else { turn.words[pair[1]].start.max(start) };
        pieces.push(RawTurn {
            start,
            end,
            text: words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
            after_marker: k == 0 && turn.after_marker,
            confidence: turn.confidence,
            words,
        });
    }
    pieces
}
