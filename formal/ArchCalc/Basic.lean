namespace ArchCalc

abbrev Vec (α : Type) (d : Nat) : Type := Fin d → α

abbrev Seq (α : Type) (d : Nat) : Type := Nat → Vec α d

/-- Each token depends only on the input through its own position. -/
def Causal {α : Type} {d e : Nat} (f : Seq α d → Seq α e) : Prop :=
  ∀ (x y : Seq α d) (t : Nat), (∀ s, s ≤ t → x s = y s) → f x t = f y t

inductive Arch (α : Type) : Nat → Nat → Type where
  | tokenwise {d e : Nat} (name : String) (f : Vec α d → Vec α e) : Arch α d e
  | prefixMix {d e : Nat} (name : String)
      (f : (t : Nat) → (Fin (t + 1) → Vec α d) → Vec α e) : Arch α d e
  | scan {d e : Nat} (name : String) (k : Nat) (init : Vec α k)
      (step : Vec α k → Vec α d → Vec α k) (out : Vec α k → Vec α d → Vec α e) : Arch α d e
  | globalMix {d e : Nat} (name : String) (f : Seq α d → Seq α e) : Arch α d e
  | seq {d e g : Nat} (a : Arch α d e) (b : Arch α e g) : Arch α d g
  | residual {d : Nat} (add : Vec α d → Vec α d → Vec α d) (a : Arch α d d) : Arch α d d
  | parallel {d e₁ e₂ g : Nat} (a : Arch α d e₁) (b : Arch α d e₂)
      (merge : Vec α e₁ → Vec α e₂ → Vec α g) : Arch α d g

namespace Arch
variable {α : Type}

/-- State after processing token t, including that token. -/
def scanState {d k : Nat} (init : Vec α k) (step : Vec α k → Vec α d → Vec α k)
    (x : Seq α d) : Nat → Vec α k
  | 0 => step init (x 0)
  | t + 1 => step (scanState init step x t) (x (t + 1))

def denote : {d e : Nat} → Arch α d e → Seq α d → Seq α e
  | _, _, .tokenwise _ f, x => fun t => f (x t)
  | _, _, .prefixMix _ f, x => fun t => f t (fun i => x i.val)
  | _, _, .scan _ _ init step out, x => fun t => out (scanState init step x t) (x t)
  | _, _, .globalMix _ f, x => f x
  | _, _, .seq a b, x => denote b (denote a x)
  | _, _, .residual add a, x => fun t => add (x t) (denote a x t)
  | _, _, .parallel a b merge, x => fun t => merge (denote a x t) (denote b x t)

/-- A sufficient check. A false result leaves the full question open. -/
def isCausal : {d e : Nat} → Arch α d e → Bool
  | _, _, .tokenwise .. => true
  | _, _, .prefixMix .. => true
  | _, _, .scan .. => true
  | _, _, .globalMix .. => false
  | _, _, .seq a b => isCausal a && isCausal b
  | _, _, .residual _ a => isCausal a
  | _, _, .parallel a b _ => isCausal a && isCausal b

/-- One block followed by n more copies. -/
def stack {d : Nat} : Nat → Arch α d d → Arch α d d
  | 0, b => b
  | n + 1, b => .seq b (stack n b)

theorem scanState_congr {d k : Nat} (init : Vec α k) (step : Vec α k → Vec α d → Vec α k)
    (x y : Seq α d) : ∀ (t : Nat), (∀ s, s ≤ t → x s = y s) →
      scanState init step x t = scanState init step y t
  | 0, h => by simp only [scanState]; rw [h 0 (Nat.le_refl 0)]
  | t + 1, h => by
      simp only [scanState]
      rw [scanState_congr init step x y t (fun s hs => h s (Nat.le_succ_of_le hs)),
        h (t + 1) (Nat.le_refl _)]

theorem Causal.comp {d e g : Nat} {f : Seq α d → Seq α e} {h : Seq α e → Seq α g}
    (hf : Causal f) (hh : Causal h) : Causal (fun x => h (f x)) := by
  intro x y t hxy
  exact hh (f x) (f y) t (fun s hs => hf x y s (fun r hr => hxy r (Nat.le_trans hr hs)))

theorem causal_of_isCausal : ∀ {d e : Nat} (a : Arch α d e), a.isCausal = true → Causal a.denote
  | _, _, .tokenwise _ f, _ => by
      intro x y t h
      simp only [denote]; rw [h t (Nat.le_refl t)]
  | _, _, .prefixMix _ f, _ => by
      intro x y t h
      simp only [denote]
      have : (fun i : Fin (t + 1) => x i.val) = (fun i : Fin (t + 1) => y i.val) :=
        funext fun i => h i.val (Nat.le_of_lt_succ i.isLt)
      rw [this]
  | _, _, .scan _ _ init step out, _ => by
      intro x y t h
      simp only [denote]
      rw [scanState_congr init step x y t h, h t (Nat.le_refl t)]
  | _, _, .globalMix _ _, hc => by simp [isCausal] at hc
  | _, _, .seq a b, hc => by
      simp only [isCausal, Bool.and_eq_true] at hc
      show Causal (fun x => denote b (denote a x))
      exact Causal.comp (causal_of_isCausal a hc.1) (causal_of_isCausal b hc.2)
  | _, _, .residual add a, hc => by
      simp only [isCausal] at hc
      intro x y t h
      simp only [denote]
      rw [causal_of_isCausal a hc x y t h, h t (Nat.le_refl t)]
  | _, _, .parallel a b merge, hc => by
      simp only [isCausal, Bool.and_eq_true] at hc
      intro x y t h
      simp only [denote]
      rw [causal_of_isCausal a hc.1 x y t h, causal_of_isCausal b hc.2 x y t h]

theorem isCausal_stack {d : Nat} (b : Arch α d d) (hb : b.isCausal = true) :
    ∀ n, (stack n b).isCausal = true
  | 0 => hb
  | n + 1 => by simp only [stack, isCausal, hb, isCausal_stack b hb n, Bool.and_self]

theorem causal_stack {d : Nat} (b : Arch α d d) (hb : b.isCausal = true) (n : Nat) :
    Causal (stack n b).denote :=
  causal_of_isCausal _ (isCausal_stack b hb n)

end Arch
end ArchCalc
