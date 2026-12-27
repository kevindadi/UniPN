//! Generic data values, three-valued expressions, guards, and updates shared
//! across `UniversalModel`'s optional color/data profiles.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// A fully known scalar value used inside [`Val`], [`Expr`], and [`BoolExpr`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ConcreteVal {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Enum(String),
}

impl Eq for ConcreteVal {}

impl std::hash::Hash for ConcreteVal {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        core::mem::discriminant(self).hash(state);
        match self {
            Self::Bool(b) => b.hash(state),
            Self::Int(i) => i.hash(state),
            Self::Float(f) => f.to_bits().hash(state),
            Self::Str(s) => s.hash(state),
            Self::Enum(s) => s.hash(state),
        }
    }
}

impl fmt::Display for ConcreteVal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{b}"),
            Self::Int(i) => write!(f, "{i}"),
            Self::Float(v) => write!(f, "{v}"),
            Self::Str(s) => write!(f, "\"{s}\""),
            Self::Enum(s) => write!(f, "{s}"),
        }
    }
}

/// A scalar value in a variable store where `Unknown` is the absorbing top element.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Val {
    Concrete(ConcreteVal),
    Unknown,
}

impl Val {
    pub fn bool(b: bool) -> Self {
        Self::Concrete(ConcreteVal::Bool(b))
    }

    pub fn int(i: i64) -> Self {
        Self::Concrete(ConcreteVal::Int(i))
    }

    pub fn float(f: f64) -> Self {
        Self::Concrete(ConcreteVal::Float(f))
    }

    pub fn string(s: impl Into<String>) -> Self {
        Self::Concrete(ConcreteVal::Str(s.into()))
    }

    pub fn enum_val(s: impl Into<String>) -> Self {
        Self::Concrete(ConcreteVal::Enum(s.into()))
    }
}

impl fmt::Display for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Concrete(v) => write!(f, "{v}"),
            Self::Unknown => write!(f, "Unknown"),
        }
    }
}

/// Lossless structured runtime value for colored tokens and initial data stores.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DataVal {
    Bool(bool),
    Int(i64),
    Float(u64),
    Str(String),
    Enum(String),
    Struct(BTreeMap<String, DataVal>),
    Array(Vec<DataVal>),
    Unknown,
}

impl DataVal {
    pub fn bool(b: bool) -> Self {
        Self::Bool(b)
    }

    pub fn int(i: i64) -> Self {
        Self::Int(i)
    }

    pub fn float(f: f64) -> Self {
        Self::Float(f.to_bits())
    }

    pub fn str(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    pub fn enum_val(s: impl Into<String>) -> Self {
        Self::Enum(s.into())
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// Project a structured [`DataVal`] into a scalar [`Val`] for guard evaluation.
    pub fn to_scalar_val(&self) -> Val {
        match self {
            Self::Bool(b) => Val::Concrete(ConcreteVal::Bool(*b)),
            Self::Int(i) => Val::Concrete(ConcreteVal::Int(*i)),
            Self::Float(bits) => Val::Concrete(ConcreteVal::Float(f64::from_bits(*bits))),
            Self::Str(s) => Val::Concrete(ConcreteVal::Str(s.clone())),
            Self::Enum(s) => Val::Concrete(ConcreteVal::Enum(s.clone())),
            Self::Struct(_) | Self::Array(_) | Self::Unknown => Val::Unknown,
        }
    }

    /// Lift a scalar [`Val`] into a structured [`DataVal`].
    pub fn from_scalar_val(v: &Val) -> Self {
        match v {
            Val::Concrete(ConcreteVal::Bool(b)) => Self::Bool(*b),
            Val::Concrete(ConcreteVal::Int(i)) => Self::Int(*i),
            Val::Concrete(ConcreteVal::Float(f)) => Self::Float(f.to_bits()),
            Val::Concrete(ConcreteVal::Str(s)) => Self::Str(s.clone()),
            Val::Concrete(ConcreteVal::Enum(s)) => Self::Enum(s.clone()),
            Val::Unknown => Self::Unknown,
        }
    }
}

impl fmt::Display for DataVal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{b}"),
            Self::Int(i) => write!(f, "{i}"),
            Self::Float(bits) => write!(f, "{}", f64::from_bits(*bits)),
            Self::Str(s) => write!(f, "\"{s}\""),
            Self::Enum(s) => write!(f, "{s}"),
            Self::Struct(fields) => {
                write!(f, "{{")?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{k}:{v}")?;
                }
                write!(f, "}}")
            }
            Self::Array(items) => {
                write!(f, "[")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{v}")?;
                }
                write!(f, "]")
            }
            Self::Unknown => write!(f, "Unknown"),
        }
    }
}

/// Binary arithmetic operator.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

/// Comparison operator.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Value expression.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Expr {
    Lit(Val),
    Ref(String),
    BinOp {
        op: Op,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
}

/// Boolean guard using three-valued logic.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BoolExpr {
    True,
    Cmp {
        op: CmpOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    And(Box<BoolExpr>, Box<BoolExpr>),
    Or(Box<BoolExpr>, Box<BoolExpr>),
    Not(Box<BoolExpr>),
}

/// Simultaneous variable update map.
pub type VarUpdate = BTreeMap<String, Expr>;

/// Three-valued guard evaluation result. `Unknown` is treated as potentially
/// satisfied (over-approximation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GuardResult {
    True,
    False,
    Unknown,
}

impl GuardResult {
    pub fn is_not_false(self) -> bool {
        self != Self::False
    }
}

/// Evaluate a value expression against the variable store.
pub fn eval_expr(expr: &Expr, vars: &BTreeMap<String, Val>) -> Val {
    match expr {
        Expr::Lit(v) => v.clone(),
        Expr::Ref(name) => vars.get(name).cloned().unwrap_or(Val::Unknown),
        Expr::BinOp { op, lhs, rhs } => {
            let l = eval_expr(lhs, vars);
            let r = eval_expr(rhs, vars);
            eval_binop(op, &l, &r)
        }
    }
}

fn eval_binop(op: &Op, lhs: &Val, rhs: &Val) -> Val {
    match (lhs, rhs) {
        (Val::Concrete(l), Val::Concrete(r)) => eval_concrete_binop(op, l, r),
        _ => Val::Unknown,
    }
}

fn eval_concrete_binop(op: &Op, lhs: &ConcreteVal, rhs: &ConcreteVal) -> Val {
    match (lhs, rhs) {
        (ConcreteVal::Int(a), ConcreteVal::Int(b)) => {
            let result = match op {
                Op::Add => a.checked_add(*b),
                Op::Sub => a.checked_sub(*b),
                Op::Mul => a.checked_mul(*b),
                Op::Div => {
                    if *b == 0 {
                        return Val::Unknown;
                    }
                    a.checked_div(*b)
                }
                Op::Mod => {
                    if *b == 0 {
                        return Val::Unknown;
                    }
                    a.checked_rem(*b)
                }
            };
            result.map_or(Val::Unknown, Val::int)
        }
        (ConcreteVal::Float(a), ConcreteVal::Float(b)) => {
            let result = match op {
                Op::Add => a + b,
                Op::Sub => a - b,
                Op::Mul => a * b,
                Op::Div => a / b,
                Op::Mod => a % b,
            };
            Val::float(result)
        }
        _ => Val::Unknown,
    }
}

/// Evaluate a boolean guard against the variable store.
pub fn eval_guard(guard: &BoolExpr, vars: &BTreeMap<String, Val>) -> GuardResult {
    match guard {
        BoolExpr::True => GuardResult::True,
        BoolExpr::Cmp { op, lhs, rhs } => {
            let l = eval_expr(lhs, vars);
            let r = eval_expr(rhs, vars);
            eval_cmp(op, &l, &r)
        }
        BoolExpr::And(a, b) => {
            let ra = eval_guard(a, vars);
            if ra == GuardResult::False {
                return GuardResult::False;
            }
            let rb = eval_guard(b, vars);
            if rb == GuardResult::False {
                return GuardResult::False;
            }
            if ra == GuardResult::True && rb == GuardResult::True {
                GuardResult::True
            } else {
                GuardResult::Unknown
            }
        }
        BoolExpr::Or(a, b) => {
            let ra = eval_guard(a, vars);
            if ra == GuardResult::True {
                return GuardResult::True;
            }
            let rb = eval_guard(b, vars);
            if rb == GuardResult::True {
                return GuardResult::True;
            }
            if ra == GuardResult::False && rb == GuardResult::False {
                GuardResult::False
            } else {
                GuardResult::Unknown
            }
        }
        BoolExpr::Not(inner) => match eval_guard(inner, vars) {
            GuardResult::True => GuardResult::False,
            GuardResult::False => GuardResult::True,
            GuardResult::Unknown => GuardResult::Unknown,
        },
    }
}

fn eval_cmp(op: &CmpOp, lhs: &Val, rhs: &Val) -> GuardResult {
    match (lhs, rhs) {
        (Val::Concrete(l), Val::Concrete(r)) => {
            if eval_concrete_cmp(op, l, r) {
                GuardResult::True
            } else {
                GuardResult::False
            }
        }
        _ => GuardResult::Unknown,
    }
}

fn eval_concrete_cmp(op: &CmpOp, lhs: &ConcreteVal, rhs: &ConcreteVal) -> bool {
    match (lhs, rhs) {
        (ConcreteVal::Int(a), ConcreteVal::Int(b)) => match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b,
            CmpOp::Gt => a > b,
            CmpOp::Ge => a >= b,
        },
        (ConcreteVal::Float(a), ConcreteVal::Float(b)) => match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b,
            CmpOp::Gt => a > b,
            CmpOp::Ge => a >= b,
        },
        (ConcreteVal::Bool(a), ConcreteVal::Bool(b)) => match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            _ => false,
        },
        (ConcreteVal::Str(a), ConcreteVal::Str(b)) => match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            _ => false,
        },
        (ConcreteVal::Enum(a), ConcreteVal::Enum(b)) => match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            _ => false,
        },
        _ => false,
    }
}
