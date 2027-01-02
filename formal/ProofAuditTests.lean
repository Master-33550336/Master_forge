import ProofAudit

open Lean Elab Command ProofAudit

run_cmd do
  for (mod, target, expected) in [
      (`ArchCalc.Shapes, `ArchCalc.hybrid_ok, true),
      (`ArchCalc.Basic, `ArchCalc.Arch.causal_of_isCausal, true),
      (`ArchCalc.Shapes, `ArchCalc.dModel, false),
      (`ArchCalc.Shapes, `ArchCalc.absent, false),
      (`ArchCalc.Basic, `ArchCalc.hybrid_ok, false)] do
    let observed ← liftCoreM (auditTarget mod target)
    if observed != expected then
      throwError "Unexpected audit result for {target} in {mod}"
  if permitted `sorryAx || permitted `custom || permitted `Lean.ofReduceBool then
    throwError "Only ordinary kernel axioms are allowed here"
