"""GPT-SoVITS v2 Pro's inference networks in plain PyTorch, for the ONNX export (`tools/export_sovits_onnx.py`).

Written for this repository: only the paths inference takes, sized by the checkpoint's own config and named by the
checkpoint's own tensors, so `load_exact` (a strict load) proves that every tensor the networks need is there and that
none is left over. Nothing here imports GPT-SoVITS; the export needs its weights, not its code.

- `Gpt`: the text-to-semantic model, a post-norm transformer over the phonemes and the semantic tokens.
- `Sovits`: the decoder (a VITS text encoder with cross-attention to the phonemes, a coupling flow run backwards, and
  a HiFi-GAN generator), whole or cut in two before the generator, and the parts that read a reference clip (the quantizer and the style encoder).
- `SpeakerNet`: ERes2NetV2 up to the features v2 Pro takes its speaker embedding from.

The designs are GPT-SoVITS's (RVC-Boss, MIT), VITS's and HiFi-GAN's (MIT) and 3D-Speaker's ERes2NetV2 (Apache-2.0).
One line at a time: every tensor has a batch of 1. A line may be given more room than it needs, so that a graphics
card meets the same shapes again: `real` is then 1 where the line is and 0 past its end, and what is past the end
changes none of it (`only`, `Attention`). Without `real` everything is the line.
"""

from __future__ import annotations

import io
import copy
import math
from pathlib import Path

import torch
from torch import nn
from torch.nn import functional as F

# ---------------------------------------------------------------------------------------------------------------
# Checkpoints


class HParams:
    """Stands in for GPT-SoVITS's `utils.HParams`, a bag of settings that fine-tuned SoVITS weights carry."""


def _plain(value):
    """`HParams` (and dicts of them) as plain dicts."""
    if isinstance(value, HParams):
        value = vars(value)
    if isinstance(value, dict):
        return {k: _plain(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_plain(v) for v in value]
    return value


def load_checkpoint(path: Path) -> dict:
    """A GPT `.ckpt` or SoVITS `.pth` as {"weight", "config", "info"}, with `weights_only=True`: no code pickled into
    the file runs. GPT-SoVITS writes a version over the first two bytes of a SoVITS file (the zip's "PK"): they are put
    back here."""
    data = b"PK" + Path(path).read_bytes()[2:]
    with torch.serialization.safe_globals([(HParams, "utils.HParams")]):
        ckpt = torch.load(io.BytesIO(data), map_location="cpu", weights_only=True)
    if not isinstance(ckpt, dict) or "weight" not in ckpt or "config" not in ckpt:
        raise ValueError(f"{path} is not a GPT-SoVITS checkpoint for inference (no weight and config in it)")
    return {"weight": dict(ckpt["weight"]), "config": _plain(ckpt["config"]), "info": str(ckpt.get("info", ""))}


def fold_weight_norm(tensors: dict) -> dict:
    """Weight-normalised layers as plain weights: `weight = g * v / |v|`, the norm over all but the first axis."""
    out = {}
    for name, t in tensors.items():
        if name.endswith(".weight_v"):
            g = tensors[name[:-1] + "g"].float()
            v = t.float()
            out[name[: -len("_v")]] = v * (g / v.flatten(1).norm(dim=1).view(-1, *[1] * (v.dim() - 1)))
        elif not name.endswith(".weight_g"):
            out[name] = t.float()
    return out


def load_exact(module: nn.Module, tensors: dict, training_only: tuple[str, ...] = ()) -> nn.Module:
    """Loads `tensors` with nothing missing, nothing left over and no shape bent, bar the `training_only` names."""
    kept = {k: v for k, v in fold_weight_norm(tensors).items() if not k.startswith(training_only)}
    module.load_state_dict(kept, strict=True)
    return module.eval().requires_grad_(False)


# ---------------------------------------------------------------------------------------------------------------
# The GPT


class GptLayer(nn.Module):
    """One layer: attention, then the feed-forward, each followed by its norm. Keys and values are
    (1, heads, positions, head size)."""

    def __init__(self, width: int, heads: int, inner: int):
        super().__init__()
        self.width, self.heads, self.head = width, heads, width // heads
        self.qkv = nn.Linear(width, 3 * width)
        self.out = nn.Linear(width, width)
        self.up, self.down = nn.Linear(width, inner), nn.Linear(inner, width)
        self.norm1, self.norm2 = nn.LayerNorm(width), nn.LayerNorm(width)

    def split(self, x):
        """The queries, keys and values of new positions."""
        return (t.reshape(1, -1, self.heads, self.head).transpose(1, 2) for t in self.qkv(x).split(self.width, dim=-1))

    def rest(self, x, scores, hidden, v):
        """The layer after its scores (1, heads, new, seen); `hidden` marks what each new position may not see."""
        scores = (scores * (1.0 / math.sqrt(self.head))).masked_fill(hidden, float("-inf"))
        a = torch.matmul(torch.softmax(scores, dim=-1), v)
        x = self.norm1(x + self.out(a.transpose(1, 2).reshape(1, -1, self.width)))
        return self.norm2(x + self.down(torch.relu(self.up(x))))

    def forward(self, x, hidden, k_past, v_past):
        """New positions after the cached ones."""
        q, k, v = self.split(x)
        k, v = torch.cat([k_past, k], dim=2), torch.cat([v_past, v], dim=2)
        return self.rest(x, torch.matmul(q, k.transpose(2, 3)), hidden, v), k, v

    def start(self, x, hidden):
        """Every position of a line's start, with nothing cached."""
        q, k, v = self.split(x)
        return self.rest(x, torch.matmul(q, k.transpose(2, 3)), hidden, v), k, v

    def step(self, x, hidden, place, k_cache, v_cache):
        """One new position, written into caches of a fixed length at `place` (1, heads, 1, head size)."""
        q, k, v = self.split(x)
        k, v = k_cache.scatter(2, place, k), v_cache.scatter(2, place, v)
        # The other way round than above, so that the long cache is not turned over for one position.
        return self.rest(x, torch.matmul(k, q.transpose(2, 3)).transpose(2, 3), hidden, v), k, v


def sinusoids(positions: int, width: int) -> torch.Tensor:
    """The sine and cosine table both position embeddings scale: (1, positions, width)."""
    at = torch.arange(positions, dtype=torch.float32).unsqueeze(1)
    rate = torch.exp(torch.arange(0, width, 2, dtype=torch.float32) * -(math.log(10000.0) / width))
    table = torch.zeros(positions, width)
    table[:, 0::2], table[:, 1::2] = torch.sin(at * rate), torch.cos(at * rate)
    return table.unsqueeze(0)


class Gpt(nn.Module):
    """Phonemes and the clip's semantic tokens in, the next token's logits out.

    English only: GPT-SoVITS feeds zeros for BERT features of English text, so of `bert_proj` only the bias remains
    and BERT itself is not needed.
    """

    # The table's length (GPT-SoVITS builds 4000 too): prompt and line stay far below it.
    POSITIONS = 4000

    def __init__(self, config: dict):
        super().__init__()
        m = config["model"]
        width, heads = m["hidden_dim"], m["head"]
        if m["embedding_dim"] != width or m["EOS"] != m["vocab_size"] - 1:
            raise ValueError(f"an unknown GPT layout: {m}")
        self.eos, self.vocab, self.width, self.heads = m["EOS"], m["vocab_size"], width, heads
        self.phoneme_vocab = m["phoneme_vocab_size"]
        self.max_sec = config["data"]["max_sec"]
        self.text = nn.Embedding(m["phoneme_vocab_size"], width)
        self.no_bert = nn.Parameter(torch.zeros(width))
        self.audio = nn.Embedding(m["vocab_size"], width)
        self.text_alpha, self.audio_alpha = nn.Parameter(torch.ones(1)), nn.Parameter(torch.ones(1))
        self.register_buffer("table", sinusoids(self.POSITIONS, width), persistent=False)
        self.layers = nn.ModuleList(GptLayer(width, heads, 4 * width) for _ in range(m["n_layer"]))
        self.predict = nn.Linear(width, m["vocab_size"], bias=False)

    @classmethod
    def from_checkpoint(cls, ckpt: dict) -> "Gpt":
        names = {
            "bert_proj.bias": "no_bert", "ar_text_embedding.word_embeddings.weight": "text.weight",
            "ar_text_position.alpha": "text_alpha", "ar_audio_embedding.word_embeddings.weight": "audio.weight",
            "ar_audio_position.alpha": "audio_alpha", "ar_predict_layer.weight": "predict.weight",
        }
        parts = {"self_attn.in_proj_": "qkv.", "self_attn.out_proj.": "out.", "linear1.": "up.", "linear2.": "down."}
        tensors = {}
        for name, t in ckpt["weight"].items():
            name = name.removeprefix("model.")
            if name == "bert_proj.weight":
                continue  # multiplied by zeros for English
            if name.startswith("h.layers."):
                name = "layers." + name.removeprefix("h.layers.")
                for old, new in parts.items():
                    name = name.replace(old, new)
            tensors[names.get(name, name)] = t
        return load_exact(cls(ckpt["config"]), tensors)

    def halved(self) -> "Gpt":
        """A copy in half precision whose last layer, and so the logits, stays in full: the sampler tells close tokens
        apart, and half precision has only three digits for them."""
        half = copy.deepcopy(self).half()
        half.predict.float()
        return half

    def logits(self, x):
        return self.predict(x.to(self.predict.weight.dtype))

    def empty(self):
        """The caches before the first call."""
        return [torch.zeros(1, self.heads, 0, self.width // self.heads) for _ in self.layers]

    def forward(self, phones, tokens, start, keys, values):
        """The logits after the last new position, and the caches with the new positions added.

        The first call takes the clip's then the line's phonemes (1, N) and the clip's semantic tokens (1, P) with
        `start` 0 and empty caches. Each later call takes no phonemes (1, 0) and the last token (1, 1), with `start`
        (1) its place among the semantic tokens.
        """
        x = self.text(phones) + self.no_bert
        n = x.shape[1]
        x = x + self.text_alpha * self.table[:, :n]
        y = self.audio(tokens)
        y = y + self.audio_alpha * self.table.index_select(1, start + torch.arange(y.shape[1]))
        x = torch.cat([x, y], dim=1)
        # Phonemes see every phoneme and no token; tokens see everything up to themselves. Cached positions count
        # below zero here, so everything new sees them.
        new, past = x.shape[1], keys[0].shape[2]
        row, col = torch.arange(new).unsqueeze(1), torch.arange(past + new).unsqueeze(0) - past
        hidden = (col >= n) & ((row < n) | (col > row))
        k_out, v_out = [], []
        for layer, k, v in zip(self.layers, keys, values):
            x, k, v = layer(x, hidden, k, v)
            k_out.append(k)
            v_out.append(v)
        return self.logits(x[:, -1]), k_out, v_out

    # The same network as two graphs, for devices that build their program again for every new shape. A cache has a
    # fixed number of places: the clip's tokens, then the phonemes, then the line's tokens as they come. The order is
    # free, since where a position stands is in its embedding, and this one lets the phonemes be padded: the padding's
    # places are the next to be written.

    def start(self, phones, real, tokens, room):
        """A line's first call: the logits, and caches of `room` (1) places.

        `phones` (1, N) are the clip's then the line's phonemes and then any padding, of which the first `real` (1)
        count; `tokens` (1, P) are the clip's semantic tokens.
        """
        y = self.audio(tokens)
        p = y.shape[1]
        y = y + self.audio_alpha * self.table[:, :p]
        x = self.text(phones) + self.no_bert
        n = x.shape[1]
        x = torch.cat([y, x + self.text_alpha * self.table[:, :n]], dim=1)
        # Everything sees every phoneme; tokens see those before them too.
        row, col = torch.arange(p + n).unsqueeze(1), torch.arange(p + n).unsqueeze(0)
        hidden = (col < p) & ((row >= p) | (col > row)) | (col >= p + real)
        keys, values = [], []
        for layer in self.layers:
            x, k, v = layer.start(x, hidden)
            rest = torch.zeros(1, self.heads, room - (p + n), self.width // self.heads, dtype=k.dtype)
            keys.append(torch.cat([k, rest], dim=2))
            values.append(torch.cat([v, rest], dim=2))
        return self.logits(x[:, p - 1]), keys, values

    def step(self, token, at, place, hidden, keys, values):
        """The logits after one more token, and the caches with it in them. No shape depends on anything.

        `token` (1, 1) is the last one, `at` (1) its place among the semantic tokens and `place` (1) its place in the
        caches (1, heads, room, head size); `hidden` (1, 1, 1, room) is true for every place after that one.
        """
        x = self.audio(token) + self.audio_alpha * self.table.index_select(1, at)
        # An index for every value written. Picked, not expanded: the exporter works out an expansion's size in the graph.
        place = place.index_select(0, torch.zeros(self.width, dtype=torch.long)).reshape(1, self.heads, 1, -1)
        k_out, v_out = [], []
        for layer, k, v in zip(self.layers, keys, values):
            x, k, v = layer.step(x, hidden, place, k, v)
            k_out.append(k)
            v_out.append(v)
        return self.logits(x[:, 0]), k_out, v_out


# ---------------------------------------------------------------------------------------------------------------
# The SoVITS decoder


def only(x, real):
    """What of `x` is the line: past its end a convolution then sees the zeros it sees past the end of a line alone."""
    return x if real is None else x * real


class ChannelNorm(nn.Module):
    """Layer norm over the channels of (1, channels, frames)."""

    def __init__(self, channels: int):
        super().__init__()
        self.gamma, self.beta = nn.Parameter(torch.ones(channels)), nn.Parameter(torch.zeros(channels))

    def forward(self, x):
        return F.layer_norm(x.transpose(1, 2), self.gamma.shape, self.gamma, self.beta, 1e-5).transpose(1, 2)


class Attention(nn.Module):
    """Attention over (1, channels, frames). With a `window`, learned embeddings for the frames up to `window` before
    and after are added to the keys and the values (Shaw et al., as VITS uses them). `real`, (1, 1, context), is 0 for
    what of the context nothing may attend to."""

    def __init__(self, channels: int, heads: int, window: int = 0):
        super().__init__()
        self.channels, self.heads, self.head, self.window = channels, heads, channels // heads, window
        self.conv_q, self.conv_k, self.conv_v, self.conv_o = (nn.Conv1d(channels, channels, 1) for _ in range(4))
        if window:
            self.emb_rel_k = nn.Parameter(torch.zeros(1, 2 * window + 1, self.head))
            self.emb_rel_v = nn.Parameter(torch.zeros(1, 2 * window + 1, self.head))

    def forward(self, x, context, real=None):
        q = self.conv_q(x).reshape(1, self.heads, self.head, -1).transpose(2, 3) * (1.0 / math.sqrt(self.head))
        k = self.conv_k(context).reshape(1, self.heads, self.head, -1)
        v = self.conv_v(context).reshape(1, self.heads, self.head, -1).transpose(2, 3)
        scores = torch.matmul(q, k)
        if self.window:
            w = self.window
            at = torch.arange(x.shape[2])
            # Column 0 and the last one are zeros: everything outside the window.
            near = F.pad(torch.matmul(q, self.emb_rel_k.unsqueeze(0).transpose(2, 3)), (1, 1))
            offset = (at.unsqueeze(0) - at.unsqueeze(1)).clamp(-w - 1, w + 1) + w + 1
            scores = scores + near.gather(3, offset.unsqueeze(0).unsqueeze(0).expand(1, self.heads, -1, -1))
        if real is not None:
            scores = scores + (real.unsqueeze(1) - 1) * 1e4  # within half precision, and nothing after the softmax
        p = torch.softmax(scores, dim=-1)
        y = torch.matmul(p, v)
        if self.window:
            # p at the offsets -w..w of each frame; zeros past the ends of the line.
            column = at.unsqueeze(1) + torch.arange(2 * w + 1).unsqueeze(0)
            local = F.pad(p, (w, w)).gather(3, column.unsqueeze(0).unsqueeze(0).expand(1, self.heads, -1, -1))
            y = y + torch.matmul(local, self.emb_rel_v.unsqueeze(0))
        return self.conv_o(y.transpose(2, 3).reshape(1, self.channels, -1))


class FeedForward(nn.Module):
    def __init__(self, channels: int, inner: int, kernel: int):
        super().__init__()
        if kernel % 2 == 0:
            raise ValueError("an even kernel would need uneven padding")
        self.conv_1 = nn.Conv1d(channels, inner, kernel, padding=kernel // 2)
        self.conv_2 = nn.Conv1d(inner, channels, kernel, padding=kernel // 2)

    def forward(self, x, real=None):
        return self.conv_2(only(torch.relu(self.conv_1(only(x, real))), real))


class Encoder(nn.Module):
    """Attention and convolution layers, each followed by its norm."""

    def __init__(self, channels: int, inner: int, heads: int, layers: int, kernel: int):
        super().__init__()
        self.attn_layers = nn.ModuleList(Attention(channels, heads, window=4) for _ in range(layers))
        self.norm_layers_1 = nn.ModuleList(ChannelNorm(channels) for _ in range(layers))
        self.ffn_layers = nn.ModuleList(FeedForward(channels, inner, kernel) for _ in range(layers))
        self.norm_layers_2 = nn.ModuleList(ChannelNorm(channels) for _ in range(layers))

    def forward(self, x, real=None):
        for attn, n1, ffn, n2 in zip(self.attn_layers, self.norm_layers_1, self.ffn_layers, self.norm_layers_2):
            x = n1(x + attn(x, x, real))
            x = n2(x + ffn(x, real))
        return x


class Mrte(nn.Module):
    """The content frames look up the phonemes; the voice embedding is added."""

    def __init__(self, channels: int, width: int = 512, heads: int = 4):
        super().__init__()
        self.cross_attention = Attention(width, heads)
        self.c_pre, self.text_pre = nn.Conv1d(channels, width, 1), nn.Conv1d(channels, width, 1)
        self.c_post = nn.Conv1d(width, channels, 1)

    def forward(self, content, text, voice, real=None):
        content = self.c_pre(content)
        return self.c_post(self.cross_attention(content, self.text_pre(text), real) + content + voice)


class TextEncoder(nn.Module):
    """Semantic codes and phonemes to the mean and log deviation of each decoder frame."""

    def __init__(self, m: dict, phonemes: int):
        super().__init__()
        c = m["hidden_channels"]
        shape = (c, m["filter_channels"], m["n_heads"])
        self.out_channels = m["inter_channels"]
        self.ssl_proj = nn.Conv1d(768, c, 1)
        self.encoder_ssl = Encoder(*shape, m["n_layers"] // 2, m["kernel_size"])
        self.encoder_text = Encoder(*shape, m["n_layers"], m["kernel_size"])
        self.text_embedding = nn.Embedding(phonemes, c)
        self.mrte = Mrte(c)
        self.encoder2 = Encoder(*shape, m["n_layers"] // 2, m["kernel_size"])
        self.proj = nn.Conv1d(c, 2 * self.out_channels, 1)

    def read(self, content, phones, voice, content_real=None, phones_real=None):
        y = self.encoder_ssl(self.ssl_proj(content), content_real)
        text = self.encoder_text(self.text_embedding(phones).transpose(1, 2), phones_real)
        return self.encoder2(self.mrte(y, text, voice, phones_real), content_real)

    def forward(self, content, phones, voice, frames):
        # The speaking speed: the frames stretched to the length asked for (the same length is the identity).
        y = F.interpolate(self.read(content, phones, voice), size=frames, mode="linear", align_corners=False)
        return self.proj(y).split(self.out_channels, dim=1)

    def at(self, content, phones, voice, content_real, phones_real, left, right, part):
        """The same with the stretching told from outside: each frame lies `part` of the way from content frame `left`
        to content frame `right`. `F.interpolate` would stretch all of a line's room by one factor."""
        y = self.read(content, phones, voice, content_real, phones_real)
        y = y.index_select(2, left) * (1 - part) + y.index_select(2, right) * part
        return self.proj(y).split(self.out_channels, dim=1)


class GatedConvs(nn.Module):
    """WaveNet-style gated convolutions with a skip sum, conditioned on the voice."""

    def __init__(self, channels: int, kernel: int, layers: int, voice: int):
        super().__init__()
        self.channels = channels
        self.cond_layer = nn.Conv1d(voice, 2 * channels * layers, 1)
        self.in_layers = nn.ModuleList(
            nn.Conv1d(channels, 2 * channels, kernel, padding=kernel // 2) for _ in range(layers))
        # The last layer has no residual half: nothing comes after it.
        self.res_skip_layers = nn.ModuleList(
            nn.Conv1d(channels, channels if i == layers - 1 else 2 * channels, 1) for i in range(layers))

    def forward(self, x, voice, real=None):
        cond = self.cond_layer(voice).split(2 * self.channels, dim=1)
        total = 0
        for i, (inp, out) in enumerate(zip(self.in_layers, self.res_skip_layers)):
            a, b = (inp(x) + cond[i]).split(self.channels, dim=1)
            y = out(torch.tanh(a) * torch.sigmoid(b))
            if i < len(self.in_layers) - 1:
                residual, y = y.split(self.channels, dim=1)
                x = only(x + residual, real)
            total = total + y
        return total


class Coupling(nn.Module):
    def __init__(self, channels: int, hidden: int, voice: int):
        super().__init__()
        self.half = channels // 2
        self.pre = nn.Conv1d(self.half, hidden, 1)
        self.enc = GatedConvs(hidden, 5, 4, voice)
        self.post = nn.Conv1d(hidden, self.half, 1)

    def backwards(self, x, voice, real=None):
        a, b = x.split(self.half, dim=1)
        return only(torch.cat([a, b - self.post(self.enc(only(self.pre(a), real), voice, real))], dim=1), real)


class Flow(nn.Module):
    """Four coupling layers with the channels reversed between them, run backwards: noise to latent."""

    def __init__(self, channels: int, hidden: int, voice: int):
        super().__init__()
        self.flows = nn.ModuleDict({str(2 * i): Coupling(channels, hidden, voice) for i in range(4)})

    def forward(self, x, voice, real=None):
        for i in (6, 4, 2, 0):
            x = self.flows[str(i)].backwards(x.flip(1), voice, real)
        return x


class ResBlock(nn.Module):
    def __init__(self, channels: int, kernel: int, dilations: list[int]):
        super().__init__()
        self.convs1 = nn.ModuleList(
            nn.Conv1d(channels, channels, kernel, dilation=d, padding=d * (kernel - 1) // 2) for d in dilations)
        self.convs2 = nn.ModuleList(nn.Conv1d(channels, channels, kernel, padding=(kernel - 1) // 2) for _ in dilations)

    def forward(self, x, real=None):
        for a, b in zip(self.convs1, self.convs2):
            x = x + only(b(F.leaky_relu(only(a(F.leaky_relu(x, 0.1)), real), 0.1)), real)
        return x


class Generator(nn.Module):
    """HiFi-GAN: latent frames to samples."""

    def __init__(self, m: dict):
        super().__init__()
        c = m["upsample_initial_channel"]
        self.kernels = len(m["resblock_kernel_sizes"])
        self.conv_pre = nn.Conv1d(m["inter_channels"], c, 7, padding=3)
        self.cond = nn.Conv1d(m["gin_channels"], c, 1)
        self.ups, self.resblocks = nn.ModuleList(), nn.ModuleList()
        for rate, kernel in zip(m["upsample_rates"], m["upsample_kernel_sizes"]):
            self.ups.append(nn.ConvTranspose1d(c, c // 2, kernel, rate, padding=(kernel - rate) // 2))
            c //= 2
            for k, d in zip(m["resblock_kernel_sizes"], m["resblock_dilation_sizes"]):
                self.resblocks.append(ResBlock(c, k, d))
        self.conv_post = nn.Conv1d(c, 1, 7, padding=3, bias=False)

    def forward(self, x, voice, real=None):
        # The first convolution, too, looks across the edge of the sentence.
        x = only(self.conv_pre(only(x, real)) + self.cond(voice), real)
        for i, up in enumerate(self.ups):
            if real is not None:
                real = real.repeat_interleave(up.stride[0], dim=2)
            x = only(up(F.leaky_relu(x, 0.1)), real)
            blocks = self.resblocks[i * self.kernels : (i + 1) * self.kernels]
            x = sum(block(x, real) for block in blocks) / self.kernels
        return only(torch.tanh(self.conv_post(F.leaky_relu(x))), real)


# ---------------------------------------------------------------------------------------------------------------
# What reads a reference clip


class Wrapped(nn.Module):
    """A layer under one more name, as the checkpoint nests it."""

    def __init__(self, name: str, layer: nn.Module):
        super().__init__()
        self.name = name
        self.add_module(name, layer)

    def forward(self, x):
        return getattr(self, self.name)(x)


class GatedResidual(nn.Module):
    def __init__(self, channels: int, kernel: int = 5):
        super().__init__()
        self.conv1 = Wrapped("conv", nn.Conv1d(channels, 2 * channels, kernel, padding=kernel // 2))

    def forward(self, x):
        a, b = self.conv1(x).chunk(2, dim=1)
        return x + a * torch.sigmoid(b)


class StyleAttention(nn.Module):
    """Self-attention with a residual; its scores are divided by the square root of the whole width."""

    def __init__(self, width: int, heads: int):
        super().__init__()
        self.width, self.heads = width, heads
        self.w_qs, self.w_ks, self.w_vs, self.fc = (nn.Linear(width, width) for _ in range(4))

    def forward(self, x):
        q, k, v = (w(x).reshape(1, -1, self.heads, self.width // self.heads).transpose(1, 2)
                   for w in (self.w_qs, self.w_ks, self.w_vs))
        p = torch.softmax(torch.matmul(q, k.transpose(2, 3)) / math.sqrt(self.width), dim=-1)
        return x + self.fc(torch.matmul(p, v).transpose(1, 2).reshape(1, -1, self.width))


class StyleEncoder(nn.Module):
    """A clip's spectrogram to one vector."""

    BINS = 704  # of the 1025: up to 11 kHz

    def __init__(self, out: int, width: int = 128):
        super().__init__()
        self.spectral = nn.ModuleDict({"0": Wrapped("fc", nn.Linear(self.BINS, width)),
                                       "3": Wrapped("fc", nn.Linear(width, width))})
        self.temporal = nn.Sequential(GatedResidual(width), GatedResidual(width))
        self.slf_attn = StyleAttention(width, 2)
        self.fc = Wrapped("fc", nn.Linear(width, out))

    def forward(self, spectrogram):
        x = spectrogram[:, : self.BINS].transpose(1, 2)
        x = F.mish(self.spectral["3"](F.mish(self.spectral["0"](x))))
        x = self.temporal(x.transpose(1, 2)).transpose(1, 2)
        return self.fc(self.slf_attn(x)).mean(dim=1).unsqueeze(-1)


class Sovits(nn.Module):
    """SoVITS v2 Pro: `decode` for a line, `prompt` and `voice` for a reference clip."""

    TRAINING_ONLY = ("enc_q.", "quantizer.vq.layers.0._codebook.inited", "quantizer.vq.layers.0._codebook.cluster_size",
                     "quantizer.vq.layers.0._codebook.embed_avg")

    def __init__(self, config: dict, phonemes: int):
        super().__init__()
        m, d = config["model"], config["data"]
        if str(m["resblock"]) != "1" or m.get("semantic_frame_rate", "25hz") != "25hz":
            raise ValueError(f"an unknown SoVITS layout: {m}")
        voice = m["gin_channels"]
        self.model, self.data = m, d
        self.enc_p = TextEncoder(m, phonemes)
        self.flow = Flow(m["inter_channels"], m["hidden_channels"], voice)
        self.dec = Generator(m)
        self.ref_enc = StyleEncoder(voice)
        self.ssl_proj = nn.Conv1d(768, 768, 2, stride=2)
        self.codebook = nn.Embedding(1024, 768)
        self.sv_emb, self.ge_to512, self.prelu = nn.Linear(20480, voice), nn.Linear(voice, 512), nn.PReLU(voice)

    @staticmethod
    def version_of(ckpt: dict) -> str:
        """What other SoVITS weights are, by the version in them or, in older ones, by their tensors."""
        said = ckpt["config"].get("model", {}).get("version")
        if said in ("v1", "v2", "v3", "v4"):
            return said
        if any(name.startswith("cfm.") for name in ckpt["weight"]):
            return "v3 or v4"
        text = ckpt["weight"].get("enc_p.text_embedding.weight")
        return "another kind of file" if text is None else "v1" if text.shape[0] < 400 else "v2"

    @classmethod
    def from_checkpoint(cls, ckpt: dict) -> "Sovits":
        weights = dict(ckpt["weight"])
        if "sv_emb.weight" not in weights:
            raise ValueError(f"not v2 Pro or v2 Pro Plus SoVITS weights, but {cls.version_of(ckpt)}")
        weights = {k: v for k, v in weights.items() if not k.startswith(cls.TRAINING_ONLY)}
        weights["codebook.weight"] = weights.pop("quantizer.vq.layers.0._codebook.embed")
        return load_exact(cls(ckpt["config"], weights["enc_p.text_embedding.weight"].shape[0]), weights)

    def prompt(self, ssl):
        """HuBERT's features (1, 768, F) to semantic tokens (1, F / 2): the nearest codebook entry."""
        x = self.ssl_proj(ssl).transpose(1, 2)
        e = self.codebook.weight
        return (2 * torch.matmul(x, e.t()) - e.pow(2).sum(1)).argmax(dim=-1)

    def voice(self, spectrogram, speaker):
        """A clip's spectrogram (1, 1025, F) and speaker features (1, 20480) to the voice embedding (1, gin, 1)."""
        return self.prelu(self.ref_enc(spectrogram) + self.sv_emb(speaker).unsqueeze(-1))

    def halved(self) -> "Sovits":
        """A copy in half precision. Its inputs and its samples stay in full."""
        return copy.deepcopy(self).half()

    def decode(self, codes, phones, voice, noise, noise_scale):
        """codes (1, T) at 25 a second and the line's phonemes to samples (1, 1, 640 L), L being the noise's frames:
        2T at speed 1, `int(2T / speed) + 1` otherwise. GPT-SoVITS's own way, which `latent` and `sound` are held to."""
        kind = self.codebook.weight.dtype
        voice, noise, noise_scale = voice.to(kind), noise.to(kind), noise_scale.to(kind)
        content = self.codebook(codes).transpose(1, 2).repeat_interleave(2, dim=2)
        narrow = self.ge_to512(voice.transpose(1, 2)).transpose(1, 2)
        mean, log_deviation = self.enc_p(content, phones, narrow, noise.shape[2])
        return self.dec(self.flow(mean + noise * torch.exp(log_deviation) * noise_scale, voice), voice).float()

    def latent(self, codes, phones, voice, noise, noise_scale, codes_real, phones_real, frames_real, left, right, part):
        """The first half of `decode`: the line's frames as the generator reads them, (1, inter_channels, L). `codes`,
        `phones` and `noise` may be longer than the line: codes_real (1, 1, T), phones_real (1, 1, N) and frames_real
        (1, 1, L) are 1 for what is real and 0 after it. left (L), right (L) and part (1, 1, L) say where each frame
        lies between two content frames, of which a code makes two."""
        kind = self.codebook.weight.dtype
        voice, noise, noise_scale, part = (x.to(kind) for x in (voice, noise, noise_scale, part))
        codes_real, phones_real, frames_real = (x.to(kind) for x in (codes_real, phones_real, frames_real))
        content = self.codebook(codes).transpose(1, 2).repeat_interleave(2, dim=2)
        narrow = self.ge_to512(voice.transpose(1, 2)).transpose(1, 2)
        mean, log_deviation = self.enc_p.at(content, phones, narrow, codes_real.repeat_interleave(2, dim=2), phones_real,
                                            left, right, part)
        x = only(mean + noise * torch.exp(log_deviation) * noise_scale, frames_real)
        return self.flow(x, voice, frames_real).float()

    def sound(self, latent, voice, frames_real):
        """The other half: frames (1, inter_channels, F), zeros where frames_real (1, 1, F) is 0, to samples
        (1, 1, 640 F). Both v2 Pro models need eleven neighbours on each side. The export checks this from the
        checkpoint so the Rust engine can keep the right part of each window."""
        kind = self.codebook.weight.dtype
        return self.dec(latent.to(kind), voice.to(kind), frames_real.to(kind)).float()


# ---------------------------------------------------------------------------------------------------------------
# The speaker model


def _bounded(x):
    return x.clamp(0.0, 20.0)


class Fuse(nn.Module):
    """Attentional fusion: how much of each input, per point."""

    def __init__(self, channels: int):
        super().__init__()
        inner = channels // 4
        self.local_att = nn.Sequential(nn.Conv2d(2 * channels, inner, 1), nn.BatchNorm2d(inner), nn.SiLU(),
                                       nn.Conv2d(inner, channels, 1), nn.BatchNorm2d(channels))

    def forward(self, a, b):
        w = torch.tanh(self.local_att(torch.cat([a, b], dim=1)))
        return a * (1.0 + w) + b * (1.0 - w)


class SpeakerBlock(nn.Module):
    def __init__(self, inputs: int, planes: int, stride: int, fuse: bool, base: int = 24, scale: int = 4,
                 expansion: int = 4):
        super().__init__()
        self.width, out = planes * base // 64, planes * expansion
        self.conv1 = nn.Conv2d(inputs, self.width * scale, 1, stride=stride, bias=False)
        self.bn1 = nn.BatchNorm2d(self.width * scale)
        self.convs = nn.ModuleList(nn.Conv2d(self.width, self.width, 3, padding=1, bias=False) for _ in range(scale))
        self.bns = nn.ModuleList(nn.BatchNorm2d(self.width) for _ in range(scale))
        self.fuse_models = nn.ModuleList(Fuse(self.width) for _ in range(scale - 1)) if fuse else None
        self.conv3 = nn.Conv2d(self.width * scale, out, 1, bias=False)
        self.bn3 = nn.BatchNorm2d(out)
        self.shortcut = nn.Sequential(nn.Conv2d(inputs, out, 1, stride=stride, bias=False), nn.BatchNorm2d(out)) \
            if stride != 1 or inputs != out else nn.Sequential()

    def forward(self, x):
        parts, done = _bounded(self.bn1(self.conv1(x))).split(self.width, dim=1), []
        for i, (conv, bn) in enumerate(zip(self.convs, self.bns)):
            y = parts[0] if i == 0 else (self.fuse_models[i - 1](y, parts[i]) if self.fuse_models else y + parts[i])
            y = _bounded(bn(conv(y)))
            done.append(y)
        return _bounded(self.bn3(self.conv3(torch.cat(done, dim=1))) + self.shortcut(x))


class SpeakerNet(nn.Module):
    """ERes2NetV2 (w24 s4 ep4) up to its fused features, averaged over time: what v2 Pro was trained on (the 20480
    values before the pooling and the classifier's 192)."""

    def __init__(self):
        super().__init__()
        self.conv1, self.bn1 = nn.Conv2d(1, 64, 3, padding=1, bias=False), nn.BatchNorm2d(64)
        inputs = 64
        for n, (planes, blocks, stride, fuse) in enumerate(
                [(64, 3, 1, False), (128, 4, 2, False), (256, 6, 2, True), (512, 3, 2, True)], 1):
            layer = []
            for i in range(blocks):
                layer.append(SpeakerBlock(inputs, planes, stride if i == 0 else 1, fuse))
                inputs = 4 * planes
            self.add_module(f"layer{n}", nn.Sequential(*layer))
        self.layer3_ds = nn.Conv2d(1024, 2048, 3, stride=2, padding=1, bias=False)
        self.fuse34 = Fuse(2048)

    @classmethod
    def from_file(cls, path: Path) -> "SpeakerNet":
        return load_exact(cls(), torch.load(path, map_location="cpu", weights_only=True), training_only=("seg_1.",))

    def forward(self, fbank):
        """Kaldi filterbank features (1, frames, 80) to (1, 20480)."""
        x = torch.relu(self.bn1(self.conv1(fbank.transpose(1, 2).unsqueeze(1))))
        x3 = self.layer3(self.layer2(self.layer1(x)))
        return self.fuse34(self.layer4(x3), self.layer3_ds(x3)).flatten(1, 2).mean(dim=-1)
