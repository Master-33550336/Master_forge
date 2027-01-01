//! Typed fields shared by the air-se/3 reader, builder and reference.
//! Positions are local to the enclosing signature or region. These are
//! declarations, not evidence of admission or authority to execute.
pub use crate::DType;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    Concrete(DType),
    Variable(u64),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Precision {
    pub element: Element,
    pub floor: Option<DType>,
    pub unit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dim {
    Length(u64),
    Literal(i64),
    Add(Box<Dim>, Box<Dim>),
    Scale(i64, Box<Dim>),
    Quotient(Box<Dim>, i64),
    Remainder(Box<Dim>, i64),
    Product(Box<Dim>, Box<Dim>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AxisRole {
    None,
    Time,
    Batch,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Axis {
    pub dim: Dim,
    pub role: AxisRole,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    Strict,
    Named(String),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Tensor(Precision, Vec<Axis>),
    Key(String, u32),
    Token(Channel),
    State(Box<Type>),
    Tuple(Vec<Type>),
    Term(String),
    Set(Box<Type>),
    Opaque(String, [u8; 32]),
    Distribution(Box<Type>),
    Shaped(Precision),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StateLaw {
    Recurrent,
    Append(u8),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Value,
    Input,
    Output,
    Parameter { slot: u64, instance: u64 },
    Buffer,
    State { law: StateLaw, delay: u64 },
    Decay,
    RuleState,
    Objective,
    Metric,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Port {
    pub ty: Type,
    pub role: Role,
    pub name: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Range {
    pub low: Dim,
    pub high: Option<Dim>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Length {
    Open(Option<Range>),
    Fresh(Range),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Constraint {
    Equal(Dim, Dim),
    Divisible(Dim, i64),
    Within(Dim, Range),
    Conditioned {
        left: Dim,
        right: Dim,
        premises: Vec<Constraint>,
    },
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Scope {
    pub lengths: Vec<Length>,
    pub constraints: Vec<Constraint>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateLink {
    pub parameter: u64,
    pub yield_index: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Start {
    Given,
    Zeros,
    Literal(Vec<u8>),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Reset {
    Start,
    Zeros,
    Literal(Vec<u8>),
    Never,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Observation {
    Completion,
    Event,
    Checkpoint,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Interface {
    pub observations: Vec<Observation>,
    pub entry: Vec<Constraint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Common {
    Zero,
    MinusZero,
    One,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Setting {
    Number(DType, Vec<u8>),
    Numbers(DType, Vec<Vec<u8>>),
    Axes(Vec<u8>),
    Length(Dim),
    Literal(Vec<u8>),
    Common(Common),
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attributes {
    pub settings: Vec<Option<Setting>>,
    pub instance: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ExprType {
    Int,
    Bool,
    Digit,
    List(Box<ExprType>),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Expr {
    Int(i64),
    Local(u64),
    Setting(u64),
    Declared,
    Shape(u64),
    List(ExprType, Vec<Expr>),
    Range(Box<Expr>),
    Each(Box<Expr>, Box<Expr>),
    Keep(Box<Expr>, Box<Expr>),
    At(Box<Expr>, Box<Expr>),
    Count(Box<Expr>),
    Product(Box<Expr>),
    Stride(Box<Expr>, Box<Expr>),
    Find(Box<Expr>, Box<Expr>),
    Permutation(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Mod(Box<Expr>, Box<Expr>),
    Power(Box<Expr>, Box<Expr>),
    Equal(Box<Expr>, Box<Expr>),
    Less(Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Choose(Box<Expr>, Box<Expr>, Box<Expr>),
    Bits(Box<Expr>, Box<Expr>, Box<Expr>),
    Digit(Box<Expr>, Box<Expr>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fault {
    ShapeMismatch,
    AxisMissing,
    ElementCount,
    NotPermutation,
    SettingInvalid,
    EmptyAxis,
    IntegerOverflow,
    NotExact,
    IndexOutside,
    DivisorNotPositive,
    SwitchIndexOutside,
    LoopBoundExceeded,
    OpaqueFault,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ElementVariable {
    pub domain: Vec<DType>,
    pub unit_class: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OperandRule {
    One(Port),
    Group(u64),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ResultRule {
    One(Port),
    Group(u64),
    Repeat(Port, Expr),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChildRule {
    Exactly(u64),
    AtLeast(u64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingType {
    Number(DType, Option<i64>, Option<i64>),
    Numbers(DType),
    Axes,
    Length(u64),
    Literal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Guard {
    WithinRange,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Fresh {
    Builtin {
        computation: String,
        inputs: Vec<u64>,
        range: Range,
        guard: Guard,
        fault: Fault,
        site: u64,
    },
    Row {
        row: u64,
        result: u64,
        path: Vec<u64>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Operand { port: u64, path: Vec<u64> },
    Setting(u64),
    Result { port: u64, path: Vec<u64> },
    Fresh(Fresh),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Signature {
    pub elements: Vec<ElementVariable>,
    pub operands: Vec<OperandRule>,
    pub results: Vec<ResultRule>,
    pub settings: Vec<SettingType>,
    pub lengths: Vec<Vec<Source>>,
    pub constraints: Vec<Constraint>,
    pub children: ChildRule,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Presence {
    Required,
    Default(Setting),
    Optional,
}

/// Settings of a control use. Strict ports are checked separately from data ports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    Call,
    Map {
        sliced: u64,
        axis: u8,
    },
    Scan {
        carries: u64,
        sequences: u64,
        axis: u8,
        reverse: bool,
    },
    Cond,
    Switch,
    While {
        carries: u64,
        maximum: Option<u64>,
    },
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Boundary {
    pub parameters: Vec<Type>,
    pub yields: Vec<Type>,
    pub scope: Scope,
    pub entry: Vec<Constraint>,
}

/// The comparison of a stored row uses no assumptions about lengths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    True,
    False,
    Unknown,
}

/// A resource stop is separate from every fault named by an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Fault(Fault),
    Limit,
}
impl From<Refusal> for Stop {
    fn from(e: Refusal) -> Self {
        if e == LARGE || e == LIMIT {
            Self::Limit
        } else {
            Self::Fault(Fault::ShapeMismatch)
        }
    }
}
mod binding;
mod sources;
pub(crate) use sources::Producers;
pub use sources::RowSources;
mod composition;
mod dimensions;
pub(crate) use binding::Occurrences;
pub use binding::{Checks, VisitLengths};
pub use composition::{Decision, Outcome, Unknown};

/// A record error, as distinct from a fault at a reached row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub kind: &'static str,
    pub reason: &'static str,
    pub binder: Option<u64>,
    pub sites: Vec<Source>,
}
impl Refusal {
    const fn new(kind: &'static str, reason: &'static str) -> Self {
        Self {
            kind,
            reason,
            binder: None,
            sites: Vec::new(),
        }
    }
    fn at(mut self, k: u64, sites: &[Source]) -> Self {
        self.binder = Some(k);
        self.sites = sites.to_vec();
        self
    }
}
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ({}), check the declared ports and length sources",
            self.kind, self.reason
        )?;
        if let Some(k) = self.binder {
            write!(f, " for length {k} at {:?}", self.sites)?;
        }
        Ok(())
    }
}
impl std::error::Error for Refusal {}
type Result<T> = std::result::Result<T, Refusal>;
const SHAPE: Refusal = Refusal::new("ShapeMismatch", "shape");
const UNBOUND: Refusal = Refusal::new("ShapeMismatch", "unbound length");
const MULTIPLE: Refusal = Refusal::new("ShapeMismatch", "multiple length sources");
const EMPTY: Refusal = Refusal::new("ShapeMismatch", "empty range");
const LARGE: Refusal = Refusal::new("ProductTooLarge", "i64");
const LIMIT: Refusal = Refusal::new("LimitExceeded", "count or length");
const SPELLING: Refusal = Refusal::new("NotCanonical", "spelling");
const DANGLING: Refusal = Refusal::new("Dangling", "port");
const COUNT: Refusal = Refusal::new("PortMismatch", "count");
const SETTING: Refusal = Refusal::new("SettingInvalid", "type");
const AXIS: Refusal = Refusal::new("AxisMissing", "axis");
const STATE: Refusal = Refusal::new("StateMisused", "state");
const UNIT: Refusal = Refusal::new("UnitMismatch", "unit");
const ELEMENT: Refusal = Refusal::new("Unsupported", "element type");

fn index(n: u64) -> Result<usize> {
    usize::try_from(n).map_err(|_| LIMIT)
}
mod control;
pub use control::{AxisOrigin, arithmetic_fault, elementwise, reshape};
