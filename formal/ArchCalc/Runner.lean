import ArchCalc.Basic
namespace ArchCalc.Cut
open ArchCalc
variable {α : Type} {d e : Nat}
def cut (x : ArchCalc.Seq α d) (n : Nat) := Array.ofFn (fun i : Fin n => x i)
abbrev Runner (α : Type) (d e : Nat) := Array (Vec α d) → Array (Vec α e)
/-- Extending the input must preserve all earlier outputs. -/
def Stable (r : Runner α d e) := ∀ xs ys, (r (xs ++ ys)).take xs.size = r xs
def Emits (r : Runner α d e) := ∀ xs, (r xs).size = xs.size

/-- Read token t from exactly t + 1 inputs. Use coherent to relate this to longer runs. -/
def stream (r : Runner α d e) (h : Emits r) (x : ArchCalc.Seq α d) : ArchCalc.Seq α e :=
  fun t => (r (cut x (t+1)))[t]'(by simp [h _,cut])

theorem split (x : ArchCalc.Seq α d) {k n : Nat} (le : k ≤ n) :
    cut x k ++ (cut x n).extract k n = cut x n := by
  have hh : cut x k = (cut x n).extract 0 k := by
    apply Array.ext
    · simp [cut,Nat.min_eq_left le]
    · intro i hi hj
      simp [cut]
  rw [hh,Array.extract_append_extract]
  simp [Nat.max_eq_right le,cut]

theorem coherent (r : Runner α d e) (h : Emits r) (s : Stable r) (x : ArchCalc.Seq α d) (n : Nat) :
    r (cut x n) = cut (stream r h x) n := by
  apply Array.ext
  · simp [h _,cut]
  · intro i hi hj
    have le : i+1 ≤ n := by simp [cut] at hj; omega
    have w := s (cut x (i+1)) ((cut x n).extract (i+1) n)
    rw [split x le] at w
    have ww := congrArg (fun arr => arr[i]?) w
    have hk : (cut x (i+1)).size = i+1 := by simp [cut]
    have hi' : i < (r (cut x (i+1))).size := by simp [h _,hk]
    simp only [Array.take, Array.getElem?_extract, hk, Nat.sub_zero, Nat.zero_add,
      ite_eq_left (show i < min (i+1) (r (cut x n)).size from by omega),
      Array.getElem?_eq_getElem hi, Array.getElem?_eq_getElem hi', Option.some.injEq] at ww
    simpa [cut,stream] using ww

theorem unique (r : Runner α d e) (h : Emits r) (f : ArchCalc.Seq α d → ArchCalc.Seq α e)
    (works : ∀ x n, r (cut x n) = cut (f x) n) : f = stream r h := by
  funext x i
  have a := congrArg (fun arr => arr[i]?) (works x (i+1))
  have hi : i < (r (cut x (i+1))).size := by simp [h _,cut]
  have hj : i < (cut (f x) (i+1)).size := by simp [cut]
  rw [Array.getElem?_eq_getElem hi, Array.getElem?_eq_getElem hj] at a
  simpa [stream,cut] using (Option.some.inj a).symm

theorem causal (r : Runner α d e) (h : Emits r) : Causal (stream r h) := by
  intro x y i g
  have a : cut x (i+1) = cut y (i+1) := by
    exact congrArg Array.ofFn (funext fun j : Fin (i+1) => g j (Nat.le_of_lt_succ j.isLt))
  unfold stream
  simp only [a]

/-- Repeat the fixed runner exactly n times, starting with identity at zero. -/
def many (r : Runner α d d) : Nat → Runner α d d
  | 0 => id
  | n+1 => fun xs => r (many r n xs)
def stack (f : ArchCalc.Seq α d → ArchCalc.Seq α d) : Nat → ArchCalc.Seq α d → ArchCalc.Seq α d
  | 0 => id
  | n+1 => fun x => f (stack f n x)

theorem liftStack (r : Runner α d d) (h : Emits r) (s : Stable r) (m : Nat) :
    Causal (stack (stream r h) m) ∧
    ∀ x n, many r m (cut x n) = cut (stack (stream r h) m x) n := by
  induction m with
  | zero => exact ⟨fun x y t hxy => hxy t (Nat.le_refl _), fun _ _ => rfl⟩
  | succ m ih =>
    refine ⟨Arch.Causal.comp (f := stack (stream r h) m) (h := stream r h) ih.1 (causal r h), ?_⟩
    intro x n
    simp only [many, ih.2, stack, coherent r h s]

end ArchCalc.Cut
