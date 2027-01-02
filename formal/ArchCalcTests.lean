import ArchCalc

namespace ArchCalc.Checks

private def localMap : Arch Nat 1 1 := .tokenwise "identity" id
def lookAhead : Arch Nat 1 1 := .globalMix "look_ahead" fun x t => x (t + 1)
private def plus (x y : Vec Nat 1) : Vec Nat 1 := fun i => x i + y i

example : (Arch.seq localMap lookAhead).isCausal = false := rfl
example : (Arch.seq lookAhead localMap).isCausal = false := rfl
example : (Arch.residual plus lookAhead).isCausal = false := rfl
example : (Arch.parallel localMap lookAhead plus).isCausal = false := rfl
example : (Arch.parallel lookAhead localMap plus).isCausal = false := rfl
example : (Arch.parallel localMap localMap plus).isCausal = true := rfl

private def widen : Raw := .prim (.linear (.lit 2) (.lit 3))
private def heads : Raw := .prim (.attention (.lit 2) (.lit 4))

example : infer widen (.lit 2) = some (.lit 3) := by decide
example : infer (.seq widen widen) (.lit 2) = none := by decide
example : infer (.residual widen) (.lit 2) = none := by decide
example : infer (.concat widen (.prim .scan)) (.lit 2) = some (.add (.lit 3) (.lit 2)) :=
  by decide
example : infer (.concat widen heads) (.lit 2) = none := by decide
example : infer heads (.mul (.lit 2) (.lit 4)) = some (.mul (.lit 2) (.lit 4)) := by decide
example : infer heads (.mul (.lit 2) (.lit 5)) = none := by decide

open Arch

theorem lookAhead_not_causal : ¬ Causal lookAhead.denote := by
  intro h
  let x : Seq Nat 1 := fun _ _ => 0
  let y : Seq Nat 1 := fun s _ => if s = 1 then 1 else 0
  have hxy : ∀ s, s ≤ 0 → x s = y s := by
    intro s hs
    have : s = 0 := Nat.le_zero.mp hs
    subst this
    rfl
  have := congrFun (h x y 0 hxy) ⟨0, by decide⟩
  simp [lookAhead, denote, x, y] at this

def opaqueButCausal : Arch Nat 1 1 := .globalMix "opaque_identity" fun x t => x t

theorem opaqueButCausal_rejected_by_checker : opaqueButCausal.isCausal = false := rfl

theorem opaqueButCausal_is_causal : Causal opaqueButCausal.denote := by
  intro x y t h
  simp only [opaqueButCausal, denote]
  exact h t (Nat.le_refl t)

def eraseFrame : Arch Nat 1 1 := .tokenwise "constant" (fun _ _ => 0)

def composedErase : Arch Nat 1 1 := .seq lookAhead eraseFrame

-- A later constant map can erase the effect of a future read.
theorem composedErase_rejected : composedErase.isCausal = false := rfl

theorem composedErase_causal : Causal composedErase.denote := by
  intro x y t _
  rfl

def composedId : Arch Nat 1 1 := .seq lookAhead localMap

theorem composedId_not_causal : ¬ Causal composedId.denote :=
  not_causal_seq_of_post_injective lookAhead "identity" (fun v => v) (fun _ _ h => h)
    lookAhead_not_causal

theorem composedId_counterexample :
    let x : Seq Nat 1 := fun _ _ => 0
    let y : Seq Nat 1 := fun s _ => if s = 1 then 1 else 0
    (∀ s, s ≤ 0 → x s = y s) ∧ composedId.denote x 0 ⟨0, by decide⟩ ≠ composedId.denote y 0 ⟨0, by decide⟩ := by
  refine ⟨?_, ?_⟩
  · intro s hs
    have : s = 0 := Nat.le_zero.mp hs
    subst this; rfl
  · simp [composedId, localMap, lookAhead, denote]

theorem eraseFrame_not_injective :
    ¬ (∀ u v : Vec Nat 1, (fun _ : Vec Nat 1 => (fun _ => 0 : Vec Nat 1)) u
                          = (fun _ : Vec Nat 1 => (fun _ => 0 : Vec Nat 1)) v → u = v) := by
  intro h
  have := congrFun (h (fun _ => 0) (fun _ => 1) rfl) ⟨0, by decide⟩
  simp at this

-- The two products agree for every assignment but have different syntax.
def swapped : Raw := .prim (.linear (.mul (.var 2) (.var 1)) dModel)
theorem swapped_rejected : infer swapped dModel = none := by decide
theorem swapped_semantically_fine (ρ : Nat → Nat) :
    Shaped ρ swapped (dModel.eval ρ) (dModel.eval ρ) := by
  have h : dModel.eval ρ = (DimE.mul (.var 2) (.var 1)).eval ρ := by
    simp [dModel, DimE.eval, Nat.mul_comm]
  have hl := Shaped.linear (ρ := ρ) (din := .mul (.var 2) (.var 1)) (dout := dModel)
  rw [← h] at hl
  exact hl

end ArchCalc.Checks

namespace ArchCalc.Cut
open ArchCalc
def boxed (r : Runner α d d) (h : Emits r) : Arch α d d :=
  .globalMix "runner" (stream r h)
theorem missed (r : Runner α d d) (h : Emits r) :
    (boxed r h).isCausal = false ∧ Causal (boxed r h).denote := by
  exact ⟨rfl, by simpa [boxed,Arch.denote] using causal r h⟩

def silent : Runner Nat 1 1 := fun _ => #[]
theorem lengthMatters : Stable silent ∧ ¬ Emits silent := by
  constructor
  · intro xs ys
    simp [silent,Array.take]
  · intro h
    have e := h #[fun _ => 0]
    simp [silent] at e

theorem live (m : Nat) :
    Causal (stack (stream (id : Runner Nat 1 1) (by intro; rfl)) m) ∧
    ∀ x n, many id m (cut x n) = cut (stack (stream (id : Runner Nat 1 1) (by intro; rfl)) m x) n := by
  apply liftStack
  intro xs ys
  simp [Array.take]

def backwards : Runner Nat 1 1 := fun xs => xs.reverse
theorem reversal_changes_prefix : Emits backwards ∧ ¬Stable backwards := by
  constructor
  · intro xs
    simp [backwards]
  · intro h
    have a := h #[fun _ => 0] #[fun _ => 1]
    have b := congrArg (fun xs => xs[0]?.map (fun v => v 0)) a
    simp [backwards, Array.take] at b
end ArchCalc.Cut

namespace ArchCalc.Checks
open Cut ArchCalc
abbrev Token := Vec Nat 1
def walk (state : Nat) : List Token → List Token
  | [] => []
  | x :: xs => (fun _ => state + x 0) :: walk (state + x 0) xs
theorem size (s : Nat) (xs : List Token) : (walk s xs).length = xs.length := by
  induction xs generalizing s with
  | nil => rfl
  | cons a xs ih => simp [walk, ih]
theorem prefixStable (s : Nat) (xs ys : List Token) :
    (walk s (xs ++ ys)).take xs.length = walk s xs := by
  induction xs generalizing s with
  | nil => simp [walk]
  | cons a xs ih => simp [walk, ih]
def running (s : Nat) : Runner Nat 1 1 := fun xs => (walk s xs.toList).toArray
theorem emits (s : Nat) : Emits (running s) := by
  intro xs
  simp [running,size]
theorem stable (s : Nat) : Stable (running s) := by
  intro xs ys
  apply Array.toList_inj.mp
  simpa [running] using prefixStable s xs.toList ys.toList
theorem causalSum (s m : Nat) :
    Causal (Cut.stack (stream (running s) (emits s)) m) ∧
    ∀ x n, many (running s) m (cut x n) =
      cut (Cut.stack (stream (running s) (emits s)) m x) n :=
  liftStack (running s) (emits s) (stable s) m
-- Both starts pass the runner checks, but their first outputs differ.
theorem wrongState : stream (running 0) (emits 0) ≠ stream (running 1) (emits 1) := by
  intro h
  have bad := congrArg (fun f => f (fun _ _ => 0) 0 0) h
  exact Nat.zero_ne_one bad
theorem reversal_changes_first_output :
    Causal (boxed backwards reversal_changes_prefix.1).denote ∧
    backwards (cut (fun t _ => t) 2) ≠ cut (stream backwards reversal_changes_prefix.1 (fun t _ => t)) 2 := by
  refine ⟨(missed _ _).2, ?_⟩
  intro h
  have bad := congrArg (fun xs => (xs[0]?.map (fun v => v 0))) h
  simp [cut,stream,backwards] at bad
end ArchCalc.Checks

namespace ArchCalc.Checks

example : Causal localMap.denote :=
  ((causalCertificate localMap).get (by rfl)).down

example : ∀ ρ, Shaped ρ widen 2 3 :=
  ((shapeCertificate widen (.lit 2) (.lit 3)).get (by decide)).down

example : (causalCertificate localMap).isSome = true := rfl
example : causalCertificate lookAhead = none := rfl
example : causalCertificate composedErase = none := rfl
example : (shapeCertificate widen (.lit 2) (.lit 3)).isSome = true := by decide
example : (shapeCertificate widen (.lit 3) (.lit 3)).isSome = false := by decide
example : (shapeCertificate widen (.lit 2) (.lit 4)).isSome = false := by decide
example : (shapeCertificate swapped dModel dModel).isSome = false := by decide
example : (shapeCertificate hybrid dModel dModel).isSome = true := by decide

end ArchCalc.Checks

namespace ArchCalc.Checks

-- Use the shared block proof for 4,096 copies.
example (p : HParams Float 8 16 4) :
    Causal (Arch.stack 4095 (hybridBlock p)).denote :=
  deep_hybrid_causal p 4095

example (p : HParams Float 8 16 4) (n : Nat) (x : Seq Float 8) :
    Arch.denoteA n (hybridBlock p) (Arch.tabT n x) =
      Arch.tabT n ((hybridBlock p).denote x) :=
  Arch.denoteA_eq n _ rfl x

end ArchCalc.Checks
