"""Check the published Rust contract as data. Never run submitted source."""
import hashlib
import json
import re
import sys
import tomllib
import unittest
from pathlib import Path

if sys.flags.isolated:
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from schema import BASE, digest
from rust_fixture_lexer import Token, lex

ROOT = BASE / 'rust'


class RustGrammar(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.raw = (ROOT / 'grammar.toml').read_bytes()
        cls.grammar = tomllib.loads(cls.raw.decode())
        cls.support = (ROOT / 'support.rs').read_bytes()

    def test_identity(self):
        self.assertEqual(self.grammar['version'], 'rust-template@1')
        self.assertEqual(self.grammar['default'], 'refuse')
        identity = digest('w1 contracts/1 schema', (BASE / 'README.md').read_bytes(), self.raw)
        self.assertEqual((ROOT / 'digests.txt').read_bytes(),
                         f'{identity.hex()}  grammar.toml\n'.encode())

    def test_support(self):
        pins = self.grammar['support']
        self.assertEqual(pins, {'support.rs': hashlib.sha256(self.support).hexdigest()})
        changed = bytes([self.support[0] ^ 1]) + self.support[1:]
        self.assertNotEqual(pins['support.rs'], hashlib.sha256(changed).hexdigest())

    def test_surface(self):
        # Compare the pinned library's public declarations with the call table.
        source = self.support.decode()
        methods = source.split('pub trait Words {')[1].split('\n}')[0]
        faults = source.split('pub enum Fault {')[1].split('\n}')[0]
        self.assertEqual(faults.replace(',', '').split(), self.grammar['typing']['variants'])
        table = self.grammar['call']
        found = []
        for prefix, block, start in [('W::', methods, '    fn '), ('support::', source, 'pub fn ')]:
            for line in block.splitlines():
                if not line.startswith(start):
                    continue
                name, args, result = re.fullmatch(
                    r'(\w+)(?:<[^>]+>)?\((.*)\) -> (.+?)(?:;| \{)',
                    line.removeprefix(start).replace('Self::', 'W::')).groups()
                key = prefix + name
                found.append(key)
                with self.subTest(call=key):
                    self.assertIn(key, table)
                    row = table[key]
                    self.assertEqual(set(row), {'args', 'result', 'arithmetic', 'effects'})
                    self.assertIn(row['arithmetic'], self.grammar['arithmetic'])
                    self.assertTrue(row['effects'])
                    types = [arg.split(': ', 1)[1] for arg in args.split(', ')]
                    rust = {'word32': 'u32', 'word64': 'u64', 'fault': 'Fault'}
                    self.assertEqual(types, [rust.get(t, t) for t in row['args']])
                    self.assertEqual(result.replace(', Fault>', '>'), row['result'])
        self.assertCountEqual(found, table)

    def test_productions(self):
        rules = dict(self.grammar['syntax'])
        del rules['notation']
        leaves = {'LF', 'callee', 'variant'}
        pending = ['source']
        seen = set()
        while pending:
            name = pending.pop()
            if name in seen or name in leaves:
                continue
            self.assertIn(name, rules)
            seen.add(name)
            rhs = re.sub(r"'[^']*'", '', rules[name])
            self.assertNotIn("'", rhs)
            pending.extend(re.findall(r'\w+', rhs))
        self.assertEqual(seen, set(rules))
        for bits in (32, 64):
            self.assertEqual(rules[f'word{bits}'].split(), ["'0x'"] + ['hex'] * (bits // 4))

    def test_closed_package(self):
        package = self.grammar['package']
        self.assertEqual(package['files'], ['lib.rs', 'support.rs'])
        self.assertEqual(package['entries'], ['entry'])
        for key in ['dependencies', 'features', 'target_flags']:
            self.assertEqual(package[key], [])
        self.assertEqual(set(self.grammar['forms']), set('0123'))
        self.assertTrue(self.grammar['reject'])

    def test_first_violation_before_valid_word(self):
        header = ('pub mod support;\n'
                  'pub fn entry<W: support::Words>() -> Result<(), support::Fault> {\n')
        rules = patterns(self.grammar)
        for line, start in [('match 0x00000000 {}', 0), ('let v0: u32 = || 0x00000000;', 14)]:
            with self.subTest(line=line), self.assertRaises(Refusal) as caught:
                check_fixture(header + line + '\nOk(())\n}\n', self.grammar, rules)
            self.assertEqual(str(caught.exception), 'Unsupported')
            self.assertEqual(caught.exception.position, len(header) + start)

    def assert_body_error(self, statement, reason, token):
        header = ('pub mod support;\n'
                  'pub fn entry<W: support::Words>() -> Result<(), support::Fault> {\n')
        source = header + statement + '\nOk(())\n}\n'
        with self.assertRaises(Refusal) as caught:
            check_fixture(source, self.grammar, patterns(self.grammar))
        self.assertEqual((str(caught.exception), caught.exception.position),
                         (reason, len(header) + statement.index(token)))

    def test_first_construct_within_and_after_calls(self):
        for statement, reason, token in [
            ('let v0: W::F32 = W::bits32(0x80000000u32);', 'Literal', '0x'),
            ('let v0: W::F32 = W::bits32(0x80000000) as u32;', 'UncheckedCast', 'as'),
            ('let v0: W::F32 = W::bits32(make!());', 'Macro', 'make!'),
            ('let v0: W::F32 = W::bits32(/* word */0x80000000);', 'Interpolation', '/*'),
            ('let v0: W::F32 = W::bits32(0x80000000); // comment', 'Interpolation', '//'),
            ('let v0: i64 = support::bits_i64(0x0000000000000000);\n'
             'let v1: i64 = support::add(v0, bad!())?;', 'Macro', 'bad!'),
            ('if decide!() {\n} else {\n}', 'Macro', 'decide!'),
            ('for v0 in 0x0000000000000000..length!() {\n}', 'Macro', 'length!'),
            ('{\nmod extra;\n}', 'ExtraModule', 'mod'),
            ('{\nfn extra() {}\n}', 'ExtraItem', 'fn'),
            ('let v0: bool = true;\nconst X: bool = true;', 'ExtraItem', 'const'),
        ]:
            with self.subTest(statement=statement):
                self.assert_body_error(statement, reason, token)

    def test_signature_and_result_positions(self):
        rules = patterns(self.grammar)
        for params, result, reason, token in [
            ('v1: u32', 'v0,', 'UnresolvedName', 'v1:'),
            ('v0: u32', 'v1,', 'UnresolvedName', 'v1,'),
            ('v0: u32', 'v0 as u32,', 'UncheckedCast', 'as u32'),
            ('v0: u32', 'choose!(),', 'Macro', 'choose!'),
            ('v0: u32', 'v0,/*comment*/', 'Interpolation', '/*'),
        ]:
            source = ('pub mod support;\npub fn entry<W: support::Words>(' + params
                      + ') -> Result<(u32,), support::Fault> {\nOk((' + result + '))\n}\n')
            with self.subTest(source=source):
                with self.assertRaises(Refusal) as caught:
                    check_fixture(source, self.grammar, rules)
                self.assertEqual((str(caught.exception), caught.exception.position),
                                 (reason, source.index(token)))

    def test_semantic_error_order(self):
        for statement, reason, token in [
            ('let v1: bool = false;', 'UnresolvedName', 'v1'),
            ('let v1: i32 = false;', 'UnresolvedName', 'v1'),
            ('let v1: W::F32 = W::bits32(x!());', 'UnresolvedName', 'v1'),
            ('let mut v1: bool = v2;', 'UnresolvedName', 'v1'),
            ('for v1 in 0x0000000000000000..v2 {\n}', 'UnresolvedName', 'v1'),
            ('let v0: bool = false;\nv0 = v2;', 'TypeMismatch', 'v0 ='),
            ('let v0: i64 = support::add(v1, v2);', 'UnresolvedName', 'v1'),
            ('let v0: i64 = support::add(v1, bad!())?;', 'UnresolvedName', 'v1'),
            ('let v0: bool = false;\nlet v1: i64 = support::add(v0, v2)?;',
             'TypeMismatch', 'v0,'),
        ]:
            with self.subTest(statement=statement):
                self.assert_body_error(statement, reason, token)

    def test_lexical_classes(self):
        for literal in ['r#"foo"#', 'r"hi"', 'c"hi"', 'b"hi"', 'br##"x"#"##',
                        'cr#"text"#', 'r' + '#' * 300 + '"raw"' + '#' * 300,
                        '/* nested /* text */ tail */', '// comment', '"😀"']:
            for expr in [literal, 'W::bits32(' + literal + ')']:
                with self.subTest(expr=expr):
                    self.assert_body_error('let v0: W::F32 = ' + expr + ';',
                                           'Interpolation', literal)
        for literal in ["'a'", "b'x'", '42usize', '1.25e-2f64', '0b1i8']:
            with self.subTest(literal=literal):
                self.assert_body_error('let v0: u32 = ' + literal + ';', 'Literal', literal)
        for token in ['\ufeff', '#!/bin/rust\n', "'outer", 'r#let']:
            with self.subTest(token=token):
                self.assert_body_error(token, 'Unsupported', token)

    def test_header_tokens(self):
        for line in ['let v0: /*x*/u32 = 0x00000000;', 'let /*x*/mut v0: bool = v1;',
                     'for v0 in /*x*/0x0000000000000000..v1 {', 'if /*x*/v0 {']:
            with self.subTest(line=line):
                self.assert_body_error(line, 'Interpolation', '/*x*/')
        source = ('pub mod support;\npub fn entry<W: support::Words>(v0: u32, /*x*/v1: u32)'
                  ' -> Result<(), support::Fault> {\nOk(())\n}\n')
        with self.assertRaises(Refusal) as caught:
            check_fixture(source, self.grammar, patterns(self.grammar))
        self.assertEqual((str(caught.exception), caught.exception.position), ('Interpolation', 58))

    def test_lossless_tokens(self):
        parts = [
            ('bom', '\ufeff'), ('shebang', '#!/usr/bin/rust'), ('space', '\n'),
            ('comment', '/*😀/* */ */'), ('string', 'br##"abc"#"##'),
            ('punct', ';'), ('string', 'c"a\\"b"'), ('punct', ','),
            ('char', "b'\\n'"), ('lifetime', "'outer"), ('space', ' '),
            ('raw_ident', 'r#mod'), ('punct', '::'), ('ident', 'λ'),
            ('punct', '='), ('number', '1.0e-2f32'), ('punct', '..'),
            ('number', '0b01usize'), ('comment', '// tail'), ('eof', ''),
        ]
        source = ''.join(word for _, word in parts)
        tokens = lex(source)
        self.assertEqual([t[:2] for t in tokens], parts)
        offset = 0
        for token in tokens:
            self.assertEqual(token.byte, offset)
            offset += len(token.text.encode())

    def test_path_diagnostics(self):
        for expr, reason in [
            ('crate::math::one!()', 'Macro'), ('support!()', 'Macro'),
            ('W::bits32::other()', 'SupportCall'), ('v0!()', 'Macro'),
            ('Ok!()', 'Macro'), ('W::bits32::other!()', 'Macro'),
            ('support::add::extra::nested()', 'SupportCall'),
            ('::crate::nested::r#match![]', 'Macro'), ('::W::bits32()', 'SupportCall'),
            ('cfg!()', 'ConditionalCompilation'), ('libc::getpid()', 'ForeignCall'),
        ]:
            for pattern in ['let v0: u32 = {};', 'let v0: W::F32 = W::bits32({});',
                            '{};', 'if {} {{', 'Ok(({},))']:
                with self.subTest(expr=expr, pattern=pattern):
                    self.assert_body_error(pattern.format(expr), reason, expr)
        self.assert_body_error('let v1: u32 = crate::math::one!();', 'UnresolvedName', 'v1')
        self.assert_body_error('let v0: u32 = W::/*x*/bits32!();', 'Interpolation', '/*x*/')

    def test_token_boundaries(self):
        rules = patterns(self.grammar)
        edits = [('// text', 'Interpolation'), ('/* x */', 'Interpolation'),
                 ('r#"foo"#', 'Interpolation'), ('b"text"', 'Interpolation'),
                 ('1u32', 'Literal')]

        paths = [('crate::math::one!()', 'Macro'), ('support!()', 'Macro'),
                 ('W::bits32::other()', 'SupportCall'), ('Ok!()', 'Macro'),
                 ('v0::nested::name!()', 'Macro'), ('support::add::a::b()', 'SupportCall')]

        def verify(tokens, expected):
            with self.assertRaises(Refusal) as caught:
                check_tokens(tokens, self.grammar, rules)
            self.assertEqual((str(caught.exception), caught.exception.position), expected,
                             (row['name'], offset, fragment))

        boundaries = merges = path_merges = 0
        for line in (BASE / 'vectors/rust-template.jsonl').read_bytes().splitlines():
            row = json.loads(line)
            if row['disposition'] != 'accepted':
                continue
            source = row['source']
            self.assertTrue(source.isascii())
            tokens = lex(source)
            original = [t[:2] for t in tokens]
            for i, token in enumerate(tokens):  # Includes the boundary at EOF.
                boundaries += 1
                offset = token.byte
                left, right = source[:offset], source[offset:]
                # The inserted path may extend a path on the left, form
                # a longer identifier, or become a suffix on a word.
                prefix = re.search(r'\w+(?:::\w+)*(?:::)?\Z', left)
                for fragment, reason in paths:
                    expected = (reason, offset)
                    if prefix:
                        path_merges += 1
                        expected = ('Literal' if prefix[0][0].isdigit() else reason, prefix.start())
                        verify(lex(left + ' ' + fragment + ' ' + right), (reason, offset + 1))
                    verify(lex(left + fragment + right), expected)
                for fragment, reason in edits:
                    actual = lex(left + fragment + right)
                    expected = (reason, offset)
                    # A suffix may join the preceding identifier or number.
                    # A comment can swallow the line, or a literal take a suffix.
                    inserted = original[:i] + [lex(fragment)[0][:2]] + original[i:]
                    if [t[:2] for t in actual] != inserted:
                        merges += 1
                        if i and actual[i - 1][:2] != original[i - 1]:
                            expected = self.merged_left(source, tokens, i - 1, actual)
                        verify(lex(left + ' ' + fragment + ' ' + right), (reason, offset + 1))
                    verify(actual, expected)
        self.assertEqual((boundaries, merges), (4151, 11811))
        self.assertEqual(path_merges, 9438)

    def merged_left(self, source, tokens, i, actual):
        """Expected error from the original role of a now misspelled token."""
        token = tokens[i]
        at, word = token.byte, token.text
        if token.kind == 'number':
            return 'Literal', at
        self.assertEqual(token.kind, 'ident')
        if at < source.index('(') or word == 'Result' or source.startswith(
                ('support::Fault>', 'Fault>'), at):
            return 'Entry', at
        for start in (i, i - 2):
            key = ''.join(t.text for t in tokens[start:start + 3])
            if start >= 0 and key in self.grammar['call']:
                if actual[start + 1].text != '::':
                    return 'Unsupported', at
                return 'SupportCall', tokens[start].byte
        if (re.fullmatch(r'v[0-9]+', word) or word in self.grammar['typing']['variants']
                or word in {'W', 'F32', 'F64', 'u32', 'u64', 'i32', 'i64', 'bool', 'mut'}
                or source.startswith(('support::Fault::', 'Fault::'), at)):
            return 'TypeMismatch', at
        return 'Unsupported', at

    def test_package_priority(self):
        for fields, reason, position in [
            (dict(files=['build.rs'], version='bad'), 'Version', 'version'),
            (dict(files=['build.rs'], schema_digest='bad'), 'Version', 'schema_digest'),
            (dict(entries=[], files=['other.rs']), 'SourceTree', 'files'),
            (dict(features=['a'], dependencies=['b']), 'Dependency', 'dependencies'),
            (dict(target_flags=['a'], features=['b']), 'Feature', 'features'),
        ]:
            for keys in (fields, dict(reversed(fields.items()))):
                with self.subTest(changes=keys):
                    with self.assertRaises(Refusal) as caught:
                        check_package(keys, self.grammar, self.support)
                    self.assertEqual((str(caught.exception), caught.exception.position),
                                     (reason, position))

    def test_vectors(self):
        # Independently pin the first bad field, path or zero-based byte.
        positions = dict(
            version='version', schema='schema_digest', build_script='build.rs',
            extra_file='files', file_order='files', duplicate_path='files',
            entry_list='entries', edition='edition', crate_type='crate_type',
            dependency='dependencies', feature='features', target_flag='target_flags',
            support_byte='support.rs', entry_header=24, module=92, function=92,
            trailing_space=92, trailing_nul=92, user_text=97, string=97, comment=83,
            unbound=97, self_reference=97, gap=87, duplicate=108, escaped=123,
            dead_arm=136, binder=118, immutable=104, arity=110, suffix=97,
            short_word=97, upper_digit=97, cast=126, cfg=83, macro=83,
            foreign_call=97, unsafe=83, unknown_call=97, missing_try=147,
            extra_try=121, closure=83, loop_label=136, match=83, return_type=99,
            draft_read=136, wrong_element=139,
        )
        vectors = BASE / 'vectors/rust-template.jsonl'
        rows = [json.loads(line) for line in vectors.read_bytes().splitlines()]
        self.assertEqual(len({row['name'] for row in rows}), len(rows))
        self.assertEqual(len(rows), 96)
        self.assertEqual(set(positions), {r['name'] for r in rows if r['summary'] is None})
        self.assertEqual(sum(row['disposition'] == 'accepted' for row in rows), 49)
        self.assertEqual({row['disposition'] for row in rows},
                         {'accepted', *self.grammar['reject']})
        accepted = {r['name'] for r in rows if r['disposition'] == 'accepted'}
        self.assertTrue({'W_mul32', 'form1', 'form2', 'form3'} <= accepted)
        self.assertGreaterEqual(sum(r['disposition'] == 'Unsupported' for r in rows), 3)
        seen = set()
        rules = patterns(self.grammar)
        for row in rows:
            with self.subTest(name=row['name']):
                try:
                    check_package(row['package'], self.grammar, self.support)
                    summary = check_fixture(row['source'], self.grammar, rules)
                except Refusal as error:
                    actual = (str(error), None, error.position)
                else:
                    actual = ('accepted', summary, None)
                    for step in summary['body']:
                        if isinstance(step[-1], list):
                            seen.add(step[-1][0])
                self.assertEqual(actual, (row['disposition'], row['summary'],
                                          positions.get(row['name'])))
        self.assertEqual(seen, set(self.grammar['call']))


# Fixture-only checks of the published summaries. No Rust frontend, plan,
# admission code or execution. Work on the small, trusted examples only.
class Refusal(Exception):
    def __init__(self, reason, position):
        super().__init__(reason)
        self.position = position


def require(condition, position, reason='TypeMismatch'):
    if not condition:
        raise Refusal(reason, position)


def check_package(changes, grammar, support):
    expected = dict(grammar['package'], version=grammar['version'],
                    schema_digest=(ROOT / 'digests.txt').read_text().split()[0])
    # Order by the published refusal table, independent of JSON key order.
    fields = dict(Version=('version', 'schema_digest'), SourceTree=('files',),
                  Entry=('entries', 'edition', 'crate_type'), Dependency=('dependencies',),
                  Feature=('features',), TargetFlag=('target_flags',))
    for reason in grammar['reject']:
        for key in fields.get(reason, ()):
            if key in changes:
                require(changes[key] == expected[key], key, reason)
        if reason == 'BuildScript':
            require('build.rs' not in changes.get('files', []), 'build.rs', reason)
        if reason == 'SupportDigest' and 'support_patch' in changes:
            value = changes['support_patch']
            data = bytearray(support)
            offset = value['offset']
            if not 0 <= offset < len(data) or data[offset] != value['before']:
                raise AssertionError('wrong support patch location')
            data[offset] = value['after']
            actual = hashlib.sha256(data).hexdigest()
            if actual != value['sha256']:
                raise AssertionError('wrong support patch hash')
            require(actual == grammar['support']['support.rs'], 'support.rs', reason)
    known = {key for keys in fields.values() for key in keys} | {'support_patch'}
    for key in changes:
        require(key in known, key, 'Unsupported')


def patterns(grammar):
    """Tokenize the fixed phrases in each production, including spaces and LF."""
    rules = {}
    for name, rhs in grammar['syntax'].items():
        if name == 'notation':
            continue
        literals = re.findall(r"'[^']*'|\bLF\b", rhs)
        rules[name] = [tuple(t.text for t in lex('\n' if s == 'LF' else s[1:-1])[:-1])
                       for s in literals]
    return rules


# A callee path is one table key. A misspelled key reports SupportCall
# at its start. A forbidden token inside the path keeps its own byte and class.
TOKEN_REFUSAL = {
    'string': 'Interpolation', 'comment': 'Interpolation',
    'number': 'Literal', 'char': 'Literal',
    'lifetime': 'Unsupported', 'raw_ident': 'Unsupported', 'bom': 'Unsupported',
    'shebang': 'Unsupported',
    'cfg_macro': 'ConditionalCompilation', 'macro': 'Macro',
    'foreign': 'ForeignCall', 'unlisted': 'SupportCall',
}
KEYWORD_REFUSAL = {
    'mod': 'ExtraModule', 'as': 'UncheckedCast', 'extern': 'ForeignCall',
    'unsafe': 'Unsafe', '$': 'Interpolation',
    **dict.fromkeys('fn use type static const struct enum trait impl union'.split(), 'ExtraItem'),
}


def classify_paths(tokens, calls):
    """Keep a forbidden invocation together, without raising past an earlier error."""
    i = 0
    while i < len(tokens):
        first = tokens[i]
        start = i + (first.text == '::')
        if tokens[start].kind not in ('ident', 'raw_ident'):
            yield first
            i += 1
            continue
        end = start + 1
        while tokens[end].text == '::' and tokens[end + 1].kind in ('ident', 'raw_ident'):
            end += 2
        # Classify before a prefix like Ok, v0 or W::bits32 can be consumed.
        # Comments and literals interrupt a path and remain separate tokens.
        if tokens[end].text == '!':
            end += 1
            name = ''.join(t.text for t in tokens[i:end])
            kind = 'cfg_macro' if name == 'cfg!' else 'macro'
            yield Token(kind, name, first.byte)
        elif end > i + 1 and tokens[end].text == '(':
            name = ''.join(t.text for t in tokens[i:end])
            if name in calls:
                yield from tokens[i:end]
            else:
                kind = 'foreign' if first.text == 'libc' else 'unlisted'
                yield Token(kind, name, first.byte)
        else:
            yield from tokens[i:end]
        i = end


class Cursor:
    """Consume exact tokens. A diagnostic never searches past a bad token."""

    def __init__(self, tokens):
        self.tokens = tokens
        self.i = 0

    @property
    def token(self):
        return self.tokens[self.i]

    def at(self, word):
        return self.token.text == word

    def take(self):
        token = self.token
        self.i += 1
        return token

    def expect(self, phrase, fallback='Unsupported'):
        for word in phrase:
            if not self.at(word):
                self.reject(fallback)
            self.take()

    def reject(self, fallback='Unsupported'):
        token = self.token
        # Spaces are significant. For a padded forbidden token (including
        # ' as '), report the construct itself, never accept the padding.
        if self.at(' '):
            following = self.tokens[self.i + 1]
            if following.kind in TOKEN_REFUSAL or following.text == 'as':
                token = following
        reason = TOKEN_REFUSAL.get(token.kind) or KEYWORD_REFUSAL.get(token.text)
        if not reason:
            rest = [t.text for t in self.tokens[self.i:self.i + 3]]
            if rest[:3] in (['#', '[', 'cfg'], ['#', '[', 'cfg_attr']):
                reason = 'ConditionalCompilation'
            elif rest[:2] == ['libc', '::']:
                reason = 'ForeignCall'
            elif self.at('pub') and rest[1:2] == [' '] and len(rest) > 2:
                reason = KEYWORD_REFUSAL.get(rest[2])
        raise Refusal(reason or fallback, token.byte)


def check_fixture(source, grammar, rules):
    return check_tokens(lex(source), grammar, rules)


def check_tokens(tokens, grammar, rules):
    tokens = list(classify_paths(tokens, grammar['call']))
    stream = Cursor(tokens)
    expect = stream.expect
    at = stream.at
    slots = {}
    carries = set()
    count = 0
    params, types, body, values = [], [], [], []

    def slot():
        if not re.fullmatch(r'v(?:0|[1-9][0-9]*)', stream.token.text):
            stream.reject('TypeMismatch')
        return stream.take()

    def fresh():
        var = slot()
        require(var.text == f'v{count}', var.byte, 'UnresolvedName')
        return var.text

    def define(var, kind):
        nonlocal count
        slots[var] = kind
        count += 1

    def use():
        var = slot()
        require(var.text in slots, var.byte, 'UnresolvedName')
        return var.text, slots[var.text]

    def scalar():
        choices = rules['type']
        parts = []
        while choices:
            choices = [p for p in choices if at(p[0])]
            if not choices:
                stream.reject('TypeMismatch')
            parts.append(stream.take().text)
            if any(len(p) == 1 for p in choices):
                return ''.join(parts)
            choices = [p[1:] for p in choices]

    def word(width):
        if not re.fullmatch(r'0x[0-9a-f]{%d}' % (width // 4), stream.token.text):
            stream.reject('Literal')
        return stream.take().text

    def callee():
        return at('W') or at('support') or (
            stream.token.kind == 'ident' and tokens[stream.i + 1].text == '::')

    def call():
        start = stream.token.byte
        if not callee():
            stream.reject()
        if not (at('W') or at('support')):
            stream.reject('SupportCall')
        namespace = stream.take().text
        expect(('::',), 'SupportCall')
        if stream.token.kind != 'ident':
            stream.reject('SupportCall')
        name = namespace + '::' + stream.take().text
        require(name in grammar['call'], start, 'SupportCall')
        spec = grammar['call'][name]
        result = spec['result']
        fallible = result.startswith('Result<')
        opening, separator, closing = rules['call']
        expect(opening, 'SupportCall')
        args = []
        element = None
        for kind in spec['args']:
            if args:
                expect(separator, 'TypeMismatch')
            pos = stream.token.byte
            if at(')'):
                raise Refusal('TypeMismatch', pos)
            if kind in ('word32', 'word64'):
                arg = word(int(kind[4:]))
            elif kind == 'fault':
                expect(rules['fault'][0], 'TypeMismatch')
                if stream.token.text not in grammar['typing']['variants']:
                    stream.reject('TypeMismatch')
                arg = 'support::Fault::' + stream.take().text
            else:
                arg, actual = use()
                if kind in ('&[E]', '&mut [E]'):
                    if name == 'support::len':
                        actual = actual.replace('&mut [', '&[')
                    element = actual.partition('[')[2].removesuffix(']')
                    require(kind.replace('E', element) == actual, pos)
                    if result == 'Result<E>':
                        result = f'Result<{element}>'
                else:
                    require(actual == (element if kind == 'E' else kind), pos)
            args.append(arg)
        expect(closing, 'TypeMismatch')
        if fallible:
            expect(rules['required_try'][0], 'SupportCall')
        elif at('?'):
            stream.reject('SupportCall')
        return [name, args, fallible], result[7:-1] if fallible else result

    def statement():
        if at('let'):
            begin, colon, assign, semi, lf = rules['bind']
            expect(begin)
            form = 'carry' if at('mut') else 'bind'
            if form == 'carry':
                expect(rules['carry'][0][len(begin):])
            var = fresh()
            expect(colon)
            kind = scalar()
            expect(assign)
            fields = [var, kind]
        elif stream.token.text.startswith('v'):
            form = 'update'
            assign, semi, lf = rules[form]
            pos = stream.token.byte
            var, kind = use()
            require(var in carries, pos)
            expect(assign)
            fields = [var]
        else:
            form, kind, fields = 'action', '()', []
            semi, lf = rules[form]
        pos = stream.token.byte
        if form == 'action' or (form == 'bind' and callee()):
            value, actual = call()
        elif form == 'bind' and stream.token.kind == 'number':
            width = 32 if len(stream.token.text) == 10 else 64
            value, actual = word(width), f'u{width}'
        elif form == 'bind' and stream.token.text in ('true', 'false'):
            value, actual = stream.take().text, 'bool'
        elif stream.token.text.startswith('v'):
            value, actual = use()
        else:
            stream.reject()
        expect(semi)
        require(kind == actual, pos)
        expect(lf)
        if form in ('bind', 'carry'):
            define(var, kind)
            if form == 'carry':
                carries.add(var)
        body.append([form, *fields, value])

    module, _, header, separator, arrow, opening, _, ok, close, _, end, lf = rules['source']
    for phrase in (module, lf, header):
        expect(phrase, 'Entry')
    drafts = False
    colon, shared, bracket, mutable, _ = rules['param']
    while not at(')'):
        if params:
            expect(separator, 'Entry')
        pos = stream.token.byte
        var = fresh()
        expect(colon, 'Entry')
        if at('&'):
            expect(shared[:1])
            prefix = mutable if at('mut') else shared
            expect(prefix[1:], 'TypeMismatch')
            kind = ''.join(prefix) + scalar() + ']'
            expect(bracket)
        else:
            kind = scalar()
        require(not drafts or kind.startswith('&mut ['), pos)
        drafts = kind.startswith('&mut [')
        define(var, kind)
        params.append(kind)
    expect(arrow, 'Entry')
    left, comma, right = rules['types']
    expect(left, 'Entry')
    while not at(')'):
        types.append(scalar())
        expect(comma, 'Entry')
    expect(right)
    expect(opening, 'Entry')
    expect(lf)

    scopes = []
    while scopes or not at('Ok'):
        if at('}') and scopes:
            previous, slots = scopes.pop()
            if previous == 'branch':
                expect(rules['branch'][3])
                scopes.append(('else', slots.copy()))
                body.append(['else'])
            else:
                expect(end)
                body.append(['end'])
        elif at('{'):
            expect(rules['block'][0])
            scopes.append(('block', slots.copy()))
            body.append(['block'])
        elif at('if'):
            expect(rules['branch'][0])
            pos = stream.token.byte
            condition, kind = use()
            require(kind == 'bool', pos)
            expect(rules['branch'][1])
            scopes.append(('branch', slots.copy()))
            body.append(['branch', condition])
        elif at('for'):
            begin, domain, brace, *_ = rules['loop']
            expect(begin)
            var = fresh()
            expect(domain)
            pos = stream.token.byte
            bound, kind = use()
            require(kind == 'i64', pos)
            expect(brace)
            scopes.append(('loop', slots.copy()))
            define(var, 'i64')
            body.append(['loop', var, domain[-2], bound])
        else:
            statement()
            continue
        expect(lf)

    expect(ok)
    left, comma, right = rules['values']
    expect(left)
    while not at(')'):
        pos = stream.token.byte
        var, actual = use()
        expect(comma)
        require(len(values) < len(types) and actual == types[len(values)], pos)
        values.append(var)
    require(len(values) == len(types), stream.token.byte)
    for phrase in (right, close, lf, end, lf):
        expect(phrase)
    if stream.token.kind != 'eof':
        stream.reject('TrailingBytes')
    return dict(params=params, body=body, types=types, values=values)


if __name__ == '__main__':
    unittest.main()
