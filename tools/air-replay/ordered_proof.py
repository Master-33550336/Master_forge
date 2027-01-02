"""Project the checked cold rows into Lean for the confirmed-write fixture."""
import subprocess


def fixture(lines, names, record):
    regions = {}
    roots = {}
    for line in lines:
        kind, *fields = line.split(' ')
        if kind == 'region':
            key, root, *_ = fields
            roots[key] = root
            regions[key] = []
        else:
            index, meaning, _, _, children = fields
            assert kind == 'row' and int(index) == len(regions[key])
            regions[key].append((names[meaning], children))

    def arm(child):
        # The only supported arm bodies are a single roll and a pass-through.
        return {(): 'false', (('roll', ''),): 'true'}[tuple(regions[child])]

    rows = []
    for op, children in regions[record]:
        if op == 'cond':
            yes, no = children.split(',')
            rows.append(f'.cond {arm(yes)} {arm(no)}')
        else:
            assert op in ('same', 'emit') and not children
            rows.append('.' + op)
    return f"⟨0x{roots[record]}, 0x{record}, [{', '.join(rows)}]⟩"


def source(checked):
    early, first = checked['emit-first']
    late, last = checked['emit-last']
    return f"""-- Generated from the checked reload. Each arm flag records a roll.
inductive Row where
  | same
  | emit
  | cond (yes no : Bool)

structure Fixture where
  root : Nat
  record : Nat
  rows : List Row

def early : Fixture := {early}
def late : Fixture := {late}

inductive Result where
  | done (log strict : Nat)
  | emptyAxis (visit : List Nat) (log strict : Nat)

def visit (positive takeTrue : Bool) (i log strict : Nat) : List Row → Result
  | [] => .done log strict
  | .same :: tail => visit positive takeTrue (i+1) log strict tail
  | .emit :: tail => visit positive takeTrue (i+1) (log+1) (strict+1) tail
  | .cond yes no :: tail =>
    if (if takeTrue then yes else no) then
      if positive then visit positive takeTrue (i+1) log (strict+1) tail
      else .emptyAxis [i, if takeTrue then 0 else 1, 0] log strict
    else visit positive takeTrue (i+1) log strict tail

def run (f : Fixture) (n : Nat) (b : Bool) :=
  visit (decide (0 < n)) b 0 0 0 f.rows

theorem orderedPrefix (n : Nat) :
    early.root = {first['root']} ∧ early.record = 0x{first['stored']} ∧
    late.root = {last['root']} ∧ late.record = 0x{last['stored']} ∧
    run early 0 true = .emptyAxis [3,0,0] 1 1 ∧
    run late 0 true = .emptyAxis [2,0,0] 0 0 ∧
    run early n false = .done 1 1 ∧ run late n false = .done 1 1 ∧
    run early (n+1) true = .done 1 2 ∧ run late (n+1) true = .done 1 2 := by
  cases n <;> exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩

#print axioms orderedPrefix
""".encode()


def prove(checked, path, lean):
    data = source(checked)
    try:
        with path.open('xb') as out:
            out.write(data)
    except FileExistsError:
        if path.read_bytes() != data:
            raise SystemExit('Lean source differs from the checked reload. Inspect the changes.')
    result = subprocess.check_output([lean, '-DwarningAsError=true', '--stdin'], input=data,
                                     stderr=subprocess.STDOUT)
    if result.strip() != b"'orderedPrefix' does not depend on any axioms":
        raise SystemExit(result.decode())
    print(result.decode(), end='')
