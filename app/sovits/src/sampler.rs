//! Choosing the next semantic token from the text-to-semantic model's logits, as upstream's
//! `AR/models/utils.py: sample` does: repetition penalty on every token so far (prompt included), top-p,
//! temperature, top-k, then a draw by `argmax(p / q)` with `q` exponential (the Gumbel-max form of a
//! multinomial draw). The draw uses its own generator, so a sampled line is a valid take but not PyTorch's
//! take; with `top_k = 1` the choice is the arg max and matches PyTorch token for token.

use kafka_lux::noise::Mt19937;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sampling {
    pub top_k: usize,
    pub top_p: f32,
    pub temperature: f32,
    pub repetition_penalty: f32,
}

impl Default for Sampling {
    /// The upstream web UI's defaults (top_k 15, top_p 1, temperature 1) and its fixed penalty of 1.35.
    fn default() -> Self {
        Sampling {
            top_k: 15,
            top_p: 1.0,
            temperature: 1.0,
            repetition_penalty: 1.35,
        }
    }
}

pub struct Sampler {
    rng: Mt19937,
    seen: Vec<bool>,
    scaled: Vec<f32>,
    order: Vec<usize>,
}

impl Sampler {
    pub fn new(seed: u64, vocab: usize) -> Self {
        Sampler {
            rng: Mt19937::new(seed),
            seen: vec![false; vocab],
            scaled: Vec::with_capacity(vocab),
            order: Vec::with_capacity(vocab),
        }
    }

    /// Exp(1), from 53 bits of two draws.
    fn exponential(&mut self) -> f64 {
        let a = (self.rng.next_u32() >> 5) as u64;
        let b = (self.rng.next_u32() >> 6) as u64;
        let u = ((a << 26) | b) as f64 / (1u64 << 53) as f64;
        -(1.0 - u).ln()
    }

    /// The next token. `logits` is changed in place; `previous` is every token so far.
    pub fn sample(&mut self, logits: &mut [f32], previous: &[i64], s: &Sampling) -> usize {
        let n = logits.len();
        if s.repetition_penalty != 1.0 {
            self.seen.iter_mut().for_each(|v| *v = false);
            if self.seen.len() < n {
                self.seen.resize(n, false);
            }
            for &t in previous {
                if let Some(seen) = self.seen.get_mut(t as usize)
                    && (t as usize) < n
                    && !*seen
                {
                    *seen = true;
                    let v = &mut logits[t as usize];
                    *v = if *v < 0.0 {
                        *v * s.repetition_penalty
                    } else {
                        *v / s.repetition_penalty
                    };
                }
            }
        }
        // Top-p removes a suffix of the ranked logits. A positive temperature cannot reverse
        // their order. Find the top-k boundary first, including ties after scaling. Only that
        // prefix needs sorting, but the top-p denominator still includes the entire vocabulary.
        let t = s.temperature.max(1e-5);
        let pivot = if s.top_k > 0 && s.top_k < n {
            self.scaled.clear();
            self.scaled.extend(logits.iter().map(|v| v / t));
            *self.scaled.select_nth_unstable_by(s.top_k - 1, |a, b| b.total_cmp(a)).1
        } else {
            f32::NEG_INFINITY
        };
        if s.top_p < 1.0 && n > 0 {
            let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let total: f64 = logits.iter().map(|&v| ((v - max) as f64).exp()).sum();
            self.order.clear();
            self.order.extend((0..n).filter(|&i| logits[i] / t >= pivot));
            // Preserve the original stable sort's token order even for equal logits.
            self.order
                .sort_unstable_by(|&a, &b| logits[b].total_cmp(&logits[a]).then(a.cmp(&b)));
            let mut cum = 0f64;
            for (rank, &i) in self.order.iter().enumerate() {
                cum += ((logits[i] - max) as f64).exp() / total;
                if rank > 0 && cum > s.top_p as f64 {
                    logits[i] = f32::NEG_INFINITY;
                }
            }
        }
        for v in &mut *logits {
            *v /= t;
            if *v < pivot {
                *v = f32::NEG_INFINITY;
            }
        }
        let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        if s.top_k == 1 {
            // A single survivor (or a tie): the arg max, as PyTorch's draw always picks it.
            return (0..n).find(|&i| logits[i] == max).unwrap_or(0);
        }
        let sum: f64 = logits
            .iter()
            .filter(|&&v| v != f32::NEG_INFINITY)
            .map(|&v| ((v - max) as f64).exp())
            .sum();
        let mut best = (0usize, f64::NEG_INFINITY);
        for (i, &v) in logits.iter().enumerate() {
            if v == f32::NEG_INFINITY {
                continue;
            }
            let p = ((v - max) as f64).exp() / sum;
            if p <= 0.0 {
                continue;
            }
            let score = p / self.exponential();
            if score > best.1 {
                best = (i, score);
            }
        }
        best.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greedy_follows_the_penalty() {
        let mut s = Sampler::new(1, 4);
        let g = Sampling {
            top_k: 1,
            ..Sampling::default()
        };
        // Token 0 leads, but it was said already: 2.0 / 1.35 < 1.9.
        assert_eq!(s.sample(&mut [2.0, 1.9, 0.0, -1.0], &[0], &g), 1);
        assert_eq!(s.sample(&mut [2.0, 1.9, 0.0, -1.0], &[], &g), 0);
        // A negative logit is pushed further down: -1.0 * 1.35 < -1.2.
        assert_eq!(s.sample(&mut [-1.0, -1.2, -5.0, -5.0], &[0], &g), 1);
        assert_eq!(s.sample(&mut [-1.0, -1.4, -5.0, -5.0], &[0], &g), 0);
    }

    #[test]
    fn the_recipe_keeps_the_draws_of_the_full_sort() {
        // Recorded before the partial selection. Many ties at the boundary and the end token
        // joining the vocabulary must leave the next draw in the same place in the stream.
        let mut sampler = Sampler::new(1234, 1025);
        let recipe = Sampling {
            top_k: 15,
            top_p: 0.85,
            temperature: 0.85,
            repetition_penalty: 1.35,
        };
        for (n, expected) in [
            (
                1024,
                [
                    903, 194, 703, 814, 717, 14, 725, 325, 935, 535, 741, 739, 137, 349, 656, 963,
                ],
            ),
            (
                1025,
                [
                    903, 497, 305, 208, 818, 109, 1022, 723, 531, 30, 337, 341, 137, 848, 145, 660,
                ],
            ),
        ] {
            let mut history = vec![77, 88, 880, 124, 12, 282];
            for (i, want) in expected.into_iter().enumerate() {
                let mut logits = (0..n)
                    .map(|k| ((k * 17 + i * 33) % 101) as f32 * 0.1 - 5.0)
                    .collect::<Vec<_>>();
                let got = sampler.sample(&mut logits, &history, &recipe);
                assert_eq!(got, want);
                history.push(got as i64);
            }
        }
    }

    #[test]
    fn top_p_counts_the_tail_and_breaks_ties_in_token_order() {
        let mut sampler = Sampler::new(1, 8);
        let mut logits = [0.0; 8];
        let opts = Sampling {
            top_k: 3,
            top_p: 0.25,
            ..Sampling::default()
        };
        sampler.sample(&mut logits, &[], &opts);
        assert_eq!(&logits[..2], &[0.0; 2]);
        assert_eq!(&logits[2..], &[f32::NEG_INFINITY; 6]);
    }

    #[test]
    fn top_k_draws_only_among_the_best() {
        let mut s = Sampler::new(7, 6);
        let k = Sampling {
            top_k: 2,
            repetition_penalty: 1.0,
            ..Sampling::default()
        };
        let mut counts = [0usize; 6];
        for _ in 0..2000 {
            counts[s.sample(&mut [0.0, 3.0, 2.9, 1.0, 0.5, 0.1], &[], &k)] += 1;
        }
        assert_eq!(counts[0] + counts[3] + counts[4] + counts[5], 0);
        assert!(counts[1] > 900 && counts[2] > 800, "{counts:?}");
    }
}
