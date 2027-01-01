//! Contiguous f32 vectors with ordered add, subtract, multiply, divide
//! and raw constants. The caller iterates step in the declared direction,
//! storing each output at its original position. Prefill supplies the seed.
use super::{RustPackage, ScanError, ScanPlan, plan, rust, scalar::Built, scan::Step};
use mf_air::se3;
use std::fmt::Write;

pub enum Target {
    Rust,
    Onnx,
    StableHlo,
}

pub trait Lowering {
    fn supports<'a>(&self, design: &'a se3::Program) -> Built<ScanPlan<'a>>;
    fn emit(&self, scan: &ScanPlan<'_>, limit: usize) -> Built<Source>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Rust(RustPackage),
    Onnx(Box<Onnx>),
    StableHlo(StableHlo),
}

impl Lowering for Target {
    fn supports<'a>(&self, design: &'a se3::Program) -> Built<ScanPlan<'a>> {
        plan(design)
    }

    fn emit(&self, scan: &ScanPlan<'_>, limit: usize) -> Built<Source> {
        match self {
            Self::Rust => rust(scan, limit).map(Source::Rust),
            Self::Onnx => Ok(Source::Onnx(Box::new(onnx(scan, limit)?))),
            Self::StableHlo => hlo(scan, limit).map(Source::StableHlo),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct F32Vector {
    pub name: &'static str,
    pub width: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Initializer {
    pub name: String,
    /// Little endian raw binary32, rank one.
    pub words: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Node {
    pub op: &'static str,
    pub args: Vec<String>,
    pub output: String,
}

/// Default-domain ONNX graph for worker serialization. All node outputs
/// and initializers have the same type and shape as the first input.
/// The prefill graph has only its output initializer and no inputs.
#[derive(Debug, PartialEq, Eq)]
pub struct Onnx {
    pub ir_version: u32,
    pub opset: u32,
    pub prefill: Initializer,
    pub inputs: [F32Vector; 2],
    pub outputs: [F32Vector; 2],
    pub initializers: Vec<Initializer>,
    pub nodes: Vec<Node>,
    pub rounds: usize,
    pub reverse: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StableHlo {
    pub module: String,
    pub rounds: usize,
    pub reverse: bool,
}

fn name(index: usize) -> String {
    match index {
        0 => "state_in".to_owned(),
        1 => "frame".to_owned(),
        i => format!("v{i}"),
    }
}

fn operations(op: &str) -> Built<(&'static str, &'static str)> {
    match op {
        "add" => Ok(("Add", "add")),
        "sub" => Ok(("Sub", "subtract")),
        "mul" => Ok(("Mul", "multiply")),
        "div" => Ok(("Div", "divide")),
        _ => Err(ScanError::Unsupported(op.to_owned())),
    }
}

fn outputs(p: &ScanPlan<'_>) -> [(&'static str, usize); 2] {
    [("state_out", p.carry()), ("output", p.output)]
}

// Bound the in-memory graph, including raw data and names. Serialization
// has a separate limit in the worker.
fn onnx(p: &ScanPlan<'_>, mut remaining: usize) -> Built<Onnx> {
    let mut charge = |n| {
        remaining = remaining.checked_sub(n).ok_or(ScanError::Size)?;
        Ok::<(), ScanError>(())
    };
    charge(size_of::<Onnx>())?;
    charge(p.initial.len())?;
    charge("state_out".len())?;
    let vector = |name| F32Vector {
        name,
        width: p.width(),
    };
    let mut graph = Onnx {
        ir_version: 9,
        opset: 18,
        prefill: Initializer {
            name: "state_out".into(),
            words: p.initial.to_vec(),
        },
        inputs: [vector("state_in"), vector("frame")],
        outputs: [vector("state_out"), vector("output")],
        initializers: Vec::new(),
        nodes: Vec::new(),
        rounds: p.rounds(),
        reverse: p.reverse,
    };
    let mut node = |op, args: Vec<String>, output: String| {
        charge(size_of::<Node>())?;
        charge(output.len())?;
        for arg in &args {
            charge(size_of::<String>() + arg.len())?;
        }
        graph.nodes.push(Node { op, args, output });
        Ok::<(), ScanError>(())
    };
    for (i, step) in p.steps.iter().enumerate() {
        if let Step::Binary(op, a, b) = *step {
            node(operations(op)?.0, vec![name(a), name(b)], name(i + 2))?;
        }
    }
    for (result, i) in outputs(p) {
        node("Identity", vec![name(i)], result.into())?;
    }
    for (i, step) in p.steps.iter().enumerate() {
        if let Step::Literal(bits) = step {
            let name = name(i + 2);
            charge(size_of::<Initializer>() + name.len())?;
            charge(bits.len())?;
            graph.initializers.push(Initializer {
                name,
                words: bits.to_vec(),
            });
        }
    }
    Ok(graph)
}

struct Text {
    module: String,
    limit: usize,
}

impl Text {
    fn push(&mut self, s: &str) -> Built<()> {
        self.reserve(s.len())?;
        self.module.push_str(s);
        Ok(())
    }
    fn reserve(&mut self, n: usize) -> Built<()> {
        self.limit = self.limit.checked_sub(n).ok_or(ScanError::Size)?;
        self.module.try_reserve(n).map_err(|_| ScanError::Size)
    }
    fn literal(&mut self, name: &str, ty: &str, bytes: &[u8]) -> Built<()> {
        self.push(&format!("    %{name} = stablehlo.constant dense<"))?;
        if !bytes.is_empty() {
            self.push("\"0x")?;
            self.reserve(bytes.len().checked_mul(2).ok_or(ScanError::Size)?)?;
            for byte in bytes {
                write!(self.module, "{byte:02X}").map_err(|_| ScanError::Size)?;
            }
            self.push("\"")?;
        }
        self.push(&format!("> : {ty}\n"))
    }
}

fn hlo(p: &ScanPlan<'_>, limit: usize) -> Built<StableHlo> {
    let ty = format!("tensor<{}xf32>", p.width());
    let mut w = Text {
        module: String::new(),
        limit,
    };
    w.push(&format!("module {{\n  func.func @prefill() -> {ty} {{\n"))?;
    w.literal("state_out", &ty, p.initial)?;
    w.push(&format!("    return %state_out : {ty}\n  }}\n  func.func @step(%state_in: {ty}, %frame: {ty}) -> ({ty}, {ty}) {{\n"))?;
    for (i, step) in p.steps.iter().enumerate() {
        let out = name(i + 2);
        match *step {
            Step::Literal(bits) => w.literal(&out, &ty, bits)?,
            Step::Binary(op, a, b) => w.push(&format!(
                "    %{out} = stablehlo.{} %{}, %{} : {ty}\n",
                operations(op)?.1,
                name(a),
                name(b)
            ))?,
        }
    }
    for (result, i) in outputs(p) {
        w.push(&format!(
            "    %{result} = stablehlo.reshape %{} : ({ty}) -> {ty}\n",
            name(i)
        ))?;
    }
    w.push(&format!(
        "    return %state_out, %output : {ty}, {ty}\n  }}\n}}\n"
    ))?;
    Ok(StableHlo {
        module: w.module,
        rounds: p.rounds(),
        reverse: p.reverse,
    })
}
