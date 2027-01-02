import ArchCalc.Basic

namespace ArchCalc
namespace Arch
variable {α : Type}

def vecOf {d : Nat} (v : Vector α d) : Vec α d := fun i => v[i]
def tabT {d : Nat} (T : Nat) (x : Seq α d) : Vector (Vector α d) T :=
  Vector.ofFn fun t => Vector.ofFn (x t.val)

theorem vecOf_ofFn {d : Nat} (f : Vec α d) : vecOf (Vector.ofFn f) = f := by
  funext i; simp [vecOf]

theorem vecOf_tabT {d T : Nat} (x : Seq α d) (t : Nat) (h : t < T) :
    vecOf (tabT T x)[t] = x t := by
  simp [tabT, vecOf_ofFn]

def stateAt {d k T : Nat} (init : Vec α k) (step : Vec α k → Vec α d → Vec α k)
    (xs : Vector (Vector α d) T) : (t : Nat) → t < T → Vector α k
  | 0, h => Vector.ofFn (step init (vecOf xs[0]))
  | t + 1, h => Vector.ofFn (step (vecOf (stateAt init step xs t (by omega))) (vecOf xs[t + 1]))

theorem stateAt_eq {d k T : Nat} (init : Vec α k) (step : Vec α k → Vec α d → Vec α k)
    (x : Seq α d) : ∀ (t : Nat) (h : t < T),
      vecOf (stateAt init step (tabT T x) t h) = scanState init step x t
  | 0, h => by simp [stateAt, scanState, vecOf_ofFn, vecOf_tabT]
  | t + 1, h => by
      simp only [stateAt, vecOf_ofFn, scanState]
      rw [stateAt_eq init step x t (by omega), vecOf_tabT]

@[noinline] def zipA {d e g T : Nat} (h : Vec α d → Vec α e → Vec α g)
    (ys : Vector (Vector α d) T) (zs : Vector (Vector α e) T) : Vector (Vector α g) T :=
  Vector.ofFn fun t => Vector.ofFn (h (vecOf ys[t]) (vecOf zs[t]))

def denoteA [Inhabited α] (T : Nat) : {d e : Nat} → Arch α d e →
    Vector (Vector α d) T → Vector (Vector α e) T
  | _, _, .tokenwise _ f, xs => Vector.ofFn fun t => Vector.ofFn (f (vecOf xs[t]))
  | _, _, .prefixMix _ f, xs => Vector.ofFn fun t =>
      Vector.ofFn (f t.val (fun i => vecOf xs[(⟨i.val, Nat.lt_of_lt_of_le i.isLt t.isLt⟩ : Fin T)]))
  | _, _, .scan _ _ init step out, xs => Vector.ofFn fun t =>
      Vector.ofFn (out (vecOf (stateAt init step xs t.val t.isLt)) (vecOf xs[t]))
  | _, _, .globalMix _ f, xs => Vector.ofFn fun t =>
      Vector.ofFn (f (fun s => if h : s < T then vecOf xs[s] else fun _ => default) t.val)
  | _, _, .seq a b, xs => denoteA T b (denoteA T a xs)
  | _, _, .residual add a, xs => zipA add xs (denoteA T a xs)
  | _, _, .parallel a b merge, xs => zipA merge (denoteA T a xs) (denoteA T b xs)

/-- For a certified program, each finite window agrees with the stream. -/
theorem denoteA_eq [Inhabited α] (T : Nat) : ∀ {d e : Nat} (a : Arch α d e), a.isCausal = true →
    ∀ x : Seq α d, denoteA T a (tabT T x) = tabT T (denote a x)
  | _, _, .tokenwise _ f, _, x => by
      apply Vector.ext; intro t ht; simp [denoteA, tabT, denote, vecOf_ofFn]
  | _, _, .prefixMix _ f, _, x => by
      apply Vector.ext; intro t ht; simp [denoteA, tabT, denote, vecOf_ofFn]
  | _, _, .scan _ _ init step out, _, x => by
      apply Vector.ext; intro t ht
      simp only [denoteA, Vector.getElem_ofFn]
      rw [stateAt_eq init step x t ht]
      simp [tabT, denote, vecOf_ofFn]
  | _, _, .globalMix _ _, hc, _ => by simp [isCausal] at hc
  | _, _, .seq a b, hc, x => by
      simp only [isCausal, Bool.and_eq_true] at hc
      simp only [denoteA, denote]
      rw [denoteA_eq T a hc.1 x, denoteA_eq T b hc.2 (denote a x)]
  | _, _, .residual add a, hc, x => by
      simp only [isCausal] at hc
      simp only [denoteA]
      rw [denoteA_eq T a hc x]
      apply Vector.ext; intro t ht; simp [zipA, tabT, denote, vecOf_ofFn]
  | _, _, .parallel a b merge, hc, x => by
      simp only [isCausal, Bool.and_eq_true] at hc
      simp only [denoteA]
      rw [denoteA_eq T a hc.1 x, denoteA_eq T b hc.2 x]
      apply Vector.ext; intro t ht; simp [zipA, tabT, denote, vecOf_ofFn]

end Arch
end ArchCalc
