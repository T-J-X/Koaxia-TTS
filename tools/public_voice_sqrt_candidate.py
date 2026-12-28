"""Diagnostic-only candidate for correctly rounded positive binary32 square root.

Not used by the exporter, kit builder, release workflow, or installed application.
Input/output are little-endian IEEE binary32 bytes; no floating-point arithmetic,
platform vector library, model weights, or hardware-specific dispatch is used.
"""

import math
import struct

CANDIDATE_ID = "public-reference-sqrt-rne-v1"


def sqrt_binary32_bits(bits: int) -> int:
    """Return sqrt rounded to nearest, ties to even, for finite nonnegative binary32.

    Negative zero is preserved. Other negative encodings, NaNs and infinity
    are refused: the public reference magnitude requires finite energy.
    """
    if not isinstance(bits, int) or not 0 <= bits <= 0xffffffff:
        raise ValueError("expected one binary32 bit pattern")
    exponent = (bits >> 23) & 255
    fraction = bits & 0x7fffff
    if bits in (0, 0x80000000):
        return bits
    if bits & 0x80000000 or exponent == 255:
        raise ValueError("reference energy must be finite and nonnegative")
    if exponent:
        significand = (1 << 23) | fraction
        power = exponent - 150
    else:
        significand = fraction
        power = -149

    # x = significand * 2**power.  For nonzero binary32 x, sqrt(x)
    # is always normal; scale to its 24-bit significand before rounding.
    result_exp = (significand.bit_length() - 1 + power) // 2
    shift = power + 46 - 2 * result_exp
    assert shift >= 0
    scaled_square = significand << shift
    lower = math.isqrt(scaled_square)
    assert (1 << 23) <= lower < (1 << 24)

    # sqrt(scaled_square) versus lower + 1/2, compared exactly.
    # The odd midpoint square cannot equal 4*an integer, but retain
    # explicit ties-to-even for clarity.
    midpoint_square = (2 * lower + 1) ** 2
    four_square = 4 * scaled_square
    rounded = lower + int(four_square > midpoint_square or
                          (four_square == midpoint_square and lower & 1))
    if rounded == 1 << 24:
        rounded >>= 1
        result_exp += 1
    return ((result_exp + 127) << 23) | (rounded - (1 << 23))


def sqrt_f32_le(data: bytes) -> bytes:
    """Process finite nonnegative binary32 energy bytes without model access."""
    if len(data) % 4:
        raise ValueError("binary32 energy byte length must be divisible by four")
    out = bytearray(len(data))
    for i, (bits,) in enumerate(struct.iter_unpack("<I", data)):
        struct.pack_into("<I", out, 4 * i, sqrt_binary32_bits(bits))
    return bytes(out)
