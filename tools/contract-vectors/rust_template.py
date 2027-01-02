"""Check the Rust template fixtures against the grammar. Use --write to save."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import sys
import tomllib

if sys.flags.isolated:
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from audit import require
from generate import check_digests
from schema import BASE, digest

RUST = BASE / 'rust'
ZERO = '0x0000000000000000'


def entry(params=(), body='', returns=()):
    inputs = ', '.join(f'v{i}: {t}' for i, t in enumerate(params))
    types = ''.join(t + ',' for _, t in returns)
    values = ''.join(v + ',' for v, _ in returns)
    return (f'pub mod support;\npub fn entry<W: support::Words>({inputs}) '
            f'-> Result<({types}), support::Fault> {{\n{body}Ok(({values}))\n}}\n')


def accepted(name, params, body, returns, statements):
    summary = dict(params=params, body=statements, types=[t for _, t in returns],
                   values=[v for v, _ in returns])
    return dict(name=name, source=entry(params, body, returns), package={},
                disposition='accepted', summary=summary)


def terminal(callee, params, args, result, fallible, suffix=''):
    name = callee.replace('::', '_') + suffix
    call = f"{callee}({', '.join(args)})" + ('?' if fallible else '')
    expr = [callee, args, fallible]
    if result == '()':
        return accepted(name, params, call + ';\n', [], [['action', expr]])
    slot = f'v{len(params)}'
    return accepted(name, params, f'let {slot}: {result} = {call};\n',
                    [(slot, result)], [['bind', slot, result, expr]])


def terminals(variants):
    for width, word in [('32', '0x80000000'), ('64', '0x7ff8000000000001')]:
        f = 'W::F' + width
        yield terminal('W::bits' + width, [], [word], f, False)
        for op in ('add', 'sub', 'mul', 'div'):
            yield terminal('W::' + op + width, [f, f], ['v0', 'v1'], f, False)
    yield terminal('W::widen', ['W::F32'], ['v0'], 'W::F64', False)
    yield terminal('W::narrow', ['W::F64'], ['v0'], 'W::F32', False)
    yield terminal('W::exact32', ['i32'], ['v0'], 'W::F32', True)
    yield terminal('support::bits_i32', [], ['0xffffffff'], 'i32', False)
    yield terminal('support::bits_i64', [], ['0x8000000000000000'], 'i64', False)
    for op in ('add', 'sub', 'mul', 'quot', 'rem', 'lt', 'eq'):
        comparison = op in ('lt', 'eq')
        yield terminal('support::' + op, ['i64', 'i64'], ['v0', 'v1'],
                       'bool' if comparison else 'i64', not comparison)
        if op in ('add', 'sub', 'mul'):
            yield terminal('support::' + op + '_i32', ['i32', 'i32'], ['v0', 'v1'], 'i32', True)
    for t in ('i32', 'u32', 'u64'):
        yield terminal('support::scalar_' + t, ['i64'], ['v0'], t, True)
    for variant in variants:
        yield terminal('support::need', ['bool'], ['v0', 'support::Fault::' + variant],
                       '()', True, '_' + variant)
    yield terminal('support::len', ['&[u64]'], ['v0'], 'i64', True)
    yield terminal('support::read', ['&[i32]', 'i64'], ['v0', 'v1'], 'i32', True)
    yield terminal('support::write', ['i64', 'bool', '&mut [bool]'], ['v2', 'v0', 'v1'], '()', True)


def programs():
    yield accepted('empty', [], '', [], [])
    yield accepted('words', [],
                   'let v0: u32 = 0xabcdef01;\nlet v1: u64 = 0xffffffffffffffff;\n'
                   'let v2: bool = false;\nlet v3: bool = true;\n',
                   [('v3', 'bool'), ('v0', 'u32'), ('v2', 'bool'), ('v1', 'u64')],
                   [['bind', 'v0', 'u32', '0xabcdef01'], ['bind', 'v1', 'u64', '0xffffffffffffffff'],
                    ['bind', 'v2', 'bool', 'false'], ['bind', 'v3', 'bool', 'true']])
    yield accepted('branch', ['bool', 'i32', 'i32'],
                   'let mut v3: i32 = v1;\nif v0 {\nlet v4: i32 = v2;\nv3 = v4;\n'
                   '} else {\nlet v5: i32 = v1;\nv3 = v5;\n}\n', [('v3', 'i32')],
                   [['carry', 'v3', 'i32', 'v1'], ['branch', 'v0'],
                    ['bind', 'v4', 'i32', 'v2'], ['update', 'v3', 'v4'], ['else'],
                    ['bind', 'v5', 'i32', 'v1'], ['update', 'v3', 'v5'], ['end']])
    # Form 0 is W_mul32 in terminals().
    yield accepted('form1', ['W::F32', 'W::F32', 'W::F32'],
                   'let mut v3: W::F32 = v0;\n{\nlet v4: W::F32 = W::mul32(v1, v2);\n'
                   'let v5: W::F32 = W::add32(v3, v4);\nv3 = v5;\n}\n', [('v3', 'W::F32')],
                   [['carry', 'v3', 'W::F32', 'v0'], ['block'],
                    ['bind', 'v4', 'W::F32', ['W::mul32', ['v1', 'v2'], False]],
                    ['bind', 'v5', 'W::F32', ['W::add32', ['v3', 'v4'], False]],
                    ['update', 'v3', 'v5'], ['end']])
    yield accepted('form2', ['&[W::F64]', '&mut [W::F64]'],
                   'let v2: i64 = support::len(v0)?;\nlet v3: i64 = support::len(v1)?;\n'
                   'let v4: bool = support::eq(v2, v3);\nsupport::need(v4, support::Fault::ShapeMismatch)?;\n'
                   'for v5 in 0x0000000000000000..v2 {\nlet v6: W::F64 = support::read(v0, v5)?;\n'
                   'let v7: W::F64 = W::mul64(v6, v6);\nsupport::write(v1, v5, v7)?;\n}\n', [],
                   [['bind', 'v2', 'i64', ['support::len', ['v0'], True]],
                    ['bind', 'v3', 'i64', ['support::len', ['v1'], True]],
                    ['bind', 'v4', 'bool', ['support::eq', ['v2', 'v3'], False]],
                    ['action', ['support::need', ['v4', 'support::Fault::ShapeMismatch'], True]],
                    ['loop', 'v5', ZERO, 'v2'],
                    ['bind', 'v6', 'W::F64', ['support::read', ['v0', 'v5'], True]],
                    ['bind', 'v7', 'W::F64', ['W::mul64', ['v6', 'v6'], False]],
                    ['action', ['support::write', ['v1', 'v5', 'v7'], True]], ['end']])
    yield accepted('form3', ['&[i32]'],
                   'let v1: i64 = support::len(v0)?;\nlet v2: i64 = support::bits_i64(0x0000000000000000);\n'
                   'let v3: bool = support::lt(v2, v1);\nsupport::need(v3, support::Fault::EmptyAxis)?;\n'
                   'let v4: i32 = support::read(v0, v2)?;\nlet v5: i32 = support::scalar_i32(v1)?;\n'
                   'let v6: i32 = support::add_i32(v4, v5)?;\n', [('v6', 'i32')],
                   [['bind', 'v1', 'i64', ['support::len', ['v0'], True]],
                    ['bind', 'v2', 'i64', ['support::bits_i64', [ZERO], False]],
                    ['bind', 'v3', 'bool', ['support::lt', ['v2', 'v1'], False]],
                    ['action', ['support::need', ['v3', 'support::Fault::EmptyAxis'], True]],
                    ['bind', 'v4', 'i32', ['support::read', ['v0', 'v2'], True]],
                    ['bind', 'v5', 'i32', ['support::scalar_i32', ['v1'], True]],
                    ['bind', 'v6', 'i32', ['support::add_i32', ['v4', 'v5'], True]]])


def refused(name, reason, source, **package):
    return dict(name=name, source=source, package=package, disposition=reason, summary=None)


def package_cases(support):
    root = entry()
    yield refused('version', 'Version', root, version='rust-template@2')
    yield refused('schema', 'Version', root, schema_digest='00' * 32)
    yield refused('build_script', 'BuildScript', root, files=['build.rs', 'lib.rs', 'support.rs'])
    yield refused('extra_file', 'SourceTree', root, files=['lib.rs', 'other.rs', 'support.rs'])
    yield refused('file_order', 'SourceTree', root, files=['support.rs', 'lib.rs'])
    yield refused('duplicate_path', 'SourceTree', root, files=['lib.rs', 'lib.rs', 'support.rs'])
    yield refused('entry_list', 'Entry', root, entries=['entry', 'second'])
    yield refused('edition', 'Entry', root, edition='2021')
    yield refused('crate_type', 'Entry', root, crate_type='bin')
    yield refused('dependency', 'Dependency', root, dependencies=['extra'])
    yield refused('feature', 'Feature', root, features=['fast'])
    yield refused('target_flag', 'TargetFlag', root, target_flags=['-Ctarget-cpu=native'])
    # Change a comment byte, leaving support behavior alone.
    offset = support.index(b'Fixed')
    changed = support[:offset] + b'f' + support[offset + 1:]
    pin = sha256(changed).hexdigest()
    require(pin != sha256(support).hexdigest(), 'unchanged support digest')
    yield refused('support_byte', 'SupportDigest', root,
                  support_patch=dict(offset=offset, before=ord('F'), after=ord('f'), sha256=pin))


def source_cases():
    root = entry()
    yield refused('entry_header', 'Entry', root.replace('fn entry', 'fn other'))
    yield refused('module', 'ExtraModule', root + 'mod other;\n')
    yield refused('function', 'ExtraItem', root + 'fn other() {}\n')
    yield refused('trailing_space', 'TrailingBytes', root + ' ')
    yield refused('trailing_nul', 'TrailingBytes', root + '\0')
    for name, reason, body in [
        ('user_text', 'Interpolation', 'let v0: u32 = ${user_value};'),
        ('string', 'Interpolation', 'let v0: u32 = "input";'),
        ('comment', 'Interpolation', '// input'),
        ('unbound', 'UnresolvedName', 'let v0: u32 = v1;'),
        ('self_reference', 'UnresolvedName', 'let v0: u32 = v0;'),
        ('gap', 'UnresolvedName', 'let v1: bool = true;'),
        ('duplicate', 'UnresolvedName', 'let v0: bool = true;\nlet v0: bool = false;'),
        ('escaped', 'UnresolvedName', '{\nlet v0: bool = true;\n}\nlet v1: bool = v0;'),
        ('dead_arm', 'UnresolvedName', 'let v0: bool = true;\nif v0 {\n} else {\nlet v1: bool = v2;\n}'),
        ('binder', 'TypeMismatch', 'let v0: bool = true;\nlet v1: i64 = v0;'),
        ('immutable', 'TypeMismatch', 'let v0: bool = true;\nv0 = v0;'),
        ('arity', 'TypeMismatch', 'let v0: i64 = support::add()?;'),
        ('suffix', 'Literal', 'let v0: u32 = 0x00000000u32;'),
        ('short_word', 'Literal', 'let v0: u32 = 0x0000000;'),
        ('upper_digit', 'Literal', 'let v0: u32 = 0x0000000A;'),
        ('cast', 'UncheckedCast', 'let v0: u32 = 0x00000001;\nlet v1: u64 = v0 as u64;'),
        ('cfg', 'ConditionalCompilation', '#[cfg(test)]\nlet v0: bool = true;'),
        ('macro', 'Macro', 'panic!();'),
        ('foreign_call', 'ForeignCall', 'let v0: i32 = libc::getpid();'),
        ('unsafe', 'Unsafe', 'unsafe {\n}'),
        ('unknown_call', 'SupportCall', 'let v0: i64 = support::other();'),
        ('missing_try', 'SupportCall', 'let v0: bool = true;\nsupport::need(v0, support::Fault::NotExact);'),
        ('extra_try', 'SupportCall', 'let v0: W::F32 = W::bits32(0x00000000)?;'),
        ('closure', 'Unsupported', '|| {};'),
        ('loop_label', 'Unsupported', "let v0: i64 = support::bits_i64(0x0000000000000000);\n"
                                      "'outer: for v1 in 0x0000000000000000..v0 {\n}"),
        ('match', 'Unsupported', 'match true { true => (), false => () }'),
    ]:
        yield refused(name, reason, entry(body=body + '\n'))
    yield refused('return_type', 'TypeMismatch', entry(['bool'], returns=[('v0', 'u64')]))
    yield refused('draft_read', 'TypeMismatch',
                  entry(['i64', '&mut [bool]'], 'let v2: bool = support::read(v1, v0)?;\n'
                        'support::write(v1, v0, v2)?;\n'))
    yield refused('wrong_element', 'TypeMismatch',
                  entry(['i64', 'u32', '&mut [bool]'], 'support::write(v2, v0, v1)?;\n'))


def check_call(grammar, slots, expr, result):
    callee, args, fallible = expr
    signature = grammar['call'][callee]
    element = None
    for arg, kind in zip(args, signature['args'], strict=True):
        if kind in ('word32', 'word64'):
            require(arg.startswith('0x') and len(arg[2:]) == int(kind[4:]) // 4 and
                    all(ch in '0123456789abcdef' for ch in arg[2:]), callee)
        elif kind == 'fault':
            require(arg in ['support::Fault::' + v for v in grammar['typing']['variants']], callee)
        elif kind.endswith('[E]'):
            actual = slots[arg]
            element = actual.partition('[')[2].removesuffix(']')
            if callee == 'support::len':
                actual = actual.replace('&mut ', '&')
            require(actual == kind.replace('E', element), callee)
        else:
            require(slots[arg] == (element if kind == 'E' else kind), callee)
    expected = signature['result'].replace('E', element or 'E')
    require(expected == (f'Result<{result}>' if fallible else result), callee)
    return f"{callee}({', '.join(args)})" + ('?' if fallible else '')


def check_summary(grammar, row):
    summary = row['summary']
    slots = {f'v{i}': t for i, t in enumerate(summary['params'])}
    lines = row['source'].splitlines()[2:-2]
    for line, statement in zip(lines, summary['body'], strict=True):
        kind, *args = statement
        if kind in ('bind', 'carry'):
            slot, t, expr = args
            require(slot == f'v{len(slots)}', row['name'])
            if isinstance(expr, list):
                expr = check_call(grammar, slots, expr, t)
            elif expr.startswith('v'):
                require(slots[expr] == t, row['name'])
            prefix = 'let mut' if kind == 'carry' else 'let'
            expected = f'{prefix} {slot}: {t} = {expr};'
            slots[slot] = t
        elif kind == 'action':
            expected = check_call(grammar, slots, args[0], '()') + ';'
        elif kind == 'loop':
            slot, start, bound = args
            require(slot == f'v{len(slots)}' and start == ZERO and slots[bound] == 'i64', row['name'])
            slots[slot] = 'i64'
            expected = f'for {slot} in {start}..{bound} {{'
        elif kind == 'branch':
            require(slots[args[0]] == 'bool', row['name'])
            expected = f'if {args[0]} {{'
        elif kind == 'update':
            require(slots[args[0]] == slots[args[1]], row['name'])
            expected = f'{args[0]} = {args[1]};'
        else:
            expected = {'block': '{', 'else': '} else {', 'end': '}'}[kind]
        require(line == expected, row['name'])
    require([slots[v] for v in summary['values']] == summary['types'], row['name'])


def vectors():
    raw = (RUST / 'grammar.toml').read_bytes()
    schema = digest('w1 contracts/1 schema', (BASE / 'README.md').read_bytes(), raw)
    check_digests(RUST, {'grammar.toml': schema})
    grammar = tomllib.loads(raw.decode())
    support = (RUST / 'support.rs').read_bytes()
    pin = sha256(support).hexdigest()
    require(grammar['support'] == {'support.rs': pin}, f'Check support.rs SHA-256 {pin}')
    calls = list(terminals(grammar['typing']['variants']))
    require({r['summary']['body'][0][-1][0] for r in calls} == set(grammar['call']), 'signatures')
    positive = calls + list(programs())
    names = {r['name'] for r in positive}
    for form in grammar['forms']:
        require(('W_mul32' if form == '0' else 'form' + form) in names, f'form {form}')
    for row in positive:
        check_summary(grammar, row)
    negative = [*package_cases(support), *source_cases()]
    require({r['disposition'] for r in negative} == set(grammar['reject']), 'refusal coverage')
    require(sum(r['disposition'] == 'Unsupported' for r in negative) >= 3, 'default refusal')
    rows = positive + negative
    require(len({r['name'] for r in rows}) == len(rows), 'duplicate name')
    require(len({(r['source'], json.dumps(r['package'])) for r in rows}) == len(rows), 'duplicate input')
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write', action='store_true')
    args = parser.parse_args()
    rows = vectors()
    path = BASE / 'vectors/rust-template.jsonl'
    data = ''.join(json.dumps(row, separators=(',', ':')) + '\n' for row in rows).encode()
    if args.write:
        path.write_bytes(data)
    if not path.exists() or path.read_bytes() != data:
        raise SystemExit(f'Check {path.name} against regenerated vectors.')
    count = sum(r['disposition'] == 'accepted' for r in rows)
    print(f'{count} accepted, {len(rows) - count} refused, grammar digest and support pin match')


if __name__ == '__main__':
    main()
