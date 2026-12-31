"""Offline manifest check. Requires only Python 3.9 or newer."""
from hashlib import sha256
import json
from pathlib import Path


def check(root):
    files = json.loads((root/'manifest.json').read_bytes())['files']
    actual = {p.name for p in root.glob('*.jsonl')}
    if not actual or set(files) != actual:
        raise ValueError(f'Check missing or additional files: {set(files) ^ actual}')
    for name, info in files.items():
        data = (root/name).read_bytes()
        rows = data.splitlines()
        if len(rows) != info['count']:
            raise ValueError(f'{name} has {len(rows)} rows. Expected {info["count"]}.')
        if sha256(data).hexdigest() != info['sha256']:
            raise ValueError(f'{name} differs from the manifest. Check the file before regeneration.')
        for row in rows:
            json.loads(row)
    return sum(e['count'] for e in files.values())


if __name__=='__main__':
    path = Path(__file__).resolve().parents[2]/'schemas/air-se3/vectors'
    print(check(path),'rows checked')
