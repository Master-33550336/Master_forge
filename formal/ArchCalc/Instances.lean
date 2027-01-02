import ArchCalc.Basic

namespace ArchCalc
open Arch

class Scalar (α : Type) where
  zero : α
  one : α
  add : α → α → α
  mul : α → α → α
  sub : α → α → α
  div : α → α → α
  exp : α → α
  sqrt : α → α
  ofNat : Nat → α

instance : Scalar Float where
  zero := 0
  one := 1
  add := (· + ·)
  mul := (· * ·)
  sub := (· - ·)
  div := (· / ·)
  exp := Float.exp
  sqrt := Float.sqrt
  ofNat := Nat.toFloat

section Prims
variable {α : Type} [S : Scalar α]

def finSum : (n : Nat) → (Fin n → α) → α
  | 0, _ => S.zero
  | n + 1, f => S.add (finSum n (fun i => f i.castSucc)) (f (Fin.last n))

def dot {d : Nat} (u v : Vec α d) : α := finSum d (fun i => S.mul (u i) (v i))
def linear {d e : Nat} (W : Fin e → Fin d → α) (v : Vec α d) : Vec α e :=
  fun i => finSum d (fun j => S.mul (W i j) (v j))
def vadd {d : Nat} (u v : Vec α d) : Vec α d := fun i => S.add (u i) (v i)
def vmul {d : Nat} (u v : Vec α d) : Vec α d := fun i => S.mul (u i) (v i)
def sigmoid (z : α) : α := S.div S.one (S.add S.one (S.exp (S.sub S.zero z)))
def silu (z : α) : α := S.mul z (sigmoid z)
def rmsnormFn {d : Nat} (g : Vec α d) (v : Vec α d) : Vec α d :=
  let ms := S.div (dot v v) (S.ofNat d)
  fun i => S.mul (g i) (S.div (v i) (S.sqrt ms))

/-- The reduction visits only the allowed prefix. -/
def causalAttention {d : Nat} (Wq Wk Wv Wo : Fin d → Fin d → α) : Arch α d d :=
  .prefixMix "causal_softmax_attention" fun t pre =>
    let q := linear Wq (pre (Fin.last t))
    let score := fun s => S.exp (S.div (dot q (linear Wk (pre s))) (S.sqrt (S.ofNat d)))
    let z := finSum (t + 1) score
    let ctx : Vec α d := fun i =>
      S.div (finSum (t + 1) (fun s => S.mul (score s) (linear Wv (pre s) i))) z
    linear Wo ctx

def mlp {d h : Nat} (W1 : Fin h → Fin d → α) (W2 : Fin d → Fin h → α) : Arch α d d :=
  .tokenwise "mlp_silu" fun v => linear W2 (fun i => silu (linear W1 v i))

def rmsnorm {d : Nat} (g : Vec α d) : Arch α d d := .tokenwise "rmsnorm" (rmsnormFn g)

def causalConv4 {d : Nat} (K : Fin 4 → Vec α d) : Arch α d d :=
  .prefixMix "causal_conv1d_k4" fun t pre i =>
    finSum 4 (fun j => if h : j.val ≤ t then
        S.mul (K j i) (pre ⟨t - j.val, by omega⟩ i) else S.zero)

def selectiveScan {d : Nat} (Wdelta : Fin d → Fin d → α) (A Cvec : Vec α d) : Arch α d d :=
  .scan "selective_ssm_scan" d (fun _ => S.zero)
    (fun h x => fun i =>
      let dt := S.exp (linear Wdelta x i)
      S.add (S.mul (S.exp (S.mul dt (A i))) (h i)) (S.mul dt (x i)))
    (fun h _ => vmul Cvec h)

def tokenShift {d : Nat} (mu : Vec α d) : Arch α d d :=
  .prefixMix "token_shift" fun t pre i =>
    let prev := if h : 0 < t then pre ⟨t - 1, by omega⟩ i else S.zero
    S.add (S.mul (mu i) (pre (Fin.last t) i)) (S.mul (S.sub S.one (mu i)) prev)

/-- The first half of the state holds numerators, the second denominators. -/
def wkvScan {d : Nat} (w u : Vec α d) (Wk Wv : Fin d → Fin d → α) : Arch α d d :=
  .scan "rwkv_wkv" (d + d) (fun _ => S.zero)
    (fun st x => fun j =>
      if h : j.val < d then
        let i : Fin d := ⟨j.val, h⟩
        S.add (S.mul (S.exp (S.sub S.zero (w i))) (st j))
          (S.mul (S.exp (linear Wk x i)) (linear Wv x i))
      else
        let i : Fin d := ⟨j.val - d, by omega⟩
        S.add (S.mul (S.exp (S.sub S.zero (w i))) (st j)) (S.exp (linear Wk x i)))
    (fun st x => fun i =>
      let ek := S.mul (S.exp (u i)) (S.exp (linear Wk x i))
      S.div (S.add (st ⟨i.val, by omega⟩) (S.mul ek (linear Wv x i)))
            (S.add (st ⟨d + i.val, by omega⟩) ek))

def customStateUpdate {d k : Nat} (init : Vec α k) (step : Vec α k → Vec α d → Vec α k)
    (read : Vec α k → Vec α d → Vec α d) : Arch α d d :=
  .scan "custom_state_update" k init step read

end Prims

section Archs
variable {α : Type} [Scalar α] {d h : Nat}

structure TParams (α : Type) (d h : Nat) where
  (g1 g2 : Vec α d)
  (Wq Wk Wv Wo : Fin d → Fin d → α)
  W1 : Fin h → Fin d → α
  W2 : Fin d → Fin h → α

def transformerBlock (p : TParams α d h) : Arch α d d :=
  .seq (.residual vadd (.seq (rmsnorm p.g1) (causalAttention p.Wq p.Wk p.Wv p.Wo)))
       (.residual vadd (.seq (rmsnorm p.g2) (mlp p.W1 p.W2)))

structure MParams (α : Type) (d : Nat) where
  g : Vec α d
  (Win Wgate Wout Wdelta : Fin d → Fin d → α)
  K : Fin 4 → Vec α d
  (A C : Vec α d)

def mambaBlock (p : MParams α d) : Arch α d d :=
  .residual vadd
    (.seq (rmsnorm p.g)
      (.seq
        (.parallel
          (.seq (.tokenwise "in_proj" (linear p.Win))
            (.seq (causalConv4 p.K) (selectiveScan p.Wdelta p.A p.C)))
          (.tokenwise "gate" fun v i => silu (linear p.Wgate v i))
          vmul)
        (.tokenwise "out_proj" (linear p.Wout))))

structure RParams (α : Type) (d h : Nat) where
  (g1 g2 mu1 mu2 w u : Vec α d)
  (Wk Wv Wo : Fin d → Fin d → α)
  W1 : Fin h → Fin d → α
  W2 : Fin d → Fin h → α

def rwkvBlock (p : RParams α d h) : Arch α d d :=
  .seq (.residual vadd (.seq (rmsnorm p.g1)
          (.seq (tokenShift p.mu1) (.seq (wkvScan p.w p.u p.Wk p.Wv) (.tokenwise "Wo" (linear p.Wo))))))
       (.residual vadd (.seq (rmsnorm p.g2) (.seq (tokenShift p.mu2) (mlp p.W1 p.W2))))

structure HParams (α : Type) (d h k : Nat) where
  t : TParams α d h
  m : MParams α d
  r : RParams α d h
  init : Vec α k
  step : Vec α k → Vec α d → Vec α k
  read : Vec α k → Vec α d → Vec α d
  Wpred : Fin d → Fin d → α

def hybridBlock {k : Nat} (p : HParams α d h k) : Arch α d d :=
  .seq (transformerBlock p.t)
    (.seq (mambaBlock p.m)
      (.seq (rwkvBlock p.r)
        (.seq (.residual vadd (customStateUpdate p.init p.step p.read))
          (.tokenwise "latent_predictor_head" (linear p.Wpred)))))

def bidirectionalAttention (Wq Wk Wv : Fin d → Fin d → α) (window : Nat) : Arch α d d :=
  .globalMix "bidirectional_attention" fun x t =>
    let q := linear Wq (x t)
    let score := fun (s : Fin (window + 1)) =>
      Scalar.exp (dot q (linear Wk (x s.val)))
    let z := finSum (window + 1) score
    fun i => Scalar.div (finSum (window + 1) (fun s => Scalar.mul (score s) (linear Wv (x s.val) i))) z

end Archs

section Theorems
variable {α : Type} [Scalar α] {d h k : Nat}

theorem transformer_causal (p : TParams α d h) : Causal (transformerBlock p).denote :=
  causal_of_isCausal _ rfl

theorem mamba_causal (p : MParams α d) : Causal (mambaBlock p).denote :=
  causal_of_isCausal _ rfl

theorem rwkv_causal (p : RParams α d h) : Causal (rwkvBlock p).denote :=
  causal_of_isCausal _ rfl

theorem hybrid_causal (p : HParams α d h k) : Causal (hybridBlock p).denote :=
  causal_of_isCausal _ rfl

theorem deep_hybrid_causal (p : HParams α d h k) (n : Nat) :
    Causal (stack n (hybridBlock p)).denote :=
  causal_stack _ rfl n

theorem transformer_causal_float (p : TParams Float d h) :
    Causal (transformerBlock p).denote :=
  transformer_causal p

theorem bidirectional_not_certified (Wq Wk Wv : Fin d → Fin d → α) (w : Nat) :
    (bidirectionalAttention Wq Wk Wv w).isCausal = false := rfl

end Theorems
end ArchCalc
