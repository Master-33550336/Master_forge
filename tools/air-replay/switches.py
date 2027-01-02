"""Expected switch output, with the same event moved after the branch."""
import json
from direct import rows


def cases():
    for r in rows('scenarios'):
        if r['family'] == 'switch':
            for first in (True, False):
                prefix = r['prefix'] if first or r['visited'] else []
                events = [item.removeprefix('event ') for item in prefix]
                print(r['dtype'].upper(), r['index'], r['literal'], str(first).lower(),
                      r['expected'], r['visited'], json.dumps(events))


if __name__ == '__main__':
    cases()
