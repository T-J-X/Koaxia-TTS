//! The decoder: a sentence's semantic tokens and phonemes to 32 kHz sound, as upstream's `SynthesizerTrn.decode`.
//!
//! It comes as two graphs. `vits_latent.onnx` makes the sentence's frames, 20 ms each, out of all its tokens and
//! phonemes. `vits_sound.onnx` makes the sound of a frame out of it and the [`LEAD`] frames on either side. Both are told
//! where a sentence ends inside longer inputs. With [`EngineOptions::padded_decoder`] a graphics card gets them at
//! lengths that come again ([`ROOMS`], [`WINDOW`]), because DirectML builds its program anew for any other.
//!
//! A long sentence can be heard while its tokens are still being made ([`Early`]): its pieces join as frames, before
//! there is any sound. This changes the take and is opt-in.
//!
//! A folder of format 2 has the decoder in one graph, `vits.onnx`: a sentence goes through it whole and as it is.

use std::ops::Range;
use std::path::Path;

use kafka_lux::engine::{output, session_with};
use kafka_lux::noise::{TorchRng, torch_randn};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::{Tensor, TensorRef};

use crate::config::SovitsConfig;
use crate::{Device, EngineOptions, Error, Result, Stop};

/// The tokens and phonemes a graphics card gets a sentence in: the first that hold it. One that no room holds goes as it
/// is. People take under 3 tokens for a phoneme.
pub(crate) const ROOMS: [(usize, usize); 3] = [(128, 128), (256, 128), (512, 256)];
/// The frames a graphics card makes the sound of in one go, with those that are only there for the ones beside them.
const WINDOW: usize = 128;
/// The sound of a frame needs this many neighbours on each side. Both Pro models need 8 after the upsampling
/// layers and another 3 for conv_pre. The exporter checks this with `sound_context`.
const LEAD: usize = 11;

/// What a sentence's first sound waits for: 24 tokens are a second of speech.
const FIRST: usize = 24;
/// The tokens of every piece after the first.
pub(crate) const NEXT: usize = 48;
/// The tokens a piece is made with that come after it: the decoder reads what follows a sound.
const AHEAD: usize = 8;
/// The last frames of a piece go over into what the next piece makes of them, one by one.
const BLEND: usize = 8;
// Every piece is made with the 72 tokens before it, so all of them fit the first room.
const _: () = assert!(NEXT + AHEAD <= ROOMS[0].0 / 2 && FIRST + AHEAD <= ROOMS[0].0);

/// The speed that a setting says: the shortest decimal of the f32 ("0.95"), as Python's float has it.
fn as_written(speed: f32) -> f64 {
    speed.to_string().parse().unwrap_or(speed as f64)
}

/// The frames of a sentence of `tokens` at `speed`: two a token, or upstream's `int(2 * tokens / speed) + 1`.
pub fn frames_for(tokens: usize, speed: f32) -> usize {
    if speed == 1.0 {
        return 2 * tokens;
    }
    (2.0 * tokens as f64 / as_written(speed)) as usize + 1
}

/// The lengths of the frames' graph for a sentence on a graphics card: its tokens, its phonemes and its frames. The
/// frames have room for every speed from 0.8 (or 0.5) up, so that a player who moves the speed waits for nothing.
fn room_for(tokens: usize, phones: usize, speed: f32) -> Option<[usize; 3]> {
    let (tokens, phones) = ROOMS.into_iter().find(|&(t, n)| t >= tokens && n >= phones)?;
    Some([tokens, phones, frames_for(tokens, if speed >= 0.8 { 0.8 } else { 0.5 })])
}

/// What a sentence is said with: all but its tokens.
#[derive(Clone, Copy)]
pub(crate) struct Sentence<'a> {
    pub cfg: &'a SovitsConfig,
    /// The voice's timbre ([`crate::Voice::ge`]).
    pub ge: &'a [f32],
    pub phones: &'a [i64],
    pub speed: f32,
    pub seed: u64,
}

impl Sentence<'_> {
    fn check(&self, tokens: usize) -> Result<()> {
        let speed = self.speed;
        if !(0.5..=2.0).contains(&speed) {
            return Err(Error::Format(format!("the speed is {speed}: it can be 0.5 to 2")));
        }
        if tokens == 0 || self.phones.is_empty() {
            return Err(Error::Format("a sentence needs tokens and phonemes".into()));
        }
        Ok(())
    }
}

/// Where each frame lies between the content frames, of which a token makes two: `part` of the way from `left` to
/// `right`. This is the speaking speed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Grid {
    left: Vec<i64>,
    right: Vec<i64>,
    part: Vec<f32>,
}

impl Grid {
    /// `frames` of a sentence, `step` content frames from one to the next, over the content of its `tokens` alone:
    /// PyTorch's linear `interpolate` without aligned corners.
    fn new(frames: Range<usize>, step: f64, tokens: Range<usize>) -> Self {
        let (begin, last) = (2 * tokens.start, 2 * tokens.end - 1);
        let mut grid = Grid {
            left: Vec::with_capacity(frames.len()),
            right: Vec::with_capacity(frames.len()),
            part: Vec::with_capacity(frames.len()),
        };
        for frame in frames {
            let at = ((frame as f64 + 0.5) * step - 0.5).clamp(begin as f64, last as f64);
            let left = at as usize;
            grid.left.push((left - begin) as i64);
            grid.right.push(((left + 1).min(last) - begin) as i64);
            grid.part.push((at - left as f64) as f32);
        }
        grid
    }

    fn len(&self) -> usize {
        self.left.len()
    }
}

/// Frames of a sentence, each `channels` values, one after the other. (The graphs have them channel after channel.)
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frames {
    channels: usize,
    values: Vec<f32>,
}

impl Frames {
    fn none(channels: usize) -> Self {
        Frames {
            channels,
            values: Vec::new(),
        }
    }

    /// The first `count` frames of a graph's (channels, wide).
    fn from_graph(values: &[f32], channels: usize, count: usize) -> Self {
        let wide = values.len() / channels.max(1);
        let mut frames = Frames::none(channels);
        frames.values.reserve(channels * count);
        for frame in 0..count {
            frames.values.extend((0..channels).map(|c| values[c * wide + frame]));
        }
        frames
    }

    /// The frames `part` as a graph wants them, (channels, wide), with nothing after them.
    fn for_graph(&self, part: Range<usize>, wide: usize) -> Vec<f32> {
        let mut values = vec![0f32; self.channels * wide];
        for (at, frame) in part.enumerate() {
            for (c, &value) in self.frame(frame).iter().enumerate() {
                values[c * wide + at] = value;
            }
        }
        values
    }

    fn count(&self) -> usize {
        self.values.len() / self.channels.max(1)
    }

    fn frame(&self, at: usize) -> &[f32] {
        &self.values[at * self.channels..(at + 1) * self.channels]
    }
}

/// `count` ones, and zeros up to `wide`: where something real is.
fn ones(count: usize, wide: usize) -> Vec<f32> {
    let mut real = vec![1f32; count];
    real.resize(wide, 0.0);
    real
}

/// The decoder's two halves. A trait, so that a test can follow the frames without a model.
pub(crate) trait Halves {
    /// The frames that `grid` asks for, of a sentence or a stretch of one with these `tokens`, one of `noise` in each.
    fn frames(&mut self, said: &Sentence, tokens: &[i64], grid: &Grid, noise: &Frames) -> Result<Frames>;
    /// The sound of `wanted`, some of the `frames` of a sentence. The ones around them are read as well.
    fn sound(&mut self, said: &Sentence, frames: &Frames, wanted: Range<usize>, stop: &Stop) -> Result<Vec<f32>>;
}

pub(crate) struct Decoder {
    graphs: Graphs,
    /// Whether the graphs get lengths that come again.
    fixed: bool,
}

enum Graphs {
    /// Format 2.
    One(Session),
    Two {
        // One copy of the weights. DirectML may rebuild when a sentence needs a different room, but keeping
        // a session per room would also keep a full set of weights per room on the card beside the game.
        frames: Session,
        sound: Session,
    },
}

fn check_numbers(audio: &[f32]) -> Result<()> {
    if audio.iter().any(|s| !s.is_finite()) {
        return Err(Error::Runtime("the decoder gave values that are not numbers".into()));
    }
    Ok(())
}

fn fits_not(graph: &str) -> Error {
    Error::Format(format!("{graph} does not fit sovits-onnx.json: export the model again"))
}

/// Check every axis before interpreting channel-major data or cutting a window into samples.
fn check_shape(graph: &str, shape: &[i64], channels: usize, width: usize) -> Result<()> {
    if shape != [1, channels as i64, width as i64] {
        return Err(fits_not(graph));
    }
    Ok(())
}

impl Decoder {
    /// The decoder of a folder on one device. Format 2 always gets the sentence's own lengths.
    pub(crate) fn load(
        folder: &Path,
        env: &Environment,
        device: Device,
        opts: &EngineOptions,
        cfg: &SovitsConfig,
    ) -> Result<Self> {
        let files = cfg.decoder_files(opts.fp16);
        let fixed = opts.padded_decoder && files.len() == 2;
        let open =
            |graph: &str, sizes: &[(&str, i64)]| session_with(env, &folder.join(graph), device, opts.threads, sizes);
        let graphs = match files.as_slice() {
            [frames, sound] => {
                let window = [("F", WINDOW as i64)];
                Graphs::Two {
                    frames: open(frames, &[])?,
                    sound: open(sound, if fixed { &window } else { &[] })?,
                }
            }
            [whole] => Graphs::One(open(whole, &[])?),
            _ => return Err(Error::Format("unknown decoder layout".into())),
        };
        Ok(Decoder { graphs, fixed })
    }

    pub(crate) fn padded(&self) -> bool {
        self.fixed
    }

    /// Whether a sentence can be heard before it is whole ([`Early`]).
    pub(crate) fn can_be_early(&self) -> bool {
        matches!(self.graphs, Graphs::Two { .. })
    }

    /// A whole sentence, with the noise that `torch.manual_seed(seed)` would draw. With masked padding and a
    /// callback, completed windows go out immediately and only the last is returned. Every window has the
    /// context of the whole sentence. The caller can collect the identical samples without a callback.
    pub(crate) fn whole(
        &mut self,
        said: &Sentence,
        tokens: &[i64],
        stop: &Stop,
        emit: Option<&mut dyn FnMut(Vec<f32>)>,
    ) -> Result<Vec<f32>> {
        stop.check()?;
        said.check(tokens.len())?;
        let (channels, count) = (said.cfg.inter_channels, frames_for(tokens.len(), said.speed));
        let n = channels * count;
        let mut noise = torch_randn(said.seed, n.max(16)); // PyTorch draws fewer than 16 another way
        noise.truncate(n);
        match &mut self.graphs {
            Graphs::One(graph) => in_one_graph(graph, said, tokens, &noise, count),
            Graphs::Two { .. } => {
                let step = 2.0 * tokens.len() as f64 / count as f64;
                let grid = Grid::new(0..count, step, 0..tokens.len());
                let frames = self.frames(said, tokens, &grid, &Frames::from_graph(&noise, channels, count))?;
                self.sound_windows(said, &frames, 0..count, stop, emit)
            }
        }
    }
}

/// Format 2's decoder.
fn in_one_graph(
    graph: &mut Session,
    said: &Sentence,
    tokens: &[i64],
    noise: &[f32],
    frames: usize,
) -> Result<Vec<f32>> {
    let outputs = graph.run(ort::inputs![
        "codes" => TensorRef::from_array_view(([1, tokens.len()], tokens))?,
        "phones" => TensorRef::from_array_view(([1, said.phones.len()], said.phones))?,
        "ge" => TensorRef::from_array_view(([1, said.ge.len(), 1], said.ge))?,
        "noise" => TensorRef::from_array_view(([1, said.cfg.inter_channels, frames], noise))?,
        "noise_scale" => Tensor::from_array(((), vec![said.cfg.noise_scale]))?,
    ])?;
    let (shape, audio) = output(&outputs, "audio")?;
    check_shape("vits.onnx", shape, 1, frames * said.cfg.hop_length)?;
    check_numbers(audio)?;
    // Keep the original post-processing for older exports.
    let mut audio = audio.to_vec();
    let peak = audio.iter().fold(0f32, |m, &s| m.max(s.abs()));
    if peak > 1.0 {
        audio.iter_mut().for_each(|s| *s /= peak);
    }
    Ok(audio)
}

impl Halves for Decoder {
    fn frames(&mut self, said: &Sentence, tokens: &[i64], grid: &Grid, noise: &Frames) -> Result<Frames> {
        let Graphs::Two { frames, .. } = &mut self.graphs else {
            return Err(fits_not("vits.onnx"));
        };
        let real = [tokens.len(), said.phones.len(), grid.len()];
        let lengths = if self.fixed {
            room_for(real[0], real[1], said.speed).filter(|room| room[2] >= real[2])
        } else {
            None
        };
        let [t, n, l] = lengths.unwrap_or(real);
        let fill = |values: &[i64], wide: usize| {
            let mut filled = values.to_vec();
            filled.resize(wide, 0);
            filled
        };
        let mut part = grid.part.clone();
        part.resize(l, 0.0);
        let channels = said.cfg.inter_channels;
        let outputs = frames.run(ort::inputs![
            "codes" => Tensor::from_array(([1, t], fill(tokens, t)))?,
            "phones" => Tensor::from_array(([1, n], fill(said.phones, n)))?,
            "ge" => TensorRef::from_array_view(([1, said.ge.len(), 1], said.ge))?,
            "noise" => Tensor::from_array(([1, channels, l], noise.for_graph(0..real[2], l)))?,
            "noise_scale" => Tensor::from_array(((), vec![said.cfg.noise_scale]))?,
            "codes_real" => Tensor::from_array(([1, 1, t], ones(real[0], t)))?,
            "phones_real" => Tensor::from_array(([1, 1, n], ones(real[1], n)))?,
            "frames_real" => Tensor::from_array(([1, 1, l], ones(real[2], l)))?,
            "left" => Tensor::from_array(([l], fill(&grid.left, l)))?,
            "right" => Tensor::from_array(([l], fill(&grid.right, l)))?,
            "part" => Tensor::from_array(([1, 1, l], part))?,
        ])?;
        let (shape, made) = output(&outputs, "latent")?;
        check_shape("vits_latent.onnx", shape, channels, l)?;
        let frames = Frames::from_graph(made, channels, real[2]);
        check_numbers(&frames.values)?;
        Ok(frames)
    }

    fn sound(&mut self, said: &Sentence, frames: &Frames, wanted: Range<usize>, stop: &Stop) -> Result<Vec<f32>> {
        self.sound_windows(said, frames, wanted, stop, None)
    }
}

impl Decoder {
    fn sound_windows(
        &mut self,
        said: &Sentence,
        frames: &Frames,
        wanted: Range<usize>,
        stop: &Stop,
        mut emit: Option<&mut dyn FnMut(Vec<f32>)>,
    ) -> Result<Vec<f32>> {
        let Graphs::Two { sound, .. } = &mut self.graphs else {
            return Err(fits_not("vits.onnx"));
        };
        let each = said.cfg.hop_length;
        let end = wanted.end;
        let mut audio = Vec::new();
        for (read, new) in windows(wanted, frames.count(), self.fixed.then_some(WINDOW)) {
            stop.check()?;
            let wide = if self.fixed { WINDOW } else { read.len() };
            let outputs = sound.run(ort::inputs![
                "latent" => Tensor::from_array(([1, frames.channels, wide], frames.for_graph(read.clone(), wide)))?,
                "ge" => TensorRef::from_array_view(([1, said.ge.len(), 1], said.ge))?,
                "frames_real" => Tensor::from_array(([1, 1, wide], ones(read.len(), wide)))?,
            ])?;
            let (shape, made) = output(&outputs, "audio")?;
            check_shape("vits_sound.onnx", shape, 1, wide * each)?;
            let samples = &made[(new.start - read.start) * each..(new.end - read.start) * each];
            stop.check()?;
            // Format 3 ends in tanh times a binary mask. No later window can require rescaling this one.
            // Refuse a broken graph before handing the window to the player.
            check_window(samples)?;
            if new.end < end
                && let Some(send) = &mut emit
            {
                send(samples.to_vec());
            } else {
                audio.extend_from_slice(samples);
            }
        }
        Ok(audio)
    }
}

fn check_window(samples: &[f32]) -> Result<()> {
    if samples.iter().any(|s| !(-1.0..=1.0).contains(s)) {
        return Err(Error::Runtime("the sound graph gave invalid samples".into()));
    }
    Ok(())
}

/// How the sound of `wanted` is made out of `all` frames: which to read each time, no more than `most`, and which of
/// those have all the frames beside them that they need, or the sentence's own end there.
fn windows(wanted: Range<usize>, all: usize, most: Option<usize>) -> Vec<(Range<usize>, Range<usize>)> {
    let end = all.min(wanted.end + LEAD);
    let (mut out, mut at) = (Vec::new(), wanted.start);
    while at < wanted.end {
        let from = at.saturating_sub(LEAD);
        let to = most.map_or(end, |most| end.min(from + most));
        let upto = if to == end { wanted.end } else { to - LEAD };
        out.push((from..to, at..upto));
        at = upto;
    }
    out
}

/// A sentence's sound while its tokens are still being made: that of its first [`FIRST`] tokens, then of [`NEXT`] more
/// at a time.
///
/// Each time, the tokens before go through the decoder once more, together with the new ones and a few that follow, on
/// the sentence's own frames and with the noise those frames have. The decoder then makes nearly the same of a frame as
/// the time before, and the last [`BLEND`] frames go over from the one to the other. The sound follows at a distance: a
/// frame is heard once every frame that its sound comes from is settled.
pub(crate) struct Early<'a> {
    said: Sentence<'a>,
    draws: TorchRng,
    noise: Frames,
    /// The sentence's frames so far, its first `tokens` tokens'.
    frames: Frames,
    tokens: usize,
    /// How many frames have been heard.
    heard: usize,
}

impl<'a> Early<'a> {
    pub(crate) fn new(said: Sentence<'a>) -> Self {
        let channels = said.cfg.inter_channels;
        Early {
            said,
            draws: TorchRng::new(said.seed),
            noise: Frames::none(channels),
            frames: Frames::none(channels),
            tokens: 0,
            heard: 0,
        }
    }

    /// Whether there has been a piece. Without one the sentence is made whole.
    pub(crate) fn begun(&self) -> bool {
        self.tokens > 0
    }

    /// The part of this piece that the *next* pass will blend, in samples from the
    /// beginning of the sentence. The generator holds back its neighbours as well.
    pub(crate) fn pending_blend(&self) -> std::ops::Range<usize> {
        let end = self.frames.count();
        let hop = self.said.cfg.hop_length;
        end.saturating_sub(BLEND) * hop..end * hop
    }

    /// The next piece, once `made`, the sentence's tokens so far, are enough for it.
    pub(crate) fn next(&mut self, decoder: &mut impl Halves, made: &[i64], stop: &Stop) -> Result<Option<Vec<f32>>> {
        let upto = if self.begun() { self.tokens + NEXT } else { FIRST };
        if made.len() < upto + AHEAD {
            return Ok(None);
        }
        stop.check()?;
        self.settle(decoder, &made[..upto + AHEAD], Some(upto))?;
        let settled = self.frames.count().saturating_sub(BLEND + LEAD).max(self.heard);
        let sound = decoder.sound(&self.said, &self.frames, self.heard..settled, stop)?;
        stop.check()?;
        self.heard = settled;
        Ok(Some(sound))
    }

    /// The last piece, of a sentence that ends with its `made` tokens.
    pub(crate) fn rest(mut self, decoder: &mut impl Halves, made: &[i64], stop: &Stop) -> Result<Vec<f32>> {
        stop.check()?;
        self.settle(decoder, made, None)?;
        decoder.sound(&self.said, &self.frames, self.heard..self.frames.count(), stop)
    }

    /// Adds the frames of the tokens up to `upto` (of all, where the sentence ends), made with every one of `made`.
    fn settle(&mut self, decoder: &mut impl Halves, made: &[i64], upto: Option<usize>) -> Result<()> {
        self.said.check(made.len())?;
        let speed = as_written(self.said.speed);
        let place = |tokens: usize| 2.0 * tokens as f64 / speed;
        let from = made.len().saturating_sub(ROOMS[0].0);
        let start = place(from).ceil() as usize;
        let (end, keep) = match upto {
            Some(upto) => (place(made.len()) as usize, place(upto) as usize),
            None => {
                let all = frames_for(made.len(), self.said.speed);
                (all, all)
            }
        };
        let channels = self.noise.channels;
        while self.noise.count() < end {
            let mut frame = self.draws.randn(channels.max(16));
            frame.truncate(channels);
            self.noise.values.extend(frame);
        }
        let noise = Frames {
            channels,
            values: self.noise.values[start * channels..end * channels].to_vec(),
        };
        let grid = Grid::new(start..end, speed, from..made.len());
        let new = decoder.frames(&self.said, &made[from..], &grid, &noise)?;
        let had = self.frames.count();
        let over = BLEND.min(had);
        for i in 0..over {
            let (share, frame) = ((i as f32 + 0.5) / over as f32, had - over + i);
            let old = &mut self.frames.values[frame * channels..(frame + 1) * channels];
            for (old, new) in old.iter_mut().zip(new.frame(frame - start)) {
                *old += (new - *old) * share;
            }
        }
        for frame in had..keep {
            self.frames.values.extend_from_slice(new.frame(frame - start));
        }
        self.tokens = upto.unwrap_or(made.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::v2pro;

    #[test]
    fn frames_follow_upstreams_interpolation() {
        assert_eq!(frames_for(50, 1.0), 100);
        // Python: int(100 / 0.95) + 1, int(114 / 0.95) + 1 (exactly 120 in between), int(200 / 1.1) + 1.
        assert_eq!(frames_for(50, 0.95), 106);
        assert_eq!(frames_for(57, 0.95), 121);
        assert_eq!(frames_for(100, 1.1), 182);
    }

    #[test]
    fn a_grid_stretches_as_pytorch_does() {
        // F.interpolate(torch.arange(4.).view(1, 1, 4), size=5, mode="linear", align_corners=False)
        let grid = Grid::new(0..5, 4.0 / 5.0, 0..2);
        let values: Vec<f32> = (0..5)
            .map(|i| grid.left[i] as f32 * (1.0 - grid.part[i]) + grid.right[i] as f32 * grid.part[i])
            .collect();
        for (got, want) in values.iter().zip([0.0, 0.7, 1.5, 2.3, 3.0]) {
            assert!((got - want).abs() < 1e-6, "{values:?}");
        }
        // At its own length nothing moves, and nothing is read past the end.
        let same = Grid::new(0..4, 1.0, 0..2);
        assert_eq!((&same.left[..], &same.part[..]), (&[0, 1, 2, 3][..], &[0.0; 4][..]));
        assert_eq!(same.right, [1, 2, 3, 3]);
        // A stretch from its middle: the same places, counted from its first token.
        let (all, late) = (Grid::new(0..210, 0.95, 0..100), Grid::new(150..210, 0.95, 70..100));
        for i in 0..60 {
            assert_eq!(all.left[150 + i], late.left[i] + 140);
            assert_eq!(
                (all.right[150 + i], all.part[150 + i]),
                (late.right[i] + 140, late.part[i])
            );
        }
    }

    #[test]
    fn a_card_gets_the_shortest_room_that_holds_a_sentence() {
        assert_eq!(room_for(1, 1, 0.95), Some([128, 128, 321]));
        assert_eq!(room_for(128, 128, 2.0), Some([128, 128, 321]));
        assert_eq!(room_for(129, 20, 0.8), Some([256, 128, 641]));
        assert_eq!(room_for(20, 129, 0.95), Some([512, 256, 1281]));
        assert_eq!(room_for(128, 1, 0.79), Some([128, 128, 513]));
        assert!(room_for(513, 1, 1.0).is_none() && room_for(1, 257, 1.0).is_none());
        // Every sentence that has a room has its frames in it too.
        for speed in [0.5, 0.6, 0.79, 0.8, 0.95, 1.0, 1.3, 2.0] {
            for tokens in 1..=512 {
                let room = room_for(tokens, 1, speed).unwrap();
                assert!(frames_for(tokens, speed) <= room[2], "{tokens} tokens at {speed}");
            }
        }
    }

    #[test]
    fn frames_turn_round_for_a_graph_and_back() {
        let graph = [1.0, 2.0, 3.0, 9.0, 4.0, 5.0, 6.0, 9.0]; // two channels of three frames, and room for a fourth
        let frames = Frames::from_graph(&graph, 2, 3);
        assert_eq!((frames.count(), frames.frame(1)), (3, &[2.0, 5.0][..]));
        assert_eq!(frames.for_graph(0..3, 4), [1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0]);
        assert_eq!(frames.for_graph(1..3, 2), [2.0, 3.0, 5.0, 6.0]);
    }

    #[test]
    fn a_graph_with_transposed_channels_or_a_different_hop_is_refused() {
        assert!(check_shape("latent", &[1, 192, 321], 192, 321).is_ok());
        for shape in [&[1, 321, 192][..], &[192, 321], &[1, 1, 192 * 321]] {
            assert!(check_shape("latent", shape, 192, 321).is_err());
        }
        assert!(check_shape("audio", &[1, 1, 128 * 320], 1, 128 * 640).is_err());
        assert!(check_numbers(&[0.0, f32::INFINITY]).is_err());
        assert!(check_numbers(&[f32::NAN, 0.0]).is_err());
        assert!(check_window(&[-1.0, 0.0, 1.0]).is_ok());
        for invalid in [f32::NAN, f32::INFINITY, 1.0001, -1.01] {
            assert!(check_window(&[0.0, invalid]).is_err());
        }
    }

    #[test]
    fn cancellation_before_a_piece_skips_its_graph_calls() {
        let cfg = v2pro();
        let said = Sentence {
            cfg: &cfg,
            ge: &[0.0],
            phones: &[1],
            speed: 0.95,
            seed: 10,
        };
        let stop = Stop::new();
        stop.stop();
        let (mut decoder, mut early) = (Follow::default(), Early::new(said));
        let tokens = [7; FIRST + AHEAD];
        assert!(matches!(early.next(&mut decoder, &tokens, &stop), Err(Error::Stopped)));
        assert!(matches!(early.rest(&mut decoder, &tokens, &stop), Err(Error::Stopped)));
        assert!(decoder.tokens.is_empty());
    }

    #[test]
    fn windows_give_every_frame_its_neighbours() {
        for all in [1usize, 9, 100, WINDOW - LEAD, WINDOW - LEAD + 1, 128, 129, 263, 1000] {
            for wanted in [0..all, 0..all.div_ceil(2), all / 3..all, all / 2..all / 2] {
                for most in [None, Some(WINDOW)] {
                    let mut next = wanted.start;
                    for (read, new) in windows(wanted.clone(), all, most) {
                        assert_eq!(new.start, next, "{wanted:?} of {all}");
                        assert!(new.end > new.start && read.len() <= most.unwrap_or(all));
                        assert_eq!(read.start, new.start.saturating_sub(LEAD));
                        assert!(
                            read.end == all || read.end >= new.end + LEAD,
                            "{read:?} for {new:?} of {all}"
                        );
                        next = new.end;
                    }
                    assert_eq!(next, wanted.end);
                }
            }
        }
        assert_eq!(windows(0..263, 263, Some(128)).len(), 3);
    }

    /// A decoder whose frame is its own place in the sentence, as its token and its noise say it, and whose sound is
    /// the frame. It keeps what it was asked.
    #[derive(Default)]
    struct Follow {
        tokens: Vec<usize>,
        frames: Vec<usize>,
    }

    impl Halves for Follow {
        fn frames(&mut self, said: &Sentence, tokens: &[i64], grid: &Grid, noise: &Frames) -> Result<Frames> {
            assert_eq!(noise.count(), grid.len());
            assert!(tokens.len() <= ROOMS[0].0);
            let room = room_for(tokens.len(), said.phones.len(), said.speed).unwrap();
            assert!(grid.len() <= room[2], "{} frames in {room:?}", grid.len());
            self.tokens.push(tokens.len());
            self.frames.push(grid.len());
            let content = |at: i64| 2.0 * tokens[at as usize / 2] as f32 + (at % 2) as f32;
            let place = |i: usize| content(grid.left[i]) * (1.0 - grid.part[i]) + content(grid.right[i]) * grid.part[i];
            Ok(Frames {
                channels: 2,
                values: (0..grid.len()).flat_map(|i| [place(i), noise.frame(i)[0]]).collect(),
            })
        }

        fn sound(&mut self, _: &Sentence, frames: &Frames, wanted: Range<usize>, _: &Stop) -> Result<Vec<f32>> {
            Ok(wanted.flat_map(|frame| frames.frame(frame).to_vec()).collect())
        }
    }

    /// The places and the noise of a sentence's frames, and how many pieces it came in. The tokens are their numbers.
    fn in_pieces(tokens: usize, speed: f32) -> (Vec<f32>, usize) {
        let cfg = SovitsConfig {
            inter_channels: 2,
            ..v2pro()
        };
        let said = Sentence {
            cfg: &cfg,
            ge: &[0.0],
            phones: &[1, 2, 3],
            speed,
            seed: 7,
        };
        let made: Vec<i64> = (0..tokens as i64).collect();
        let (mut decoder, mut early, mut out, mut count) = (Follow::default(), Early::new(said), Vec::new(), 1);
        for so_far in 1..=tokens {
            if let Some(piece) = early.next(&mut decoder, &made[..so_far], &Stop::new()).unwrap() {
                // A piece's sound is of frames that no later piece changes.
                assert!(!piece.is_empty());
                out.extend(piece);
                count += 1;
            }
        }
        out.extend(early.rest(&mut decoder, &made, &Stop::new()).unwrap());
        (out, count)
    }

    #[test]
    fn a_sentence_in_pieces_has_every_frame_once_and_in_its_place() {
        for speed in [0.5, 0.8, 0.95, 1.0, 1.1, 2.0] {
            for (tokens, pieces) in [(31, 1), (32, 2), (79, 2), (80, 3), (136, 4), (500, 11)] {
                let (out, count) = in_pieces(tokens, speed);
                let what = format!("{tokens} tokens at {speed}");
                assert_eq!(count, pieces, "{what}");
                assert_eq!(out.len(), 2 * frames_for(tokens, speed), "{what}");
                let mut draws = TorchRng::new(7);
                for (frame, got) in out.chunks(2).enumerate() {
                    let last = (2 * tokens - 1) as f64;
                    let want = ((frame as f64 + 0.5) * as_written(speed) - 0.5).clamp(0.0, last) as f32;
                    assert!(
                        (got[0] - want).abs() < 1e-3,
                        "{what}, frame {frame}: {} not {want}",
                        got[0]
                    );
                    let noise = draws.randn(16)[0];
                    assert!((got[1] - noise).abs() < 1e-5, "{what}, frame {frame}: another noise");
                }
            }
        }
    }

    #[test]
    fn a_piece_goes_over_into_the_next() {
        /// Every time it is asked, all its frames are one more than the time before.
        struct Steps(f32);
        impl Halves for Steps {
            fn frames(&mut self, _: &Sentence, _: &[i64], grid: &Grid, _: &Frames) -> Result<Frames> {
                self.0 += 1.0;
                Ok(Frames {
                    channels: 1,
                    values: vec![self.0; grid.len()],
                })
            }
            fn sound(&mut self, _: &Sentence, frames: &Frames, wanted: Range<usize>, _: &Stop) -> Result<Vec<f32>> {
                Ok(frames.values[wanted].to_vec())
            }
        }
        let cfg = SovitsConfig {
            inter_channels: 1,
            ..v2pro()
        };
        let said = Sentence {
            cfg: &cfg,
            ge: &[0.0],
            phones: &[1],
            speed: 1.0,
            seed: 1,
        };
        let made = [0i64; 60];
        let (mut decoder, mut early) = (Steps(0.0), Early::new(said));
        assert!(!early.begun() && early.next(&mut decoder, &made[..31], &Stop::new()).unwrap().is_none());
        let first = early.next(&mut decoder, &made[..32], &Stop::new()).unwrap().unwrap();
        // 24 tokens are 48 frames: the last 8 may still change, and the 11 before those are read with them.
        assert!(early.begun() && first == vec![1.0; 48 - BLEND - LEAD]);
        assert_eq!(early.pending_blend(), 40 * cfg.hop_length..48 * cfg.hop_length);
        let rest = early.rest(&mut decoder, &made, &Stop::new()).unwrap();
        assert_eq!(rest.len(), 120 - first.len());
        assert!(rest[..LEAD].iter().all(|&v| v == 1.0) && rest[LEAD + BLEND..].iter().all(|&v| v == 2.0));
        let steps: Vec<f32> = rest[LEAD - 1..=LEAD + BLEND].windows(2).map(|w| w[1] - w[0]).collect();
        assert!(steps.iter().all(|&step| step > 0.05 && step < 0.13), "{steps:?}");
    }

    #[test]
    fn a_sentence_without_a_token_or_at_no_speed_is_refused() {
        let cfg = v2pro();
        let said = |speed, phones| Sentence {
            cfg: &cfg,
            ge: &[0.0],
            phones,
            speed,
            seed: 1,
        };
        assert!(said(0.95, &[1]).check(1).is_ok());
        assert!(said(0.95, &[1]).check(0).is_err() && said(0.95, &[]).check(1).is_err());
        assert!(said(0.49, &[1]).check(1).is_err() && said(f32::NAN, &[1]).check(1).is_err());
    }
}
