"""Replay published fixtures against compiled test executables."""
from argparse import ArgumentParser
from pathlib import Path
from tempfile import TemporaryFile
import os
import subprocess
import sys

HERE = Path(__file__).resolve().parent


def generate(out, name, *args):
    subprocess.run([sys.executable, '-B', HERE / (name + '.py'), *args], check=True,
                   env=dict(os.environ, PYTHONPATH=str(HERE.parent / 'air-se3-vectors')), stdout=out)


def replay(source, *cmd, **env):
    source.seek(0)
    print('Running', *cmd, flush=True)
    if '--exact' in cmd:
        result = subprocess.run(cmd, stdin=source, env=dict(os.environ, **env),
                                stdout=subprocess.PIPE, text=True)
        print(result.stdout, end='')
        result.check_returncode()
        assert 'test result: ok. 1 passed;' in result.stdout
    else:
        subprocess.run(cmd, stdin=source, check=True, env=dict(os.environ, **env))


def expected_traces():
    for arm in range(2):
        for order in range(2):
            # Only the second arm reaches the competing write and fault,
            # and only after a successful loop exit.
            suffix = ('WE' if order == 0 else 'E') if arm else ''
            for maximum in (0, 1, 3):
                rounds = 'TC' * maximum
                outcomes = [(0, 'F' + suffix), (maximum, rounds + 'F' + suffix),
                            (maximum, rounds + 'B'), (0, 'D')]
                for condition, (commits, events) in enumerate(outcomes):
                    yield f'{arm} {order} {maximum} {condition} {commits} {events}'


def main():
    if not __debug__ or os.getenv('PYTHONOPTIMIZE'):
        raise SystemExit('Run Python with assertions enabled')
    parser = ArgumentParser(description=__doc__)
    parser.add_argument('examples', type=Path)
    parser.add_argument('air_tests', type=Path)
    parser.add_argument('platform_tests', type=Path)
    args = parser.parse_args()
    subprocess.run([sys.executable, '-B', HERE.parent / 'air-se3-vectors/check.py'], check=True)
    air = args.examples / 'air_replay'
    with TemporaryFile() as direct, TemporaryFile() as local, TemporaryFile() as mixed:
        for name in ('inputs', 'cross', 'whole', 'registration', 'orders', 'views', 'generated'):
            generate(direct, name)
        for name in ('counts', 'binders', 'boundaries', 'stages', 'local_rows', 'uses',
                     'scenario_checks', 'expressions'):
            generate(local, name)
        for name in ('definitions', 'readers'):
            generate(mixed, name)
        mixed.seek(0)
        for line in mixed:
            mode = line.split(b'\t', 2)[1]
            assert mode in (b'local', b'program')
            (local if mode == b'local' else direct).write(line)
        replay(direct, air)
        replay(local, args.air_tests, '--exact', 'se3::admission::replay::local_corpus',
               '--nocapture', MF_LOCAL_CORPUS='1')
    with TemporaryFile() as records:
        generate(records, 'stored')
        replay(records, args.platform_tests, '--exact', 'store::record::refusals::stored_corpus',
               '--nocapture', MF_STORED_CORPUS='1')
    with TemporaryFile() as records:
        generate(records, 'regions')
        replay(records, args.examples / 'record_replay')
    with TemporaryFile() as chains:
        generate(chains, 'regions', 'side')
        replay(chains, args.examples / 'side_replay', args.platform_tests)
    generate(sys.stdout, 'worked', args.platform_tests, args.examples / 'ordered_fixture')
    traces = args.examples / 'ordered_traces'
    assert subprocess.check_output([traces], text=True).splitlines() == list(expected_traces())
    with TemporaryFile() as expected:
        generate(expected, 'switches')
        expected.seek(0)
        assert subprocess.check_output([traces, 'switch']) == expected.read()
    with TemporaryFile() as graphs:
        generate(graphs, 'identity')
        for order in range(3):
            replay(graphs, air, str(order))


if __name__ == '__main__':
    main()
