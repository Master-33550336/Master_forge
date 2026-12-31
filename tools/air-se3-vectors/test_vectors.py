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


class Records(unittest.TestCase):
    def test_primitives(self):
        from records import primitive, REGISTERED, identity, SPEC
        for p in SPEC['primitive']:
            v = primitive(p)
            tag = f'{v[1]}/{v[2]}@{v[3]}'
            self.assertEqual(identity('meaning', v), REGISTERED[tag], tag)

    def test_worked(self):
        from records import worked, exchange
        for first, ordered, view, plain in [
            (True, 'c2c3254530acaf760199510e67109210be2b90bb50b6c15736c0eba45e9518e4',
             '1822c0bfe92410e57ad645f261439c2cc5e5f3394534b69ad4637db7f4bf754b',
             'af2062c121e3bf8ef95e73553ccacdff098dde403dfa6edfa2634801604498de'),
            (False, 'd5db6c919bcbf58dca1d80e1e71c2cc9921bacddf5e2032e54f9a4fb91c31e74',
             '044be9171ececb08de503e4ffb2e51265ea74769d0d4189daa533a5d4ae85dc2',
             '9f9f5e1e528e364a2af01afacfa3a092ec78f6669bade081b42ab343caf23202')]:
            region = worked(first)
            self.assertEqual(region.root, '0x' + ordered)
            self.assertEqual(region.view, '0x' + view)
            x = exchange(region)
            self.assertEqual(len(x[3]), 44)
            self.assertEqual(digest(encode('exchange', x)).hex(), plain)
