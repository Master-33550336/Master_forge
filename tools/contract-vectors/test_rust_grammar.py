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

    def test_vectors(self):
        vectors = BASE / 'vectors/rust-template.jsonl'
        rows = [json.loads(line) for line in vectors.read_bytes().splitlines()]
        self.assertEqual(len({row['name'] for row in rows}), len(rows))
        self.assertEqual(len(rows), 96)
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
                    actual = (str(error), None)
                else:
                    actual = ('accepted', summary)
                    for step in summary['body']:
                        if isinstance(step[-1], list):
                            seen.add(step[-1][0])
                self.assertEqual(actual, (row['disposition'], row['summary']))
        self.assertEqual(seen, set(self.grammar['call']))


# Fixture-only checks of the published summaries. No Rust frontend, plan,
# admission code or execution. Work on the small, trusted examples only.
class Refusal(Exception):
    def __init__(self, reason, position=None):
        super().__init__(reason)
        self.position = position


def require(condition, reason='TypeMismatch'):
    if not condition:
        raise Refusal(reason)


def check_package(changes, grammar, support):
    expected = dict(grammar['package'], version=grammar['version'],
                    schema_digest=(ROOT / 'digests.txt').read_text().split()[0])
    reasons = dict(version='Version', schema_digest='Version', files='SourceTree',
                   entries='Entry', edition='Entry', crate_type='Entry',
                   dependencies='Dependency', features='Feature', target_flags='TargetFlag')
    require('build.rs' not in changes.get('files', []), 'BuildScript')
    for key, value in changes.items():
        if key == 'support_patch':
            data = bytearray(support)
            offset = value['offset']
            if not 0 <= offset < len(data) or data[offset] != value['before']:
                raise AssertionError('wrong support patch location')
            data[offset] = value['after']
            actual = hashlib.sha256(data).hexdigest()
            if actual != value['sha256']:
                raise AssertionError('wrong support patch hash')
            require(actual == grammar['support']['support.rs'], 'SupportDigest')
        else:
            require(key in reasons, 'Unsupported')
            require(value == expected[key], reasons[key])


def patterns(grammar):
    """Expand the contract's byte expressions for individual fixture lines."""
    syntax = grammar['syntax']
    leaves = {'LF': r'\n', 'callee': '|'.join(map(re.escape, grammar['call'])),
              'variant': '|'.join(grammar['typing']['variants'])}
    symbols = {'[': '(?:', ']': ')?', '{': '(?:', '}': ')*', '(': '(?:', ')': ')', '|': '|'}

    def expand(rhs, captures=()):
        parts = []
        for token in re.findall(r"'[^']*'|\w+|\S", rhs):
            if token.startswith("'"):
                parts.append(re.escape(token[1:-1]))
            elif token in symbols:
                parts.append(symbols[token])
            else:
                group = '(' if token in captures else '(?:'
                parts.append(group + rule(token) + ')')
        return ''.join(parts)

    def rule(name):
        if name not in leaves:
            leaves[name] = expand(syntax[name])
        return leaves[name]

    result = {}
    for name in ('source', 'block', 'branch', 'loop'):
        for index, section in enumerate(syntax[name].split(' body ')):
            result[name, index] = re.compile(expand(section, {'slot', 'types', 'values'}))
    for name in ('param', 'bind', 'carry', 'update', 'action'):
        result[name] = re.compile(expand(syntax[name], {'slot', 'type', 'word', 'call'}))
    result['branch_end', 1] = result.pop(('branch', 2))
    result['initializer'] = re.compile(expand(syntax['bind'].split(' (slot')[0]))
    for word in ('word32', 'word64'):
        result[word] = re.compile(rule(word) + r'(?!\w)')
    result['slot'] = re.compile(rule('slot'))
    return result


def malformed_line(line, offset, rules):
    # Diagnose at the first unmatched construct. Never scan ahead for a token
    # inside an expression whose enclosing construct was already refused.
    prefix = rules['initializer'].match(line)
    start = prefix.end() if prefix else 0
    if line.startswith('0x', start):
        word = rules['word64'].match(line, start) or rules['word32'].match(line, start)
        if not word:
            raise Refusal('Literal', offset + start)
        start = word.end()
    elif slot := rules['slot'].match(line, start):
        start = slot.end()
    rest = line[start:]
    if rest.startswith(' as '):
        raise Refusal('UncheckedCast', offset + start + 1)
    for fragment, reason in [
        (r'\$\{|//|"', 'Interpolation'), (r'#\[cfg', 'ConditionalCompilation'),
        (r'\w+!', 'Macro'), (r'libc::', 'ForeignCall'), (r'unsafe ', 'Unsafe'),
        (r'(support|W)::', 'SupportCall'),
    ]:
        if re.match(fragment, rest):
            raise Refusal(reason, offset + start)
    raise Refusal('Unsupported', offset + start)


def check_fixture(source, grammar, patterns_by_line):
    lines = source.splitlines(keepends=True)
    header = patterns_by_line['source', 0].fullmatch(''.join(lines[:2]))
    require(header, 'Entry')
    types = header[1][1:-1].split(',')[:-1]
    params = []
    body = []
    slots = {}
    carries = set()
    scopes = []
    count = 0

    def define(slot, kind):
        nonlocal count
        require(slot == f'v{count}', 'UnresolvedName')
        slots[slot] = kind
        count += 1

    def lookup(slot):
        require(slot in slots, 'UnresolvedName')
        return slots[slot]

    def call(text):
        name, tail = text.split('(', 1)
        args = tail.split(')', 1)[0]
        args = args.split(', ') if args else []
        spec = grammar['call'][name]
        result = spec['result']
        fallible = result.startswith('Result<')
        require(text.endswith('?') == fallible, 'SupportCall')
        require(len(args) == len(spec['args']))
        element = None
        for arg, kind in zip(args, spec['args']):
            if kind in ('word32', 'word64'):
                require(patterns_by_line[kind].fullmatch(arg), 'Literal')
            elif kind == 'fault':
                require(arg.startswith('support::Fault::'))
            else:
                actual = lookup(arg)
                if kind in ('&[E]', '&mut [E]'):
                    if name == 'support::len':
                        actual = actual.replace('&mut [', '&[')
                    element = actual.partition('[')[2].removesuffix(']')
                    require(kind.replace('E', element) == actual)
                    if result == 'Result<E>':
                        result = f'Result<{element}>'
                else:
                    require(actual == (element if kind == 'E' else kind))
        return [name, args, fallible], result[7:-1] if fallible else result

    drafts = False
    for match in patterns_by_line['param'].finditer(header[0]):
        slot, kind = match[0].split(': ')
        require(not drafts or kind.startswith('&mut ['))
        drafts = kind.startswith('&mut [')
        define(slot, kind)
        params.append(kind)

    index = 2
    while index < len(lines) and not lines[index].startswith('Ok('):
        line = lines[index]
        index += 1
        if scopes and patterns_by_line[scopes[-1][0], 1].fullmatch(line):
            previous, slots = scopes.pop()
            if previous == 'branch':
                scopes.append(('branch_end', slots.copy()))
                body.append(['else'])
            else:
                body.append(['end'])
            continue
        for name in ('block', 'branch', 'loop'):
            match = patterns_by_line[name, 0].fullmatch(line)
            if match:
                scopes.append((name, slots.copy()))
                if name == 'loop':
                    var, bound = match.groups()
                    require(lookup(bound) == 'i64')
                    define(var, 'i64')
                    body.append(['loop', var, line.split(' in ')[1].split('..')[0], bound])
                else:
                    if name == 'branch':
                        require(lookup(match[1]) == 'bool')
                    body.append([name, *match.groups()])
                break
        else:
            if match := patterns_by_line['bind'].fullmatch(line):
                var, kind, *options = match.groups()
                value, = [v for v in options if v]
                if '(' in value:
                    value, actual = call(value)
                elif value.startswith('v'):
                    actual = lookup(value)
                elif value.startswith('0x'):
                    actual = 'u32' if patterns_by_line['word32'].fullmatch(value) else 'u64'
                else:
                    actual = 'bool'
                require(kind == actual)
                define(var, kind)
                body.append(['bind', var, kind, value])
            elif match := patterns_by_line['action'].fullmatch(line):
                value, kind = call(match[1])
                require(kind == '()')
                body.append(['action', value])
            elif match := patterns_by_line['carry'].fullmatch(line):
                var, kind, seed = match.groups()
                require(lookup(seed) == kind)
                define(var, kind)
                carries.add(var)
                body.append(['carry', var, kind, seed])
            elif match := patterns_by_line['update'].fullmatch(line):
                var, value = match.groups()
                require(lookup(var) == lookup(value) and var in carries)
                body.append(['update', var, value])
            else:
                malformed_line(line, len(''.join(lines[:index-1]).encode()), patterns_by_line)
    end = patterns_by_line['source', 1].fullmatch(''.join(lines[index:index+2]))
    require(not scopes and end, 'Unsupported')
    values = end[1][1:-1].split(',')[:-1]
    require([lookup(v) for v in values] == types)
    tail = ''.join(lines[index+2:])
    require(not tail.startswith('mod '), 'ExtraModule')
    require(not tail.startswith('fn '), 'ExtraItem')
    require(not tail, 'TrailingBytes')
    return dict(params=params, body=body, types=types, values=values)


if __name__ == '__main__':
    unittest.main()
