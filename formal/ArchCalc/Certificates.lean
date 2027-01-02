import ArchCalc.Basic
import ArchCalc.Shapes

namespace ArchCalc

/-- A proof for this exact sequence map. Failure leaves the question open. -/
def causalCertificate {α : Type} {d e : Nat} (a : Arch α d e) :
    Option (PLift (Causal a.denote)) :=
  if h : a.isCausal = true then some ⟨Arch.causal_of_isCausal a h⟩ else none

/-- Require the requested input and output expressions for every valuation. -/
def shapeCertificate (r : Raw) (d e : DimE) :
    Option (PLift (∀ ρ, Shaped ρ r (d.eval ρ) (e.eval ρ))) :=
  if h : infer r d = some e then some ⟨infer_sound r d e h⟩ else none

/-- Fix the initial state in a. Include the reset and key at each position
    in the token supplied to a. The observation may use only that output. -/
theorem observed_prefix {α Input Reset Key Observation : Type} {d e : Nat}
    (a : Arch α d e) (hc : Causal a.denote)
    (pack : Input → Reset → Key → Vec α d) (observe : Vec α e → Observation)
    (x y : Nat → Input) (rx ry : Nat → Reset) (kx ky : Nat → Key) (t : Nat)
    (hx : ∀ i, i ≤ t → x i = y i) (hr : ∀ i, i ≤ t → rx i = ry i)
    (hk : ∀ i, i ≤ t → kx i = ky i) :
    ∀ j, j ≤ t →
      observe (a.denote (fun i => pack (x i) (rx i) (kx i)) j) =
      observe (a.denote (fun i => pack (y i) (ry i) (ky i)) j) := by
  intro j hj
  apply congrArg observe
  apply hc
  intro i hi
  have le := Nat.le_trans hi hj
  rw [hx i le, hr i le, hk i le]

end ArchCalc
