//! Voice library maths: turn a speaker's line voiceprints into one robust voiceprint, merge new
//! samples into a stored one, and recognise which known voice (if any) a speaker is.
//!
//! Matching is deliberately conservative. A wrong name is worse than a missing one (the user
//! can simply name the speaker, which teaches the library), so a speaker is only named when the
//! similarity is high AND clearly better than the runner-up.

/// Minimum cosine similarity between a speaker and a stored voice to name them.
pub const MATCH_THRESHOLD: f32 = 0.58;
/// The best match must beat the second-best stored voice by at least this much.
pub const MATCH_MARGIN: f32 = 0.08;
/// A speaker needs at least this many voiceprinted lines before we try to recognise them.
pub const MIN_LINES_TO_MATCH: usize = 3;
/// Stored voices stop getting "heavier" after this many samples, so they keep adapting.
pub const MAX_WEIGHT: f32 = 100.0;

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let n = dot(&v, &v).sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= n);
    v
}

fn mean_unit(embs: &[&[f32]]) -> Option<Vec<f32>> {
    let dim = embs.first()?.len();
    if dim == 0 || embs.iter().any(|e| e.len() != dim) {
        return None;
    }
    let mut sum = vec![0f32; dim];
    for e in embs {
        let e = unit(e.to_vec());
        sum.iter_mut().zip(&e).for_each(|(s, x)| *s += x);
    }
    Some(unit(sum))
}

/// One robust voiceprint for a speaker from their lines' voiceprints: the average, recomputed
/// from the 70% of lines closest to it, so a few lines assigned to the wrong speaker (or
/// shouting, or overlapping voices) don't pollute it.
pub fn centroid(embs: &[&[f32]]) -> Option<Vec<f32>> {
    let first = mean_unit(embs)?;
    if embs.len() < 5 {
        return Some(first);
    }
    let mut scored: Vec<(f32, &[f32])> = embs.iter().map(|e| (dot(&unit(e.to_vec()), &first), *e)).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let keep = ((embs.len() as f32) * 0.7).ceil() as usize;
    let kept: Vec<&[f32]> = scored.iter().take(keep).map(|(_, e)| *e).collect();
    mean_unit(&kept)
}

/// Folds `new` (a centroid built from `new_weight` lines) into a stored voice that already
/// stands for `old_weight` samples.
pub fn merge(old: &[f32], old_weight: f32, new: &[f32], new_weight: f32) -> Vec<f32> {
    let w_old = old_weight.min(MAX_WEIGHT).max(0.0);
    let combined: Vec<f32> =
        old.iter().zip(new).map(|(o, n)| o * w_old + n * new_weight.max(1.0)).collect();
    unit(combined)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub name: String,
    pub score: f32,
}

/// For each speaker (`None` = too little data), the stored voice they match, if any. Two
/// speakers are never given the same name: the strongest claim wins.
pub fn assign(speakers: &[Option<Vec<f32>>], library: &[(String, Vec<f32>)]) -> Vec<Option<Match>> {
    let mut claims: Vec<(f32, usize, usize)> = Vec::new(); // (score, speaker, library index)
    for (s, voice) in speakers.iter().enumerate() {
        let Some(voice) = voice else { continue };
        let mut scores: Vec<(f32, usize)> = library
            .iter()
            .enumerate()
            .filter(|(_, (_, v))| v.len() == voice.len())
            .map(|(i, (_, v))| (dot(voice, v), i))
            .collect();
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some(&(best, index)) = scores.first() else { continue };
        let runner_up = scores.get(1).map_or(f32::NEG_INFINITY, |x| x.0);
        if best >= MATCH_THRESHOLD && best - runner_up >= MATCH_MARGIN {
            claims.push((best, s, index));
        }
    }
    claims.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut result: Vec<Option<Match>> = vec![None; speakers.len()];
    let mut used: Vec<usize> = Vec::new();
    for (score, speaker, index) in claims {
        if used.contains(&index) {
            continue;
        }
        used.push(index);
        result[speaker] = Some(Match { name: library[index].0.clone(), score });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(values: &[f32]) -> Vec<f32> {
        unit(values.to_vec())
    }

    #[test]
    fn centroid_ignores_outlier_lines() {
        let good = v(&[1.0, 0.1, 0.0]);
        let outlier = v(&[0.0, 0.1, 1.0]);
        let lines: Vec<Vec<f32>> =
            vec![good.clone(), good.clone(), good.clone(), good.clone(), good.clone(), good.clone(), outlier];
        let refs: Vec<&[f32]> = lines.iter().map(|l| l.as_slice()).collect();
        let c = centroid(&refs).unwrap();
        assert!(dot(&c, &good) > 0.999, "outlier was not trimmed: {}", dot(&c, &good));
    }

    #[test]
    fn names_only_clear_matches() {
        let romeo = v(&[1.0, 0.0, 0.0]);
        let kuro = v(&[0.0, 1.0, 0.0]);
        let library = vec![("Romeo".to_string(), romeo.clone()), ("Kuro".to_string(), kuro.clone())];
        let speakers = vec![
            Some(v(&[0.95, 0.1, 0.0])), // Romeo
            Some(v(&[0.1, 0.95, 0.1])), // Kuro
            Some(v(&[0.0, 0.0, 1.0])),  // nobody we know
            None,                       // too little data
        ];
        let named = assign(&speakers, &library);
        assert_eq!(named[0].as_ref().map(|m| m.name.as_str()), Some("Romeo"));
        assert_eq!(named[1].as_ref().map(|m| m.name.as_str()), Some("Kuro"));
        assert!(named[2].is_none());
        assert!(named[3].is_none());
    }

    #[test]
    fn ambiguous_speaker_stays_unnamed() {
        let library = vec![("A".to_string(), v(&[1.0, 0.2, 0.0])), ("B".to_string(), v(&[1.0, 0.25, 0.0]))];
        let named = assign(&[Some(v(&[1.0, 0.22, 0.0]))], &library);
        assert!(named[0].is_none(), "a near tie must not be named");
    }

    #[test]
    fn one_name_is_never_given_twice() {
        let library = vec![("Romeo".to_string(), v(&[1.0, 0.0, 0.0]))];
        let named = assign(&[Some(v(&[0.9, 0.1, 0.0])), Some(v(&[1.0, 0.0, 0.0]))], &library);
        assert_eq!(named.iter().filter(|m| m.is_some()).count(), 1);
        assert!(named[1].is_some(), "the stronger claim should win");
    }

    #[test]
    fn merge_moves_towards_new_samples() {
        let old = v(&[1.0, 0.0, 0.0]);
        let new = v(&[0.0, 1.0, 0.0]);
        let merged = merge(&old, 10.0, &new, 10.0);
        assert!((dot(&merged, &old) - dot(&merged, &new)).abs() < 1e-5);
    }
}
