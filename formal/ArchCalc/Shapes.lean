namespace ArchCalc

inductive DimE where
  | var (i : Nat)
  | lit (n : Nat)
  | add (a b : DimE)
  | mul (a b : DimE)
  deriving DecidableEq, Repr

def DimE.eval (ρ : Nat → Nat) : DimE → Nat
  | .var i => ρ i
  | .lit n => n
  | .add a b => a.eval ρ + b.eval ρ
  | .mul a b => a.eval ρ * b.eval ρ

inductive Prim where
  | linear (din dout : DimE)
  | pointwise
  | attention (heads dhead : DimE)
  | scan
  deriving DecidableEq, Repr

inductive Raw where
  | prim (p : Prim)
  | seq (a b : Raw)
  | residual (a : Raw)
  | concat (a b : Raw)
  deriving DecidableEq, Repr

inductive Shaped (ρ : Nat → Nat) : Raw → Nat → Nat → Prop where
  | linear {din dout : DimE} : Shaped ρ (.prim (.linear din dout)) (din.eval ρ) (dout.eval ρ)
  | pointwise {n : Nat} : Shaped ρ (.prim .pointwise) n n
  | attention {h dh : DimE} :
      Shaped ρ (.prim (.attention h dh)) (h.eval ρ * dh.eval ρ) (h.eval ρ * dh.eval ρ)
  | scan {n : Nat} : Shaped ρ (.prim .scan) n n
  | seq {a b : Raw} {n m k : Nat} : Shaped ρ a n m → Shaped ρ b m k → Shaped ρ (.seq a b) n k
  | residual {a : Raw} {n : Nat} : Shaped ρ a n n → Shaped ρ (.residual a) n n
  | concat {a b : Raw} {n m₁ m₂ : Nat} :
      Shaped ρ a n m₁ → Shaped ρ b n m₂ → Shaped ρ (.concat a b) n (m₁ + m₂)

/-- Compare expressions as written. Equal values can have different expressions. -/
def infer : Raw → DimE → Option DimE
  | .prim (.linear din dout), d => if d = din then some dout else none
  | .prim .pointwise, d => some d
  | .prim (.attention h dh), d => if d = .mul h dh then some d else none
  | .prim .scan, d => some d
  | .seq a b, d => match infer a d with
      | some e => infer b e
      | none => none
  | .residual a, d => match infer a d with
      | some e => if e = d then some d else none
      | none => none
  | .concat a b, d => match infer a d, infer b d with
      | some e₁, some e₂ => some (.add e₁ e₂)
      | _, _ => none

theorem infer_sound : ∀ (r : Raw) (d e : DimE), infer r d = some e →
    ∀ ρ, Shaped ρ r (d.eval ρ) (e.eval ρ)
  | .prim (.linear din dout), d, e, h, ρ => by
      simp only [infer] at h
      split at h
      · rename_i hd; cases h; subst hd; exact .linear
      · cases h
  | .prim .pointwise, d, e, h, ρ => by
      simp only [infer, Option.some.injEq] at h; subst h; exact .pointwise
  | .prim (.attention hh dh), d, e, h, ρ => by
      simp only [infer] at h
      split at h
      · rename_i hd; cases h; subst hd; exact .attention
      · cases h
  | .prim .scan, d, e, h, ρ => by
      simp only [infer, Option.some.injEq] at h; subst h; exact .scan
  | .seq a b, d, e, h, ρ => by
      simp only [infer] at h
      split at h
      · rename_i m hm; exact .seq (infer_sound a d m hm ρ) (infer_sound b m e h ρ)
      · cases h
  | .residual a, d, e, h, ρ => by
      simp only [infer] at h
      split at h
      · rename_i m hm
        split at h
        · rename_i hmd; cases h; subst hmd
          exact .residual (infer_sound a m m hm ρ)
        · cases h
      · cases h
  | .concat a b, d, e, h, ρ => by
      simp only [infer] at h
      split at h
      · rename_i e₁ e₂ h₁ h₂; cases h
        exact .concat (infer_sound a d e₁ h₁ ρ) (infer_sound b d e₂ h₂ ρ)
      · cases h

def dModel : DimE := .mul (.var 1) (.var 2)
def tBlock : Raw :=
  .seq (.residual (.seq (.prim .pointwise) (.prim (.attention (.var 1) (.var 2)))))
       (.residual (.seq (.prim (.linear dModel (.var 3))) (.prim (.linear (.var 3) dModel))))
def mBlock : Raw :=
  .residual (.seq (.concat (.seq (.prim (.linear dModel dModel)) (.prim .scan)) (.prim .pointwise))
                  (.prim (.linear (.add dModel dModel) dModel)))
def hybrid : Raw := .seq tBlock (.seq mBlock tBlock)

theorem tBlock_ok : infer tBlock dModel = some dModel := by decide
theorem hybrid_ok : infer hybrid dModel = some dModel := by decide
theorem hybrid_shaped (ρ : Nat → Nat) : Shaped ρ hybrid (dModel.eval ρ) (dModel.eval ρ) :=
  infer_sound hybrid dModel dModel hybrid_ok ρ

end ArchCalc
