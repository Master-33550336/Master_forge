"""Acceptance checks from the two version 1 schemas."""
import unittest

from wire import AIR, STORE, encode, n, digest, freeze, sample, variants
from verify import pack


class Bytes(unittest.TestCase):
    def test_freeze(self):
        self.assertEqual(freeze(AIR).hex(), 'fb81e777c908b4068bce2adf0733fd199111b323743b0e6659b263def38e8228')
        self.assertEqual(freeze(STORE).hex(), 'e7e9615cc339f0fb2b9b5b5cc27498fddd6e4e30234b5f1b1e11ca221760989b')
        self.assertEqual(digest(b'').hex(), 'af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262')

    def test_options(self):
        self.assertEqual(encode('option(u64)', None), bytes(12))
        self.assertEqual(encode('option(u64)', 0), bytes.fromhex('01000000010000000000000008000000000000000000000000000000'))
        self.assertEqual(encode('i64', -2**63), bytes(7) + b'\x80')
        self.assertEqual(n(300), bytes.fromhex('ac02'))
        self.assertEqual(n(2**64-1), b'\xff'*9 + b'\1')

    def test_constructors(self):
        for typ, case in variants():
            value = sample(typ, case)
            self.assertEqual(encode(typ, value), pack(typ, value), (typ, case))
