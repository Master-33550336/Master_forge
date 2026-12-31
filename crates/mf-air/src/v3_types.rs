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
