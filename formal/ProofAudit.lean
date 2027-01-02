import Lean
import ArchCalc

open Lean Elab Command

namespace ProofAudit

def permitted (ax : Name) : Bool :=
  #[`propext, `Classical.choice, `Quot.sound].contains ax

/-- Check the named theorem in its defining module before following dependencies.
    A missing name would otherwise yield an empty list of axioms. -/
def auditTarget (mod target : Name) : CoreM Bool := do
  let env ← getEnv
  let some (.thmInfo _) := env.find? target | return false
  let some index := env.getModuleIdxFor? target | return false
  unless env.header.moduleNames[index.toNat]? == some mod do return false
  return (← collectAxioms target).all permitted

-- Check the trusted library as a whole, including private definitions.
run_cmd do
  for (mod, target) in [
      (`ArchCalc.Loops, `ArchCalc.Loops.loopOrder),
      (`ArchCalc.Loops, `ArchCalc.Loops.split),
      (`ArchCalc.Loops, `ArchCalc.Loops.unroll),
      (`ArchCalc.Loops, `ArchCalc.Loops.bufferReuse),
      (`ArchCalc.Basic, `ArchCalc.Arch.causal_of_isCausal),
      (`ArchCalc.Shapes, `ArchCalc.infer_sound),
      (`ArchCalc.Certificates, `ArchCalc.observed_prefix)] do
    unless ← liftCoreM (auditTarget mod target) do
      throwError "Check the theorem {target} in {mod} and its dependencies"
  let env ← getEnv
  for (name, info) in env.constants.toList do
    let some index := env.getModuleIdxFor? name | continue
    let origin := env.header.moduleNames[index.toNat]!
    unless (`ArchCalc).isPrefixOf origin do continue
    if let .axiomInfo _ := info then
      throwError "Remove the new axiom {name} in {origin}"
    for ax in ← collectAxioms name do
      unless permitted ax do
        throwError "Remove the dependency of {name} on {ax}"

end ProofAudit
