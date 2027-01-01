import Lean

open Lean Elab

/-- Inspect local declarations, including opaque and theorem bodies. -/
def checkAdded (before after : Environment) : IO Unit := do
  let hole := PersistentHashMap.foldlNewEntries (fun found name decl =>
    if decl.type.hasSorry || (decl.value? true).any Expr.hasSorry then some name else found)
    after.constants.map₂ before.constants.map₂ none
  if let some name := hole then
    throw <| IO.userError s!"{name} uses `sorry` (sorryAx). Supply a complete proof."

/-- Lean saves the environment of an example in its info tree before discarding it. -/
partial def checkContexts (env : Environment) : InfoTree → IO Unit
  | .context (.commandCtx ctx) tree => do
    checkAdded env ctx.env
    checkContexts ctx.env tree
  | .context _ tree => checkContexts env tree
  | .node _ children => do
    for child in children do checkContexts env child
  | .hole _ => pure ()

def main (args : List String) : IO Unit := do
  let [file, mod] := args | throw <| IO.userError "Expected a source file and module name."
  -- One frontend per process. Initialize imports once, before processing commands.
  unsafe Lean.enableInitializersExecution
  let ctx := Parser.mkInputContext (← IO.FS.readFile file) file
  let (header, parser, messages) ← Parser.parseHeader ctx
  let opts := Elab.async.set {} false
  let (env, messages) ← processHeader header opts messages ctx (mainModule := mod.toName)
  if messages.hasErrors then
    for msg in messages.toList do IO.eprint (← msg.toString)
    throw <| IO.userError s!"Cannot import dependencies of {file}."
  let state ← IO.processCommands ctx parser (Command.mkState env messages opts)
  let result := state.commandState
  if result.messages.hasErrors then
    for msg in result.messages.toList do IO.eprint (← msg.toString)
    throw <| IO.userError s!"Cannot elaborate {file}."
  checkAdded env result.env
  for tree in result.infoState.trees do checkContexts result.env tree
