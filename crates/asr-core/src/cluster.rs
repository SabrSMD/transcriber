//! Speaker assignment: k-means over voiceprints, decoded with Viterbi so that the dialogue-dash
//! markers (a guaranteed speaker change) and ordinary turn continuity are respected.

pub struct TurnInfo<'a> {
    pub embedding: Option<&'a [f32]>,
    /// The speaker is known to differ from the previous turn's (a dialogue-dash boundary).
    pub must_differ: bool,
}

// Costs are in cosine-distance units (same voice ~0.3-0.5, different voices ~0.6-0.9).
const SWITCH_COST: f32 = 0.10;
const VIOLATION_COST: f32 = 0.60;

/// A sensible default number of speakers for `embedded` voiceprinted turns.
pub fn auto_speaker_count(embedded: usize) -> usize {
    // A handful of lines (a clip, a voice note) is almost always one voice.
    if embedded < 4 {
        return 1;
    }
    (((embedded as f32) / 5.0).sqrt().round() as usize).clamp(2, 6)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn normalized(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= n);
    v
}

fn init_centroids(embs: &[&[f32]], k: usize) -> Vec<Vec<f32>> {
    // Farthest-point initialisation, starting from the medoid, so results are deterministic.
    let n = embs.len();
    let medoid = (0..n)
        .max_by(|&a, &b| {
            let sa: f32 = (0..n).map(|j| dot(embs[a], embs[j])).sum();
            let sb: f32 = (0..n).map(|j| dot(embs[b], embs[j])).sum();
            sa.total_cmp(&sb)
        })
        .unwrap_or(0);
    let mut chosen = vec![medoid];
    while chosen.len() < k {
        let next = (0..n)
            .filter(|i| !chosen.contains(i))
            .max_by(|&a, &b| {
                let da = chosen.iter().map(|&c| 1.0 - dot(embs[a], embs[c])).fold(f32::MAX, f32::min);
                let db = chosen.iter().map(|&c| 1.0 - dot(embs[b], embs[c])).fold(f32::MAX, f32::min);
                da.total_cmp(&db)
            })
            .unwrap_or(0);
        chosen.push(next);
    }
    chosen.into_iter().map(|i| embs[i].to_vec()).collect()
}

/// Returns a speaker index per turn, numbered by order of first appearance.
pub fn assign_speakers(turns: &[TurnInfo], k: usize) -> Vec<usize> {
    let n = turns.len();
    let embedded: Vec<usize> = (0..n).filter(|&i| turns[i].embedding.is_some()).collect();
    let k = k.min(embedded.len());
    if k < 2 {
        return vec![0; n];
    }
    let embs: Vec<&[f32]> = embedded.iter().map(|&i| turns[i].embedding.unwrap()).collect();
    let mut centroids = init_centroids(&embs, k);
    let mut labels = vec![0usize; n];

    for _ in 0..25 {
        // Viterbi over the whole turn sequence.
        let mut cost = vec![vec![0f32; k]; n];
        let mut back = vec![vec![0usize; k]; n];
        for i in 0..n {
            let emission: Vec<f32> = (0..k)
                .map(|s| turns[i].embedding.map_or(0.0, |e| 1.0 - dot(e, &centroids[s])))
                .collect();
            if i == 0 {
                cost[0] = emission;
                continue;
            }
            for s in 0..k {
                let (mut best, mut arg) = (f32::MAX, 0);
                for p in 0..k {
                    let transition = match (p == s, turns[i].must_differ) {
                        (true, true) => VIOLATION_COST,
                        (true, false) => 0.0,
                        (false, true) => 0.0,
                        (false, false) => SWITCH_COST,
                    };
                    let c = cost[i - 1][p] + transition;
                    if c < best {
                        best = c;
                        arg = p;
                    }
                }
                cost[i][s] = best + emission[s];
                back[i][s] = arg;
            }
        }
        let mut state = (0..k).min_by(|&a, &b| cost[n - 1][a].total_cmp(&cost[n - 1][b])).unwrap_or(0);
        let mut new_labels = vec![0usize; n];
        for i in (0..n).rev() {
            new_labels[i] = state;
            state = back[i][state];
        }

        // Re-estimate centroids from the voiceprinted turns.
        for (s, centroid) in centroids.iter_mut().enumerate() {
            let members: Vec<&[f32]> = embedded
                .iter()
                .zip(&embs)
                .filter(|(&i, _)| new_labels[i] == s)
                .map(|(_, e)| *e)
                .collect();
            if members.is_empty() {
                continue;
            }
            let mut sum = vec![0f32; centroid.len()];
            for m in &members {
                for (a, b) in sum.iter_mut().zip(*m) {
                    *a += b;
                }
            }
            *centroid = normalized(sum);
        }
        if new_labels == labels {
            break;
        }
        labels = new_labels;
    }

    // Number speakers by first appearance.
    let mut order: Vec<usize> = Vec::new();
    labels
        .into_iter()
        .map(|l| {
            order.iter().position(|&o| o == l).unwrap_or_else(|| {
                order.push(l);
                order.len() - 1
            })
        })
        .collect()
}
