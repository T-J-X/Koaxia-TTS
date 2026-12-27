"""Model-free oracle and edge tests for the isolated public sqrt candidate."""
import hashlib
import math
import random
import struct
import sys
import unittest
from fractions import Fraction
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from public_voice_sqrt_candidate import sqrt_binary32_bits, sqrt_f32_le


def fraction_for(bits):
    exponent, fraction = (bits >> 23) & 255, bits & 0x7fffff
    power = exponent - 150 if exponent else -149
    mantissa = ((1 << 23) | fraction) if exponent else fraction
    return Fraction(mantissa << power) if power >= 0 else Fraction(mantissa, 1 << -power)


def f64_oracle(bits):
    value = struct.unpack("<f", struct.pack("<I", bits))[0]
    return struct.unpack("<I", struct.pack("<f", math.sqrt(value)))[0]


class CandidateTest(unittest.TestCase):
    def test_fixed_vectors(self):
        cases = {
            0: 0, 0x80000000: 0x80000000,
            0x3f800000: 0x3f800000, 0x40800000: 0x40000000,
            0x41100000: 0x40400000, 0x40000000: 0x3fb504f3,
            0x00000001: 0x1a3504f3, 0x00800000: 0x20000000,
            0x7f7fffff: 0x5f7fffff,
        }
        for field, expected in cases.items():
            self.assertEqual(sqrt_binary32_bits(field), expected)

    def test_invalid(self):
        for bits in (-1, 1 << 32, 0x80000001, 0xbf800000, 0x7f800000,
                     0xff800000, 0x7fc00000, 0x7f800001, 0xffc00000):
            with self.assertRaises(ValueError):
                sqrt_binary32_bits(bits)
        with self.assertRaises(ValueError):
            sqrt_f32_le(b"abc")
        self.assertEqual(sqrt_f32_le(b""), b"")

    def test_exact_midpoints_and_independent_f64_oracle(self):
        # Include both sides of every exponent transition, subnormal boundaries,
        # exact-square cases, and a repeatable broad bit-pattern sample.
        fields = {1, 2, 3, 0x7ffffd, 0x7ffffe, 0x7fffff, 0x800000, 0x800001}
        for exponent in range(1, 255):
            base = exponent << 23
            fields.update(base | f for f in (0, 1, 2, 3, 0x3fffff, 0x400000,
                                             0x7ffffd, 0x7ffffe, 0x7fffff))
        rng = random.Random(20261227)
        fields.update(rng.randrange(1, 0x7f800000) for _ in range(65536))
        source = sorted(fields)
        raw = struct.pack("<" + "I" * len(source), *source)
        result = sqrt_f32_le(raw)
        for x, (y,) in zip(source, struct.iter_unpack("<I", result)):
            self.assertEqual(y, f64_oracle(x), hex(x))
            # Independent exact rational midpoint inequalities: y is the
            # nearest representable square root of x, not merely close.
            value = fraction_for(x)
            lower = (fraction_for(y-1) + fraction_for(y)) / 2
            upper = (fraction_for(y+1) + fraction_for(y)) / 2
            if y & 1:
                self.assertTrue(lower*lower < value < upper*upper, hex(x))
            else:
                self.assertTrue(lower*lower <= value <= upper*upper, hex(x))
        print("oracle_vectors", len(source),
              "source_sha256", hashlib.sha256(raw).hexdigest(),
              "candidate_sha256", hashlib.sha256(result).hexdigest())


if __name__ == "__main__":
    unittest.main()
