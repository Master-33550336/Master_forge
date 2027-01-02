//! Lower serial, fixed-shape binary32 operations in source order.
//! Resolve external references under the active request lock. Only this
//! walk assigns logical slots, orders instructions and constructs cuts.
use super::{Order, RecordLimits, bindings::assemble_program, compile::encoding, search::Block};
use mf_air::{
    se3::{self, Digest, Input, Node},
    v3_types::{DType, Dim, Element, Port, Setting, Type},
};
use mf_types::{
    ObjectType,
    records::{
        Arithmetic, CutKind, Instruction, Interpreted, LengthRule, LogicalOperand, LogicalSlot,
        NonEmpty, OperationForm, Placement, Program, ProgramCut, ProgramMaps,
    },
};

/// A lookup of an individual pinned dependency, never a serialized
/// message. Positions are in the submitted regions and the ordered target.
#[derive(Debug)]
pub enum Binding<'a> {
    Domain,
    FaultOrder,
    EffectOrder,
    CommitOrder,
    StopOrder,
    Options,
    Observer,
    Rounding,
    Subnormals,
    Nan,
    Sign,
    Payload,
    SeedRule,
    KeyRule,
    Type(&'a Port),
    Site(usize, usize),
    IndexMap(usize, usize, usize),
    StepDomain(usize, usize),
    Settings(usize, usize, &'a Node),
    Mode(usize, usize),
    Guard(usize, usize),
    Faults(usize, usize),
    Effects(usize, usize),
    Commits(usize, usize),
    Stops(usize, usize),
    Rule(usize, usize),
    SourceCut(usize, usize, &'a CutKind),
    TargetCut(usize, &'a CutKind),
    Relation(Digest, Digest),
    Live(Digest, &'a [LogicalSlot]),
    Transfer(Digest),
    LoopBody(
        usize,
        std::ops::Range<usize>,
        &'a [LogicalSlot],
        &'a [LogicalSlot],
    ),
    Invariant(usize, usize),
    Measure(usize, usize),
}

/// Resolve the exact dependency for this ordered design and variant.
/// An unavailable binding excludes the variant. No digest is a verdict.
pub trait Bindings {
    fn resolve(&self, root: Digest, variant: Digest, part: Binding<'_>) -> Result<Digest, Block>;
}

struct Builder<'a> {
    order: &'a Order<'a>,
    refs: &'a dyn Bindings,
    arithmetic: Arithmetic,
    maps: ProgramMaps,
    next: u64,
    limits: RecordLimits,
}

type Built<T> = Result<T, Block>;
type Ports = (Vec<LogicalSlot>, Vec<LogicalSlot>);

impl Builder<'_> {
    fn get(&self, part: Binding<'_>) -> Built<Digest> {
        self.refs
            .resolve(self.order.root(), self.maps.variant, part)
    }
    fn slot(&mut self, p: &Port) -> Built<LogicalSlot> {
        let Type::Tensor(precision, axes) = &p.ty else {
            return Err(Block::Excluded("Use tensor ports for this lowering."));
        };
        if precision.element != Element::Concrete(DType::F32)
            || !matches!(precision.floor, None | Some(DType::F32))
        {
            return Err(Block::Excluded(
                "Use binary32 tensor ports for this lowering.",
            ));
        }
        let shape = axes
            .iter()
            .map(|axis| match axis.dim {
                Dim::Literal(n) if n >= 0 => Ok(LengthRule::Fixed(n as u64)),
                _ => Err(Block::Excluded("Resolve the tensor shape before lowering.")),
            })
            .collect::<Built<_>>()?;
        let slot = self.next;
        self.next = slot.checked_add(1).ok_or(Block::Budget)?;
        Ok(LogicalSlot {
            slot,
            version: 0,
            type_id: self.get(Binding::Type(p))?,
            shape,
            format: "f32".into(),
        })
    }

    fn cut(&mut self, region: usize, row: usize, kind: CutKind, live: &[LogicalSlot]) -> Built<()> {
        let source = self.get(Binding::SourceCut(region, row, &kind))?;
        let target = self.get(Binding::TargetCut(
            self.arithmetic.instructions.len(),
            &kind,
        ))?;
        let relation = self.get(Binding::Relation(source, target))?;
        self.maps
            .live_maps
            .push(self.get(Binding::Live(relation, live))?);
        self.maps.cuts.push(ProgramCut {
            kind,
            source,
            target,
            relation,
        });
        Ok(())
    }

    fn region(&mut self, r: usize, body: bool) -> Built<Ports> {
        let region = &self.order.facts.regions()[r];
        let source = region.region;
        if !source.states.is_empty() || !source.interface.entry.is_empty() {
            return Err(Block::Excluded(
                "Resolve state and entry effects before scalar lowering.",
            ));
        }
        let params = source
            .parameters
            .iter()
            .map(|p| self.slot(p))
            .collect::<Built<Vec<_>>>()?;
        let mut live = params.clone();
        let mut rows: Vec<Vec<LogicalSlot>> = vec![];
        let lookup = |input: Input, values: &[Vec<LogicalSlot>]| match input {
            Input::Parameter(i) => params[i].clone(),
            Input::Result(i, j) => values[i][j].clone(),
        };
        self.cut(r, 0, CutKind::Entry, &live)?;
        let mut previous = None;
        for round in self.order.regions()[r].rounds() {
            for i in round.clone() {
                let node = &source.rows[i];
                let scan = match node.operation.as_str() {
                    "core.tensor/const@1"
                    | "core.tensor/add@1"
                    | "core.tensor/sub@1"
                    | "core.tensor/mul@1"
                    | "core.tensor/div@1" => false,
                    "core.ctrl/scan@1" if !body => true,
                    _ => return Err(Block::Unsupported(node.operation.clone())),
                };
                let op = se3::meaning(&node.operation)
                    .ok_or_else(|| Block::Unsupported(node.operation.clone()))?;
                let inputs = node
                    .inputs
                    .iter()
                    .enumerate()
                    .map(|(j, &input)| {
                        let from = lookup(input, &rows);
                        Ok(LogicalOperand {
                            slot: from.slot,
                            version: from.version,
                            index_map: self.get(Binding::IndexMap(r, i, j))?,
                            format: from.format,
                        })
                    })
                    .collect::<Built<_>>()?;
                let results = node
                    .results
                    .iter()
                    .map(|p| self.slot(p))
                    .collect::<Built<Vec<_>>>()?;
                self.cut(r, i, CutKind::PossibleFault, &live)?;
                let mut loop_order = vec![];
                let mut arms = vec![];
                if scan {
                    let [
                        Some(Setting::Number(_, n)),
                        Some(Setting::Number(_, m)),
                        Some(Setting::Number(_, axis)),
                        Some(Setting::Number(_, direction)),
                    ] = node.attributes.settings.as_slice()
                    else {
                        return Err(Block::Unsupported(node.operation.clone()));
                    };
                    if n.as_slice() != 1u64.to_le_bytes()
                        || m.as_slice() != 1u64.to_le_bytes()
                        || axis.as_slice() != [0]
                        || !matches!(direction.as_slice(), [0] | [1])
                    {
                        return Err(Block::Unsupported(node.operation.clone()));
                    }
                    loop_order.push(u64::from(axis[0]));
                    self.cut(r, i, CutKind::LoopHead, &live)?;
                    self.maps
                        .invariants
                        .push(self.get(Binding::Invariant(r, i))?);
                    self.maps.measures.push(self.get(Binding::Measure(r, i))?);
                    let start = self.arithmetic.instructions.len();
                    let child = node.children[0];
                    let (args, yields) = self.region(child, true)?;
                    arms.push(self.get(Binding::LoopBody(
                        child,
                        start..self.arithmetic.instructions.len(),
                        &args,
                        &yields,
                    ))?);
                }
                let mode = self.get(Binding::Mode(r, i))?;
                let options = match node.attributes.settings.as_slice() {
                    [Some(Setting::Literal(bytes))] => *ObjectType::BLOB.id_of(bytes).as_bytes(),
                    _ => self.get(Binding::Settings(r, i, node))?,
                };
                let step = Interpreted {
                    form: if scan {
                        OperationForm::Scan
                    } else {
                        OperationForm::Primitive
                    },
                    operation: *op.digest(),
                    semantics: *op.digest(),
                    version: node.operation.clone(),
                    inputs,
                    results: results.clone(),
                    domain: self.get(Binding::StepDomain(r, i))?,
                    loop_order,
                    reduction_order: vec![],
                    accumulators: vec![],
                    conversions: vec![],
                    fusion: None,
                    rounding: self.get(Binding::Rounding)?,
                    subnormals: self.get(Binding::Subnormals)?,
                    nan: self.get(Binding::Nan)?,
                    sign: self.get(Binding::Sign)?,
                    payload: self.get(Binding::Payload)?,
                    masks: vec![],
                    seed_rule: self.get(Binding::SeedRule)?,
                    key_rule: self.get(Binding::KeyRule)?,
                    guards: vec![self.get(Binding::Guard(r, i))?],
                    arms,
                    predecessors: previous.into_iter().collect(),
                    faults: self.get(Binding::Faults(r, i))?,
                    effects: self.get(Binding::Effects(r, i))?,
                    commits: self.get(Binding::Commits(r, i))?,
                    stops: self.get(Binding::Stops(r, i))?,
                    mode,
                    options,
                };
                previous = Some(self.arithmetic.instructions.len() as u64);
                self.arithmetic
                    .instructions
                    .push(Instruction::Interpreted(Box::new(step)));
                self.arithmetic.implementation_modes.push(mode);
                self.maps.sites.push(self.get(Binding::Site(r, i))?);
                self.maps
                    .construction_rules
                    .push(self.get(Binding::Rule(r, i))?);
                self.arithmetic
                    .encode(self.limits.bytes, self.limits.depth)
                    .map_err(encoding)?;
                live.clear();
                for (param, fact) in params.iter().zip(&region.parameters) {
                    if fact.last_use > i + 1 {
                        live.push(param.clone());
                    }
                }
                rows.push(results);
                for (values, row) in rows.iter().zip(&region.rows) {
                    for (slot, fact) in values.iter().zip(&row.results) {
                        if fact.last_use > i + 1 {
                            live.push(slot.clone());
                        }
                    }
                }
                if scan {
                    self.cut(r, i, CutKind::Join, &live)?;
                }
            }
        }
        let outputs = source
            .yields
            .iter()
            .map(|(_, input)| lookup(*input, &rows))
            .collect::<Vec<_>>();
        if !body {
            self.cut(r, source.rows.len(), CutKind::Commit, &outputs)?;
        }
        self.cut(r, source.rows.len(), CutKind::Exit, &outputs)?;
        Ok((params, outputs))
    }
}

/// Produce the plan's two preimages. The same walk runs when freezing a
/// candidate and when reopening it for independent package checks.
pub fn compile_schedule(
    order: &Order<'_>,
    variant: Digest,
    selection_rule: Digest,
    placement: Placement,
    refs: &dyn Bindings,
    limits: RecordLimits,
) -> Built<Program> {
    let root = order.root();
    let get = |part| refs.resolve(root, variant, part);
    let arithmetic = Arithmetic {
        domain: get(Binding::Domain)?,
        inputs: vec![],
        results: vec![],
        instructions: vec![],
        selection_rule,
        fault_order: get(Binding::FaultOrder)?,
        effect_order: get(Binding::EffectOrder)?,
        commit_order: get(Binding::CommitOrder)?,
        stop_order: get(Binding::StopOrder)?,
        implementation_modes: vec![],
        options: get(Binding::Options)?,
    };
    let mut closure: Vec<_> = order
        .facts
        .regions()
        .iter()
        .flat_map(|r| &r.rows)
        .filter_map(|row| se3::meaning(&row.node.operation).map(|m| *m.digest()))
        .collect();
    closure.sort_unstable();
    closure.dedup();
    closure.insert(0, root);
    let maps = ProgramMaps {
        source_closure: NonEmpty(closure),
        entry: root,
        variant,
        observer: get(Binding::Observer)?,
        sites: vec![],
        cuts: vec![],
        live_maps: vec![],
        transfer_maps: placement
            .transfers
            .iter()
            .map(|&t| get(Binding::Transfer(t)))
            .collect::<Built<_>>()?,
        invariants: vec![],
        premises: vec![],
        measures: vec![],
        construction_rules: vec![],
    };
    let mut builder = Builder {
        order,
        refs,
        arithmetic,
        maps,
        next: 0,
        limits,
    };
    let (inputs, results) = builder.region(order.regions().len() - 1, false)?;
    builder.arithmetic.inputs = inputs;
    builder.arithmetic.results = results;
    assemble_program((builder.arithmetic, placement, builder.maps), limits).map_err(encoding)
}
