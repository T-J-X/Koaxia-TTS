//! The flow's starting noise, drawn as PyTorch draws it on the CPU after `torch.manual_seed(seed)`:
//! `torch.randn` of a float tensor of 16 or more values fills it with mt19937 uniforms (24 bits each) and
//! turns each block of 16 into normals with Box-Muller (`normal_fill` in ATen). The kit's Python LuxTTS
//! seeds 1234 before every line, so the same seed here gives the same noise as Python on the CPU, and the
//! Rust and Python outputs can be compared sample for sample. (On CUDA PyTorch draws differently.)

/// The standard 32-bit Mersenne Twister, seeded as `std::mt19937` and ATen's `mt19937` are.
pub struct Mt19937 {
    state: [u32; 624],
    index: usize,
}

impl Mt19937 {
    pub fn new(seed: u64) -> Self {
        let mut state = [0u32; 624];
        state[0] = seed as u32;
        for i in 1..624 {
            let prev = state[i - 1];
            state[i] = 1_812_433_253u32
                .wrapping_mul(prev ^ (prev >> 30))
                .wrapping_add(i as u32);
        }
        Mt19937 { state, index: 624 }
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            for i in 0..624 {
                let y = (self.state[i] & 0x8000_0000) | (self.state[(i + 1) % 624] & 0x7fff_ffff);
                let mut v = self.state[(i + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908_b0df;
                }
                self.state[i] = v;
            }
            self.index = 0;
        }
        let mut y = self.state[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    /// ATen's `uniform_real_distribution<float>(0, 1)`: the low 24 bits over 2^24.
    fn uniform(&mut self) -> f32 {
        (self.next_u32() & 0x00ff_ffff) as f32 * (1.0 / 16_777_216.0)
    }
}

fn normal_fill_16(data: &mut [f32]) {
    for j in 0..8 {
        let u1 = 1.0 - data[j];
        let u2 = data[j + 8];
        let radius = (-2.0 * u1.ln()).sqrt();
        let theta = 2.0 * std::f32::consts::PI * u2;
        data[j] = radius * theta.cos();
        data[j + 8] = radius * theta.sin();
    }
}

/// PyTorch's CPU generator after `torch.manual_seed(seed)`: successive [`TorchRng::randn`] calls draw what
/// successive `torch.randn` calls do (the Python backend seeds once per sentence and draws for each piece it
/// makes, so a sentence made as two clauses continues the stream).
pub struct TorchRng(Mt19937);

impl TorchRng {
    pub fn new(seed: u64) -> Self {
        TorchRng(Mt19937::new(seed))
    }

    /// `torch.randn(n)` of a float tensor, for n >= 16.
    pub fn randn(&mut self, n: usize) -> Vec<f32> {
        assert!(n >= 16, "torch uses another path below 16 values");
        let rng = &mut self.0;
        let mut data: Vec<f32> = (0..n).map(|_| rng.uniform()).collect();
        for i in (0..n - 15).step_by(16) {
            normal_fill_16(&mut data[i..i + 16]);
        }
        if !n.is_multiple_of(16) {
            // The tail: the last 16 values are drawn again and turned into normals together.
            let tail = &mut data[n - 16..];
            for v in tail.iter_mut() {
                *v = rng.uniform();
            }
            normal_fill_16(tail);
        }
        data
    }
}

/// `torch.manual_seed(seed); torch.randn(n)` on the CPU, for n >= 16.
pub fn torch_randn(seed: u64, n: usize) -> Vec<f32> {
    TorchRng::new(seed).randn(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mt19937_reference_values() {
        // std::mt19937 with the default seed 5489: the 10000th output is 4123659995 (C++ standard).
        let mut rng = Mt19937::new(5489);
        let mut v = 0;
        for _ in 0..10_000 {
            v = rng.next_u32();
        }
        assert_eq!(v, 4_123_659_995);
    }

    #[test]
    fn torch_randn_reference_values() {
        // python -c "import torch; torch.manual_seed(1234); print(torch.randn(20))" (CPU)
        let want = [
            -0.1117, -0.4966, 0.1631, -0.8817, 0.2891, 0.4899, -0.3853, -0.7120, 0.6369, -0.7141, -1.0831, -0.5547,
            -1.3248, 0.6970, -0.6631, 1.2158, -2.5273, 1.4778, -0.1696, -0.9919,
        ];
        let got = torch_randn(1234, 20);
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-3, "{got:?}");
        }
    }

    #[test]
    fn successive_draws_continue_the_stream() {
        // torch.manual_seed(1234); torch.randn(20); b = torch.randn(37); c = torch.randn(16)
        let mut rng = TorchRng::new(1234);
        assert_eq!(rng.randn(20), torch_randn(1234, 20));
        let b = rng.randn(37);
        let c = rng.randn(16);
        let close = |got: &[f32], want: &[f32]| got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3);
        assert!(
            close(&b[..6], &[-0.5675, -0.2772, -2.1834, 0.3668, 0.7667, 0.0190]),
            "{b:?}"
        );
        assert!(close(&b[34..], &[-1.7399, 0.1299, 0.8519]), "{b:?}");
        assert!(close(&c[..3], &[-0.2829, 0.0731, -1.3880]), "{c:?}");
    }

    #[test]
    fn deterministic_and_normal() {
        let a = torch_randn(7, 100_000);
        assert_eq!(a, torch_randn(7, 100_000));
        let mean = a.iter().sum::<f32>() / a.len() as f32;
        let var = a.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / a.len() as f32;
        assert!(mean.abs() < 0.02 && (var - 1.0).abs() < 0.02, "{mean} {var}");
    }
}
