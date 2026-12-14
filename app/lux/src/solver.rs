//! The 4-step anchored Euler solver of `zipvoice_arch/solver.py` (`EulerSolver.sample`), in f32 in the same
//! order of operations as PyTorch, around one flow-matching graph call per step.

/// `get_time_steps`: `linspace(0, 1, n + 1)` shifted by `t_shift * t / (1 + (t_shift - 1) * t)`.
pub fn time_steps(num_steps: usize, t_shift: f32) -> Vec<f32> {
    let n = num_steps;
    let step = 1.0f32 / n as f32;
    (0..=n)
        .map(|i| {
            // torch.linspace counts from the start for the first half and back from the end for the rest.
            let t = if i < n.div_ceil(2) {
                step * i as f32
            } else {
                1.0 - step * (n - i) as f32
            };
            t_shift * t / (1.0 + (t_shift - 1.0) * t)
        })
        .collect()
}

/// One solver update in place: `x` is the current point, `v` the predicted velocity at time `t`.
/// The last step snaps to the predicted clean data.
pub fn step(x: &mut [f32], v: &[f32], t: f32, t_next: f32, last: bool) {
    assert_eq!(x.len(), v.len());
    let one_minus_t = 1.0 - t;
    let one_minus_next = 1.0 - t_next;
    for (xi, &vi) in x.iter_mut().zip(v) {
        let x1 = *xi + one_minus_t * vi;
        if last {
            *xi = x1;
        } else {
            let x0 = *xi - t * vi;
            *xi = one_minus_next * x0 + t_next * x1;
        }
    }
}

/// The speech condition: the prompt's features, then zeros to `frames` (`ZipVoice.sample`).
pub fn speech_condition(prompt: &[f32], frames: usize, dim: usize) -> Vec<f32> {
    let mut out = vec![0f32; frames * dim];
    let n = prompt.len().min(out.len());
    out[..n].copy_from_slice(&prompt[..n]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luxtts_schedule() {
        let ts = time_steps(4, 0.5);
        let want = [0.0, 1.0 / 7.0, 1.0 / 3.0, 0.6, 1.0];
        for (a, b) in ts.iter().zip(want) {
            assert!((a - b).abs() < 1e-6, "{ts:?}");
        }
        assert_eq!(time_steps(1, 1.0), vec![0.0, 1.0]);
    }

    #[test]
    fn straight_line_flow_is_solved_exactly() {
        // With v = x1 - x0 constant, every step lands on the line and the last on x1.
        let (x0, x1) = (0.25f32, 2.0f32);
        let ts = time_steps(4, 0.5);
        let mut x = vec![x0];
        for s in 0..4 {
            let t = ts[s];
            assert!((x[0] - ((1.0 - t) * x0 + t * x1)).abs() < 1e-6);
            step(&mut x, &[x1 - x0], t, ts[s + 1], s == 3);
        }
        assert!((x[0] - x1).abs() < 1e-6);
    }

    #[test]
    fn speech_condition_pads_with_zeros() {
        let c = speech_condition(&[1.0, 2.0, 3.0, 4.0], 3, 2);
        assert_eq!(c, vec![1.0, 2.0, 3.0, 4.0, 0.0, 0.0]);
    }
}
