namespace ArchCalc.Loops

/-- One occurrence in an independently read block. The index identifies the
    occurrence even if two steps have the same operation and operands. -/
structure Visit where
  index : Nat
  cell : Nat
  predecessor : Option Nat
  events : List Nat
  deriving DecidableEq

/-- A head and the reached part of its last or full round. The limit is
    the largest representable index, including the outgoing cursor. -/
structure Round where
  trips : Nat
  width : Nat
  first : Nat
  limit : Nat
  visits : List Visit
  readers : List Nat
  release : Nat

inductive Change where
  | order | split | unroll | reuse
  deriving DecidableEq

def Round.size (r : Round) : Nat := min r.width (r.trips - r.first)

private def follows (previous : List Visit) : List Visit → Bool
  | [] => true
  | v :: rest =>
    let ok := match previous.find? (·.cell == v.cell) with
      | some p => v.predecessor == some p.index
      | none => v.predecessor.all (· < v.index)
    ok && follows (v :: previous) rest

private def validHead (r : Round) : Bool :=
  0 < r.width && r.width ≤ r.limit && r.trips ≤ r.limit &&
  r.first ≤ r.trips && (r.first == r.trips || r.first % r.width == 0) &&
  r.visits.length == r.size && follows [] r.visits && r.readers.all (· ≤ r.release)

/-- Compare the cut facts before applying a theorem. Read both rounds
    independently. Equality of the visible trace alone never suffices. -/
def fits (change : Change) (s t : Round) : Bool :=
  validHead s && validHead t &&
  s.trips == t.trips && s.width == t.width && s.first == t.first && s.limit == t.limit &&
  s.visits.map (·.index) == List.range' s.first s.size &&
  match change with
  | .order =>
    s.visits.flatMap (·.events) == t.visits.flatMap (·.events) &&
    s.visits.all fun v =>
      s.visits.filter (·.cell == v.cell) == t.visits.filter (·.cell == v.cell)
  | _ => s.visits == t.visits

/-- State includes the frame and the observable history. Each swap needs
    both the independence proof for this plan and commutation on that state. -/
inductive Reorder {σ : Type} (step : σ → Visit → σ) (independent : Visit → Visit → Prop) :
    List Visit → List Visit → Prop where
  | same (xs) : Reorder step independent xs xs
  | keep (x) {xs ys} : Reorder step independent xs ys →
      Reorder step independent (x :: xs) (x :: ys)
  | swap {a b xs} : a.cell ≠ b.cell → independent a b →
      (∀ state, step (step state a) b = step (step state b) a) →
      Reorder step independent (a :: b :: xs) (b :: a :: xs)
  | trans {xs ys zs} : Reorder step independent xs ys → Reorder step independent ys zs →
      Reorder step independent xs zs

variable {σ : Type} {s t : Round}

/-- The outgoing cursor fits even for a partial round. Each nonempty
    round decreases the remaining distance. No step is owed at the exit. -/
theorem headBounds {change : Change} (checked : fits change s t = true) :
    s.first + s.size ≤ s.trips ∧ s.trips ≤ s.limit ∧ t.size = s.size ∧
    (s.first < s.trips → s.trips - (s.first + s.size) < s.trips - s.first) ∧
    (s.first = s.trips → t.visits = []) := by
  simp only [fits, validHead, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq] at checked
  have h : s.first ≤ s.trips ∧ s.trips ≤ s.limit ∧ 0 < s.width ∧
      t.width = s.width ∧ t.trips = s.trips ∧ t.first = s.first ∧ t.visits.length = t.size := by
    grind
  rw [← List.length_eq_zero_iff]
  unfold Round.size at *
  omega

theorem loopOrder {step : σ → Visit → σ} {independent : Visit → Visit → Prop}
    (checked : fits .order s t = true) (moves : Reorder step independent s.visits t.visits) :
    s.visits.Perm t.visits ∧
    (∀ cell, s.visits.filter (·.cell == cell) = t.visits.filter (·.cell == cell)) ∧
    (∀ state, s.visits.foldl step state = t.visits.foldl step state) ∧
    s.visits.flatMap (·.events) = t.visits.flatMap (·.events) := by
  have visible := (Bool.and_eq_true _ _).mp checked |>.2
  have trace := (Bool.and_eq_true _ _).mp visible |>.1
  suffices h : ∀ {xs ys}, Reorder step independent xs ys →
      xs.Perm ys ∧ (∀ cell, xs.filter (·.cell == cell) = ys.filter (·.cell == cell)) ∧
      (∀ state, xs.foldl step state = ys.foldl step state) from
    ⟨(h moves).1, (h moves).2.1, (h moves).2.2, eq_of_beq trace⟩
  intro xs ys order
  induction order with
  | same xs => exact ⟨.refl _, fun _ => rfl, fun _ => rfl⟩
  | keep x _ ih =>
    refine ⟨.cons _ ih.1, ?_, fun state => ih.2.2 (step state x)⟩
    intro cell
    simp only [List.filter_cons, ih.2.1 cell]
  | @swap a b xs diff _ commute =>
    refine ⟨.swap _ _ _, ?_, ?_⟩
    · intro cell
      by_cases ha : a.cell = cell
      · have hb : b.cell ≠ cell := fun h => diff (ha.trans h.symm)
        simp [ha, hb]
      · simp [ha, List.filter_cons]
    · intro state
      simp only [List.foldl_cons, commute state]
  | trans _ _ l r =>
    exact ⟨l.1.trans r.1, fun i => (l.2.1 i).trans (r.2.1 i),
      fun state => (l.2.2 state).trans (r.2.2 state)⟩

/-- Test both bounds before calling the step. Padding cannot read, emit an
    event or consume a token. Arithmetic here is on mathematical naturals. -/
def lane (step : Nat → σ → σ) (n width block offset : Nat) (state : σ) : σ :=
  if offset < width ∧ width * block + offset < n then
    step (width * block + offset) state
  else state

theorem split (checked : fits .split s t = true) (step : Nat → σ → σ) :
    (∀ i, i < s.trips → i % t.width < t.width ∧
      t.width * (i / t.width) + i % t.width = i ∧
      ∀ state, lane step s.trips t.width (i / t.width) (i % t.width) state = step i state) ∧
    (∀ block r, r < t.width →
      (t.width * block + r) / t.width = block ∧ (t.width * block + r) % t.width = r) ∧
    (∀ block r, s.trips ≤ t.width * block + r →
      ∀ state, lane step s.trips t.width block r state = state) := by
  have pos : 0 < t.width := by
    simp only [fits, validHead, Bool.and_eq_true, decide_eq_true_eq] at checked
    grind
  refine ⟨?_, ?_, ?_⟩
  · intro i hi
    have hr := Nat.mod_lt i pos
    have eq := (Nat.add_comm _ _).trans (Nat.mod_add_div i t.width)
    exact ⟨hr, eq, fun state => by simp [lane, hr, eq, hi]⟩
  · intro block r hr
    simp [Nat.mul_add_div pos, Nat.div_eq_of_lt hr, Nat.mod_eq_of_lt hr]
  · intro block r h state
    simp [lane, Nat.not_lt.mpr h]

/-- The state can carry a first fault, pending work, committed values and
    an event log. Each step returns the entire state, including on a stop. -/
structure Cursor (σ : Type) where
  value : σ
  next : Nat
  stopped : Bool

def run (step : σ → Visit → σ × Bool) : List Visit → Cursor σ → Cursor σ
  | [], c => c
  | v :: rest, c =>
    if c.stopped then c else
      let result := step c.value v
      run step rest ⟨result.1, c.next + 1, result.2⟩

private theorem runAppend (step : σ → Visit → σ × Bool) (xs ys : List Visit) (c : Cursor σ) :
    run step (xs ++ ys) c = run step ys (run step xs c) := by
  induction xs generalizing c with
  | nil => rfl
  | cons x xs ih =>
    cases h : c.stopped with
    | false => simp [run, h, ih]
    | true => cases ys <;> simp [run, h]

private theorem progress (step : σ → Visit → σ × Bool) (xs : List Visit) (c : Cursor σ) :
    c.next ≤ (run step xs c).next ∧ (run step xs c).next ≤ c.next + xs.length ∧
    ((run step xs c).stopped = false → (run step xs c).next = c.next + xs.length) := by
  induction xs generalizing c with
  | nil => simp [run]
  | cons x xs ih =>
    cases h : c.stopped with
    | true => simp [run, h]
    | false =>
      have p := ih ⟨(step c.value x).1, c.next + 1, (step c.value x).2⟩
      simp only [run, h, Bool.false_eq_true, ↓reduceIte, List.length_cons]
      simp only at p
      obtain ⟨lo, hi, eq⟩ := p
      refine ⟨by omega, by omega, ?_⟩
      intro hs
      rw [eq hs]
      omega

theorem unroll (checked : fits .unroll s t = true) (step : σ → Visit → σ × Bool)
    (suffix : List Visit) (start : Cursor σ) (head : start.next = s.first) :
    run step (s.visits ++ suffix) start = run step suffix (run step t.visits start) ∧
    s.first ≤ (run step t.visits start).next ∧ (run step t.visits start).next ≤ s.first + s.size ∧
    ((run step t.visits start).stopped = false →
      (run step t.visits start).next = s.first + s.size) := by
  have same : s.visits = t.visits := eq_of_beq ((Bool.and_eq_true _ _).mp checked).2
  have size : s.visits.length = s.size := by
    simp only [fits, validHead, Bool.and_eq_true, beq_iff_eq] at checked
    grind
  rw [← same, ← size, ← head]
  exact ⟨runAppend step _ _ _, progress step _ _⟩

structure Span where
  base : Nat
  bytes : Nat

def Span.apart (a b : Span) : Prop :=
  a.base + a.bytes ≤ b.base ∨ b.base + b.bytes ≤ a.base

/-- Quantify over all paths and versions. Include every alias, including
    reads on reset, failure, retry, and draft commit paths. -/
structure Storage (path version : Type) where
  capacity : Nat
  alignment : Nat
  dest : Span
  live : path → version → Span → Prop
  otherWriter : path → Span → Prop

structure Safe {path version : Type} (m : Storage path version) : Prop where
  capacity : m.dest.base + m.dest.bytes ≤ m.capacity
  alignment : 0 < m.alignment ∧ m.dest.base % m.alignment = 0
  preserved : ∀ p v a, m.live p v a → m.dest.apart a
  exclusive : ∀ p a, m.otherWriter p a → m.dest.apart a

/-- The initializer supplies every byte of the new version. -/
def write (dest : Span) (old : Nat → σ) (init : Fin dest.bytes → σ) (i : Nat) : σ :=
  if h : dest.base ≤ i ∧ i - dest.base < dest.bytes then init ⟨i - dest.base, h.2⟩ else old i

theorem bufferReuse {path version : Type} {m : Storage path version}
    (checked : fits .reuse s t = true) (safe : Safe m) (old : Nat → σ)
    (init : Fin m.dest.bytes → σ) :
    (∀ reader ∈ t.readers, reader ≤ t.release) ∧
    (∀ i : Fin m.dest.bytes, write m.dest old init (m.dest.base + i.val) = init i) ∧
    (∀ p v a, m.live p v a → ∀ i : Fin a.bytes,
      write m.dest old init (a.base + i.val) = old (a.base + i.val)) := by
  refine ⟨?_, ?_, ?_⟩
  · simp only [fits, validHead, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq] at checked
    grind
  · intro i
    simp [write, i.isLt]
  · intro p v a live i
    have disjoint := safe.preserved p v a live
    unfold Span.apart at disjoint
    unfold write
    split
    · omega
    · rfl

end ArchCalc.Loops
