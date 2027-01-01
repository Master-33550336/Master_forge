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
    for name in ('branch', 'loop'):
        prefix = syntax[name].split(' body ')[0].rsplit('slot', 1)[0]
        result[name, 'prefix'] = re.compile(expand(prefix, {'slot'}))
    # Keep full productions as the acceptance test. Prefix matches locate
    # errors even when a later token prevents the whole line from matching.
    for name in ('bind', 'carry', 'update'):
        prefix = syntax[name].partition("' = '")[0] + "' = '"
        result[name, 'prefix'] = re.compile(expand(prefix, {'slot', 'type'}))
    for name in ('slot', 'word32', 'word64', 'fault', 'word'):
        result[name] = re.compile('(?:' + rule(name) + r')(?!\w)')
    result['callee'] = re.compile('(?:' + rule('callee') + r')\(')
    return result


def unexpected(line, start, offset, fallback='Unsupported'):
    # Only inspect the next construct. Never search inside a rejected one.
    rest = line[start:]
    if rest.startswith(' ') and rest.lstrip().startswith(('as ', '//', '/*')):
        start += len(rest) - len(rest.lstrip())
        rest = line[start:]
    for fragment, reason in [
        (r'\$\{|//|/\*|"', 'Interpolation'),
        (r'(?:pub )?mod\b', 'ExtraModule'),
        (r'(?:pub )?(?:fn|use|type|static|const|struct|enum|trait|impl)\b', 'ExtraItem'),
        (r'0[xX]', 'Literal'), (r'as\b', 'UncheckedCast'),
        (r'#\[cfg|cfg!', 'ConditionalCompilation'), (r'(?:\w+::)*\w+!', 'Macro'),
        (r'libc::|extern\b', 'ForeignCall'), (r'unsafe\b', 'Unsafe'),
        (r'(support|W)::', 'SupportCall'),
    ]:
        if re.match(fragment, rest):
            raise Refusal(reason, offset + start)
    raise Refusal(fallback, offset + start)


def check_fixture(source, grammar, patterns_by_line):
    rules = patterns_by_line
    lines = source.splitlines(keepends=True)
    head = ''.join(lines[:2])
    header = rules['source', 0].fullmatch(head)
    if not header:
        # The fixed module and entry name precede all parameters.
        expected = 'pub mod support;\npub fn entry<W: support::Words>('
        at = next((i for i, (a, b) in enumerate(zip(expected, head)) if a != b),
                  min(len(expected), len(head)))
        unexpected(head, at, 0, 'Entry')
    types = header[1][1:-1].split(',')[:-1]
    params = []
    body = []
    slots = {}
    carries = set()
    scopes = []
    count = 0

    def fresh(slot, at):
        require(slot == f'v{count}', at, 'UnresolvedName')

    def define(slot, kind):
        nonlocal count
        slots[slot] = kind
        count += 1

    def lookup(slot, at):
        require(slot in slots, at, 'UnresolvedName')
        return slots[slot]

    def call(line, start, offset):
        callee = rules['callee'].match(line, start)
        if not callee:
            unexpected(line, start, offset)
        name = callee[0][:-1]
        pos = callee.end()
        spec = grammar['call'][name]
        result = spec['result']
        fallible = result.startswith('Result<')
        args = []
        element = None
        for kind in spec['args']:
            if args:
                if not line.startswith(', ', pos):
                    unexpected(line, pos, offset, 'TypeMismatch')
                pos += 2
            token = kind if kind in ('word32', 'word64', 'fault') else 'slot'
            match = rules[token].match(line, pos)
            if not match:
                unexpected(line, pos, offset, 'TypeMismatch')
            arg = match[0]
            if token == 'slot':
                actual = lookup(arg, offset + pos)
                if kind in ('&[E]', '&mut [E]'):
                    if name == 'support::len':
                        actual = actual.replace('&mut [', '&[')
                    element = actual.partition('[')[2].removesuffix(']')
                    require(kind.replace('E', element) == actual, offset + pos)
                    if result == 'Result<E>':
                        result = f'Result<{element}>'
                else:
                    require(actual == (element if kind == 'E' else kind), offset + pos)
            args.append(arg)
            pos = match.end()
        if not line.startswith(')', pos):
            unexpected(line, pos, offset, 'TypeMismatch')
        pos += 1
        require(line.startswith('?', pos) == fallible, offset + pos, 'SupportCall')
        return [name, args, fallible], result[7:-1] if fallible else result, pos + int(fallible)

    drafts = False
    for match in rules['param'].finditer(head):
        slot, kind = match[0].split(': ')
        fresh(slot, match.start())
        require(not drafts or kind.startswith('&mut ['), match.start())
        drafts = kind.startswith('&mut [')
        define(slot, kind)
        params.append(kind)

    def statement(line, offset):
        # A binder must be fresh before checking its initializer, but is
        # visible only afterwards. The same ordering applies to loop bounds.
        for name in ('branch', 'loop'):
            prefix = rules[name, 'prefix'].match(line)
            if prefix:
                if name == 'loop':
                    fresh(prefix[1], offset + prefix.start(1))
                operand = rules['slot'].match(line, prefix.end())
                if not operand:
                    unexpected(line, prefix.end(), offset)
                at = offset + operand.start()
                require(lookup(operand[0], at) == ('bool' if name == 'branch' else 'i64'), at)
                unexpected(line, operand.end(), offset)
        for name in ('bind', 'carry', 'update'):
            prefix = rules[name, 'prefix'].match(line)
            if prefix:
                var = prefix[1]
                at = offset + prefix.start(1)
                if name == 'update':
                    kind = lookup(var, at)
                    require(var in carries, at)
                else:
                    fresh(var, at)
                    kind = prefix[2]
                break
        else:
            name, kind, prefix = 'action', '()', None
        start = prefix.end() if prefix else 0
        if prefix and (slot := rules['slot'].match(line, start)):
            value, pos = slot[0], slot.end()
            actual = lookup(value, offset + start)
        elif name == 'bind' and (word := rules['word'].match(line, start)):
            value, pos = word[0], word.end()
            actual = 'bool'
            if value.startswith('0x'):
                actual = 'u32' if rules['word32'].fullmatch(value) else 'u64'
        elif name in ('bind', 'action'):
            value, actual, pos = call(line, start, offset)
        else:
            unexpected(line, start, offset)
        # A cast or another suffix prevents the expression from being complete.
        if not line.startswith(';', pos):
            unexpected(line, pos, offset)
        require(kind == actual, offset + start)
        if not rules[name].fullmatch(line):
            unexpected(line, pos + 1, offset)
        if name in ('bind', 'carry'):
            define(var, kind)
            if name == 'carry':
                carries.add(var)
        body.append([name, *(prefix.groups() if prefix else ()), value])

    index = 2
    offset = len(head)
    while index < len(lines) and not lines[index].startswith('Ok('):
        line = lines[index]
        index += 1
        if scopes and rules[scopes[-1][0], 1].fullmatch(line):
            previous, slots = scopes.pop()
            if previous == 'branch':
                scopes.append(('branch_end', slots.copy()))
                body.append(['else'])
            else:
                body.append(['end'])
        else:
            for name in ('block', 'branch', 'loop'):
                match = rules[name, 0].fullmatch(line)
                if match:
                    scopes.append((name, slots.copy()))
                    if name == 'loop':
                        var, bound = match.groups()
                        fresh(var, offset + match.start(1))
                        at = offset + match.start(2)
                        require(lookup(bound, at) == 'i64', at)
                        define(var, 'i64')
                        body.append(['loop', var, line.split(' in ')[1].split('..')[0], bound])
                    else:
                        if name == 'branch':
                            at = offset + match.start(1)
                            require(lookup(match[1], at) == 'bool', at)
                        body.append([name, *match.groups()])
                    break
            else:
                statement(line, offset)
        # All consumed bytes are ASCII by construction.
        offset += len(line)
    footer = ''.join(lines[index:index+2])
    require(not scopes and footer.startswith('Ok(('), offset, 'Unsupported')
    pos = len('Ok((')
    values = []
    while not footer.startswith(')', pos):
        slot = rules['slot'].match(footer, pos)
        if not slot:
            unexpected(footer, pos, offset)
        actual = lookup(slot[0], offset + pos)
        if not footer.startswith(',', slot.end()):
            unexpected(footer, slot.end(), offset)
        require(len(values) < len(types) and actual == types[len(values)], offset + pos)
        values.append(slot[0])
        pos = slot.end() + 1
    require(len(values) == len(types), offset + pos)
    end = rules['source', 1].fullmatch(footer)
    if not end:
        for byte in '))\n}\n':
            if not footer.startswith(byte, pos):
                unexpected(footer, pos, offset)
            pos += 1
        raise Refusal('Unsupported', offset + pos)
    tail = ''.join(lines[index+2:])
    if tail:
        unexpected(tail, 0, offset + end.end(), 'TrailingBytes')
    return dict(params=params, body=body, types=types, values=values)


if __name__ == '__main__':
    unittest.main()
