//! Three small dense layers. Rows stay contiguous along the output dimension.
//! Only active phone ids, flags and phrase positions touch the first projection.

use crate::invalid;
use crate::text::{Dictionary, INPUTS, Phone};
use std::io;

pub const ANCHORS: usize = 6;
pub const CEPSTRA: usize = 32;
pub const STRIDE: usize = 2 + CEPSTRA;
const WIDTH: usize = 128;
pub const OUTPUTS: usize = 1 + ANCHORS * STRIDE;

struct Layer<const IN: usize, const OUT: usize> {
    weights: Vec<f32>,
    bias: [f32; OUT],
}

impl<const IN: usize, const OUT: usize> Layer<IN, OUT> {
    fn read(data: &mut &[u8]) -> io::Result<Self> {
        let bytes = data
            .split_off(..(IN + 1) * OUT * 4)
            .ok_or_else(|| invalid("truncated projection"))?;
        let mut values = Vec::with_capacity((IN + 1) * OUT);
        for &raw in bytes.as_chunks::<4>().0 {
            let value = f32::from_le_bytes(raw);
            if !value.is_finite() || value.abs() > 128. {
                return Err(invalid("invalid projection value"));
            }
            values.push(value);
        }
        let mut bias = [0.; OUT];
        bias.copy_from_slice(&values[IN * OUT..]);
        values.truncate(IN * OUT);
        Ok(Self { weights: values, bias })
    }

    fn apply(&self, x: &[f32; IN]) -> [f32; OUT] {
        let mut y = self.bias;
        for (&value, row) in x.iter().zip(self.weights.as_chunks::<OUT>().0) {
            if value != 0. {
                for (out, w) in y.iter_mut().zip(row) {
                    *out += value * w;
                }
            }
        }
        y
    }
}

pub struct Model<'a> {
    embedding: Layer<INPUTS, WIDTH>,
    hidden: Layer<WIDTH, WIDTH>,
    output: Layer<WIDTH, OUTPUTS>,
    pub dictionary: Dictionary<'a>,
}

impl<'a> Model<'a> {
    pub fn parse(bytes: &'a [u8]) -> io::Result<Self> {
        let mut data = bytes
            .strip_prefix(b"SSTUD002")
            .ok_or_else(|| invalid("unrecognized model"))?;
        Ok(Self {
            embedding: Layer::read(&mut data)?,
            hidden: Layer::read(&mut data)?,
            output: Layer::read(&mut data)?,
            dictionary: Dictionary::parse(data)?,
        })
    }

    pub fn predict(&self, left: Phone, center: Phone, right: Phone) -> [f32; OUTPUTS] {
        self.forward(&Phone::context(left, center, right))
    }

    fn forward(&self, x: &[f32; INPUTS]) -> [f32; OUTPUTS] {
        let y = self.embedding.apply(x).map(|v| v.max(0.));
        let z = self.hidden.apply(&y).map(|v| v.max(0.));
        self.output.apply(&z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_endian_projection_with_bias() {
        let bytes: Vec<_> = [1_f32, 2., 3., 4., 5., -6.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let layer = Layer::<2, 2>::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(layer.apply(&[2., -1.]), [4., -6.]);
        assert!(Layer::<2, 2>::read(&mut &bytes[..23]).is_err());
        for bad in [f32::NAN, f32::INFINITY, -129.] {
            let bytes = [bad, 0.].into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>();
            assert!(Layer::<1, 1>::read(&mut bytes.as_slice()).is_err());
        }
    }
}

#[cfg(test)]
pub fn fixture() -> Vec<u8> {
    // Construct an untrained constant model. One phone lasts exactly 60 ms.
    let mut bytes = b"SSTUD002".to_vec();
    let projections = (INPUTS + 1) * WIDTH + (WIDTH + 1) * WIDTH + WIDTH * OUTPUTS;
    bytes.resize(bytes.len() + projections * 4, 0);
    let mut biases = [0_f32; OUTPUTS];
    biases[0] = 0.060_f32.ln();
    for anchor in biases[1..].as_chunks_mut::<STRIDE>().0 {
        anchor[0] = 180_f32.ln();
        anchor[1] = 1.;
        anchor[2] = -3.;
    }
    bytes.extend(biases.into_iter().flat_map(f32::to_le_bytes));
    bytes.extend(b"a\0\x81\xffb\0\x08\xff");
    bytes
}

#[test]
#[ignore = "needs synthetic weights and probe from train.py in STUDENT_EXPORT"]
fn exported_model_matches_python() {
    let dir = std::path::PathBuf::from(std::env::var_os("STUDENT_EXPORT").unwrap());
    let data = std::fs::read(dir.join("student.bin")).unwrap();
    let model = Model::parse(&data).unwrap();
    let probe = std::fs::read(dir.join("probe.f32")).unwrap();
    assert_eq!(probe.len(), 64 * (INPUTS + OUTPUTS) * 4);
    let floats: Vec<_> = probe
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&raw| f32::from_le_bytes(raw))
        .collect();
    let mut largest = 0_f32;
    for row in floats.as_chunks::<{ INPUTS + OUTPUTS }>().0 {
        let x = row[..INPUTS].try_into().unwrap();
        for (actual, expected) in model.forward(x).iter().zip(&row[INPUTS..]) {
            let error = (actual - expected).abs();
            assert!(error < 1e-4, "projection drift {error}");
            largest = largest.max(error);
        }
    }
    eprintln!("Max absolute prediction drift {largest}");
}
