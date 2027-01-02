import ArchCalc.Basic

namespace ArchCalc
open Arch

theorem not_causal_seq_of_post_injective {α : Type} {d e g : Nat} (a : Arch α d e)
    (name : String) (f : Vec α e → Vec α g) (hf : ∀ u v, f u = f v → u = v)
    (ha : ¬ Causal a.denote) : ¬ Causal (Arch.seq a (.tokenwise name f)).denote := by
  intro hc
  apply ha
  intro x y t hxy
  exact hf _ _ (hc x y t hxy)

theorem not_causal_seq_of_pre_section {α : Type} {d e g : Nat} (a : Arch α e g)
    (name : String) (f : Vec α d → Vec α e) (s : Vec α e → Vec α d) (hs : ∀ v, f (s v) = v)
    (ha : ¬ Causal a.denote) : ¬ Causal (Arch.seq (.tokenwise name f) a).denote := by
  intro hc
  apply ha
  intro x y t hxy
  have hx : (fun r => f (s (x r))) = x := funext fun r => hs (x r)
  have hy : (fun r => f (s (y r))) = y := funext fun r => hs (y r)
  have := hc (fun r => s (x r)) (fun r => s (y r)) t
    (fun r hr => by show s (x r) = s (y r); rw [hxy r hr])
  simp only [denote] at this
  rw [hx, hy] at this
  exact this

theorem not_causal_residual_of_cancel {α : Type} {d : Nat} (add : Vec α d → Vec α d → Vec α d)
    (hadd : ∀ u v w, add u v = add u w → v = w) (a : Arch α d d)
    (ha : ¬ Causal a.denote) : ¬ Causal (Arch.residual add a).denote := by
  intro hc
  apply ha
  intro x y t hxy
  have h1 := hc x y t hxy
  simp only [denote] at h1
  rw [hxy t (Nat.le_refl t)] at h1
  exact hadd _ _ _ h1

theorem not_causal_parallel_of_left_recoverable {α : Type} {d e₁ e₂ g : Nat}
    (a : Arch α d e₁) (b : Arch α d e₂) (merge : Vec α e₁ → Vec α e₂ → Vec α g)
    (hm : ∀ u u' v v', merge u v = merge u' v' → u = u')
    (ha : ¬ Causal a.denote) : ¬ Causal (Arch.parallel a b merge).denote := by
  intro hc
  apply ha
  intro x y t hxy
  exact hm _ _ _ _ (hc x y t hxy)

end ArchCalc
