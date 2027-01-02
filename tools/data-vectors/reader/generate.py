"""Run python3 -I generate.py to regenerate the independent position examples."""
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cases
import ids
import reader

OUT = ids.ROOT / 'workers/data/tests/independent/reader.jsonl'


def vectors():
    accepted = {}
    for spec, reason in cases.cases():
        name, world = spec['case'], spec['world']
        try:
            result = reader.run(spec)
        except reader.Refused as error:
            if str(error) != reason:
                raise AssertionError((name, reason, str(error))) from error
            result = dict(refused=reason)
        else:
            if reason:
                raise AssertionError(f'{name} should refuse {reason}')
            accepted[name, world] = spec
            if name in ('arm_11', 'branch_31', 'live'):
                peer = {'arm_11':'arm_53', 'branch_31':'branch_11', 'live':'live'}[name]
                result['locks'] = []
                for k in ([16, 24] if name == 'branch_31' else [spec['planned_updates']]):
                    reason = None
                    try:
                        reader.compare(spec, accepted[peer, world], k, exact=name == 'live')
                    except reader.Refused as error:
                        reason = str(error)
                    result['locks'].append(dict(peer=peer, k=k, refused=reason,
                                                kind='Exact' if name == 'live' else 'Distributional'))
            if spec.get('recovery'):
                result['recovery'] = []
                for seg in spec['chain'][1:]:
                    cut = result['cursors'][seg['boundary']-1]
                    refs = reader.install(cut['chain'], seg, cut['cut'])
                    replayed = reader.install(refs, seg, cut['cut'])
                    result['recovery'].append(dict(k=cut['k'], before_install=cut['chain'],
                                                   after_install=refs, repeated_decision=replayed))
        yield dict(case=name, inputs=spec, expected=result)


def line(vector):
    return json.dumps(vector, separators=(',', ':')) + '\n'


if __name__ == '__main__':
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(''.join(map(line, vectors())))
