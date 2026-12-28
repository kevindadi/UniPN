//! Generic data values, three-valued expressions, guards, and updates shared
//! across `UniversalModel`'s optional color/data profiles.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

/// Canonicalize float bits so `-0.0 == +0.0` and all `NaN` bit patterns collapse
/// onto a single representative, keeping `PartialEq`, `Eq`, and `Hash` consistent.
pub(crate) fn canonical_float_bits(f: f64) -> u64 {
    if f.is_nan() {
        f64::NAN.to_bits()
    } else if f == 0.0 {
        0.0_f64.to_bits()
    } else {
        f.to_bits()
    }
}

/// A fully known scalar value used inside [`Val`], [`Expr`], and [`BoolExpr`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ConcreteVal {
    Unit,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Enum(String),
}

impl PartialEq for ConcreteVal {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unit, Self::Unit) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => {
                canonical_float_bits(*a) == canonical_float_bits(*b)
            }
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Enum(a), Self::Enum(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for ConcreteVal {}

impl std::hash::Hash for ConcreteVal {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        core::mem::discriminant(self).hash(state);
        match self {
            Self::Unit => {}
            Self::Bool(b) => b.hash(state),
            Self::Int(i) => i.hash(state),
            Self::Float(f) => canonical_float_bits(*f).hash(state),
            Self::Str(s) => s.hash(state),
            Self::Enum(s) => s.hash(state),
        }
    }
}

impl fmt::Display for ConcreteVal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unit => write!(f, "dot"),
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
    pub fn unit() -> Self {
        Self::Concrete(ConcreteVal::Unit)
    }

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
    Unit,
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
    pub fn unit() -> Self {
        Self::Unit
    }

    pub fn bool(b: bool) -> Self {
        Self::Bool(b)
    }

    pub fn int(i: i64) -> Self {
        Self::Int(i)
    }

    pub fn float(f: f64) -> Self {
        Self::Float(canonical_float_bits(f))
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
            Self::Unit => Val::Concrete(ConcreteVal::Unit),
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
            Val::Concrete(ConcreteVal::Unit) => Self::Unit,
            Val::Concrete(ConcreteVal::Bool(b)) => Self::Bool(*b),
            Val::Concrete(ConcreteVal::Int(i)) => Self::Int(*i),
            Val::Concrete(ConcreteVal::Float(f)) => Self::Float(canonical_float_bits(*f)),
            Val::Concrete(ConcreteVal::Str(s)) => Self::Str(s.clone()),
            Val::Concrete(ConcreteVal::Enum(s)) => Self::Enum(s.clone()),
            Val::Unknown => Self::Unknown,
        }
    }
}

impl fmt::Display for DataVal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unit => write!(f, "dot"),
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

/// Unified value term over literals, runtime variables, and symbolic parameters.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Expr {
    Lit(Val),
    Ref(String),
    Param(String),
    BinOp {
        op: Op,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
}

impl Expr {
    /// Construct a constant integer term.
    pub fn const_int(n: i64) -> Self {
        Self::Lit(Val::int(n))
    }

    /// Construct a variable reference term.
    pub fn var(name: impl Into<String>) -> Self {
        Self::Ref(name.into())
    }

    /// Construct a symbolic parameter reference term.
    pub fn param(name: impl Into<String>) -> Self {
        Self::Param(name.into())
    }

    /// Whether this expression contains any symbolic [`Expr::Param`] reference.
    pub fn has_params(&self) -> bool {
        match self {
            Self::Lit(_) | Self::Ref(_) => false,
            Self::Param(_) => true,
            Self::BinOp { lhs, rhs, .. } => lhs.has_params() || rhs.has_params(),
        }
    }

    /// Collect all symbolic parameter names referenced by this expression.
    pub fn collect_params(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Lit(_) | Self::Ref(_) => {}
            Self::Param(name) => {
                out.insert(name.clone());
            }
            Self::BinOp { lhs, rhs, .. } => {
                lhs.collect_params(out);
                rhs.collect_params(out);
            }
        }
    }

    /// Collect all runtime variable names referenced by this expression.
    pub fn collect_vars(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Lit(_) | Self::Param(_) => {}
            Self::Ref(name) => {
                out.insert(name.clone());
            }
            Self::BinOp { lhs, rhs, .. } => {
                lhs.collect_vars(out);
                rhs.collect_vars(out);
            }
        }
    }

    /// Substitute symbolic parameters from `params`, folding concrete integer
    /// arithmetic when both operands resolve cleanly without overflow/div-by-zero.
    pub fn substitute_params(&self, params: &BTreeMap<String, ConcreteVal>) -> Self {
        match self {
            Self::Lit(_) | Self::Ref(_) => self.clone(),
            Self::Param(name) => params
                .get(name)
                .map_or_else(|| self.clone(), |v| Self::Lit(Val::Concrete(v.clone()))),
            Self::BinOp { op, lhs, rhs } => {
                let l = lhs.substitute_params(params);
                let r = rhs.substitute_params(params);
                if let (
                    Self::Lit(Val::Concrete(ConcreteVal::Int(a))),
                    Self::Lit(Val::Concrete(ConcreteVal::Int(b))),
                ) = (&l, &r)
                {
                    let folded = match op {
                        Op::Add => a.checked_add(*b),
                        Op::Sub => a.checked_sub(*b),
                        Op::Mul => a.checked_mul(*b),
                        Op::Div if *b != 0 => a.checked_div(*b),
                        Op::Mod if *b != 0 => a.checked_rem(*b),
                        Op::Div | Op::Mod => None,
                    };
                    if let Some(res) = folded {
                        return Self::const_int(res);
                    }
                }
                Self::BinOp {
                    op: op.clone(),
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                }
            }
        }
    }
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

impl BoolExpr {
    /// Whether this guard references any symbolic [`Expr::Param`].
    pub fn has_params(&self) -> bool {
        match self {
            Self::True => false,
            Self::Cmp { lhs, rhs, .. } => lhs.has_params() || rhs.has_params(),
            Self::And(a, b) | Self::Or(a, b) => a.has_params() || b.has_params(),
            Self::Not(inner) => inner.has_params(),
        }
    }

    /// Collect all symbolic parameter names referenced by this guard.
    pub fn collect_params(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::True => {}
            Self::Cmp { lhs, rhs, .. } => {
                lhs.collect_params(out);
                rhs.collect_params(out);
            }
            Self::And(a, b) | Self::Or(a, b) => {
                a.collect_params(out);
                b.collect_params(out);
            }
            Self::Not(inner) => inner.collect_params(out),
        }
    }

    /// Collect all runtime variable names referenced by this guard.
    pub fn collect_vars(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::True => {}
            Self::Cmp { lhs, rhs, .. } => {
                lhs.collect_vars(out);
                rhs.collect_vars(out);
            }
            Self::And(a, b) | Self::Or(a, b) => {
                a.collect_vars(out);
                b.collect_vars(out);
            }
            Self::Not(inner) => inner.collect_vars(out),
        }
    }

    /// Substitute symbolic parameters across all embedded value expressions.
    pub fn substitute_params(&self, params: &BTreeMap<String, ConcreteVal>) -> Self {
        match self {
            Self::True => Self::True,
            Self::Cmp { op, lhs, rhs } => Self::Cmp {
                op: op.clone(),
                lhs: Box::new(lhs.substitute_params(params)),
                rhs: Box::new(rhs.substitute_params(params)),
            },
            Self::And(a, b) => Self::And(
                Box::new(a.substitute_params(params)),
                Box::new(b.substitute_params(params)),
            ),
            Self::Or(a, b) => Self::Or(
                Box::new(a.substitute_params(params)),
                Box::new(b.substitute_params(params)),
            ),
            Self::Not(inner) => Self::Not(Box::new(inner.substitute_params(params))),
        }
    }
}

/// Simultaneous variable update map.
pub type VarUpdate = BTreeMap<String, Expr>;

impl crate::net::VariableAccess<String> for BoolExpr {
    fn read_vars(&self) -> Vec<String> {
        let mut vars = BTreeSet::new();
        self.collect_vars(&mut vars);
        vars.into_iter().collect()
    }
}

impl crate::net::VariableAccess<String> for VarUpdate {
    fn read_vars(&self) -> Vec<String> {
        let mut vars = BTreeSet::new();
        for expr in self.values() {
            expr.collect_vars(&mut vars);
        }
        vars.into_iter().collect()
    }

    fn write_vars(&self) -> Vec<String> {
        self.keys().cloned().collect()
    }
}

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

impl crate::net::GuardVerdict for GuardResult {
    #[inline]
    fn is_satisfied(self) -> bool {
        self.is_not_false()
    }
}

/// Evaluation context passed to [`BoolExpr`] through [`GuardPredicate`](crate::net::GuardPredicate).
#[derive(Clone, Copy, Debug)]
pub struct EvalContext<'a> {
    pub vars: &'a BTreeMap<String, Val>,
    pub params: Option<&'a BTreeMap<String, Val>>,
}

impl<'a> EvalContext<'a> {
    /// Construct a context carrying only runtime variables.
    pub fn vars(vars: &'a BTreeMap<String, Val>) -> Self {
        Self { vars, params: None }
    }

    /// Construct a context carrying runtime variables and symbolic parameter bindings.
    pub fn with_params(vars: &'a BTreeMap<String, Val>, params: &'a BTreeMap<String, Val>) -> Self {
        Self {
            vars,
            params: Some(params),
        }
    }
}

impl crate::net::GuardPredicate<EvalContext<'_>> for BoolExpr {
    type Output = GuardResult;

    fn evaluate(&self, ctx: &EvalContext<'_>) -> GuardResult {
        match ctx.params {
            Some(params) => eval_guard_with_params(self, ctx.vars, params),
            None => eval_guard(self, ctx.vars),
        }
    }
}

impl crate::net::StateUpdater<BTreeMap<String, Val>> for VarUpdate {
    type Error = std::convert::Infallible;

    fn apply(&self, ctx: &mut BTreeMap<String, Val>) -> Result<(), Self::Error> {
        let updates: Vec<(String, Val)> = self
            .iter()
            .map(|(k, expr)| (k.clone(), eval_expr(expr, ctx)))
            .collect();
        for (k, v) in updates {
            ctx.insert(k, v);
        }
        Ok(())
    }
}

/// Evaluate a value expression against a variable store and parameter valuation.
pub fn eval_expr_with_params(
    expr: &Expr,
    vars: &BTreeMap<String, Val>,
    params: &BTreeMap<String, Val>,
) -> Val {
    match expr {
        Expr::Lit(v) => v.clone(),
        Expr::Ref(name) => vars.get(name).cloned().unwrap_or(Val::Unknown),
        Expr::Param(name) => params.get(name).cloned().unwrap_or(Val::Unknown),
        Expr::BinOp { op, lhs, rhs } => {
            let l = eval_expr_with_params(lhs, vars, params);
            let r = eval_expr_with_params(rhs, vars, params);
            eval_binop(op, &l, &r)
        }
    }
}

/// Evaluate a value expression against the variable store (unbound parameters yield `Unknown`).
pub fn eval_expr(expr: &Expr, vars: &BTreeMap<String, Val>) -> Val {
    let empty = BTreeMap::new();
    eval_expr_with_params(expr, vars, &empty)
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
            if !result.is_finite() {
                Val::Unknown
            } else {
                Val::float(if result == 0.0 { 0.0 } else { result })
            }
        }
        _ => Val::Unknown,
    }
}

/// Evaluate a boolean guard against a variable store and parameter valuation.
pub fn eval_guard_with_params(
    guard: &BoolExpr,
    vars: &BTreeMap<String, Val>,
    params: &BTreeMap<String, Val>,
) -> GuardResult {
    match guard {
        BoolExpr::True => GuardResult::True,
        BoolExpr::Cmp { op, lhs, rhs } => {
            let l = eval_expr_with_params(lhs, vars, params);
            let r = eval_expr_with_params(rhs, vars, params);
            eval_cmp(op, &l, &r)
        }
        BoolExpr::And(a, b) => {
            let ra = eval_guard_with_params(a, vars, params);
            if ra == GuardResult::False {
                return GuardResult::False;
            }
            let rb = eval_guard_with_params(b, vars, params);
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
            let ra = eval_guard_with_params(a, vars, params);
            if ra == GuardResult::True {
                return GuardResult::True;
            }
            let rb = eval_guard_with_params(b, vars, params);
            if rb == GuardResult::True {
                return GuardResult::True;
            }
            if ra == GuardResult::False && rb == GuardResult::False {
                GuardResult::False
            } else {
                GuardResult::Unknown
            }
        }
        BoolExpr::Not(inner) => match eval_guard_with_params(inner, vars, params) {
            GuardResult::True => GuardResult::False,
            GuardResult::False => GuardResult::True,
            GuardResult::Unknown => GuardResult::Unknown,
        },
    }
}

/// Evaluate a boolean guard against the variable store (unbound parameters yield `Unknown`).
pub fn eval_guard(guard: &BoolExpr, vars: &BTreeMap<String, Val>) -> GuardResult {
    let empty = BTreeMap::new();
    eval_guard_with_params(guard, vars, &empty)
}

fn eval_cmp(op: &CmpOp, lhs: &Val, rhs: &Val) -> GuardResult {
    match (lhs, rhs) {
        (Val::Concrete(l), Val::Concrete(r)) => eval_concrete_cmp(op, l, r),
        _ => GuardResult::Unknown,
    }
}

fn eval_concrete_cmp(op: &CmpOp, lhs: &ConcreteVal, rhs: &ConcreteVal) -> GuardResult {
    let from_bool = |b: bool| if b { GuardResult::True } else { GuardResult::False };
    match (lhs, rhs) {
        (ConcreteVal::Int(a), ConcreteVal::Int(b)) => from_bool(match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b,
            CmpOp::Gt => a > b,
            CmpOp::Ge => a >= b,
        }),
        (ConcreteVal::Float(a), ConcreteVal::Float(b)) => {
            if !a.is_finite() || !b.is_finite() {
                return GuardResult::Unknown;
            }
            from_bool(match op {
                CmpOp::Eq => a == b,
                CmpOp::Ne => a != b,
                CmpOp::Lt => a < b,
                CmpOp::Le => a <= b,
                CmpOp::Gt => a > b,
                CmpOp::Ge => a >= b,
            })
        }
        (ConcreteVal::Unit, ConcreteVal::Unit) => match op {
            CmpOp::Eq => GuardResult::True,
            CmpOp::Ne => GuardResult::False,
            _ => GuardResult::Unknown,
        },
        (ConcreteVal::Bool(a), ConcreteVal::Bool(b)) => match op {
            CmpOp::Eq => from_bool(a == b),
            CmpOp::Ne => from_bool(a != b),
            _ => GuardResult::Unknown,
        },
        (ConcreteVal::Str(a), ConcreteVal::Str(b)) => match op {
            CmpOp::Eq => from_bool(a == b),
            CmpOp::Ne => from_bool(a != b),
            _ => GuardResult::Unknown,
        },
        (ConcreteVal::Enum(a), ConcreteVal::Enum(b)) => match op {
            CmpOp::Eq => from_bool(a == b),
            CmpOp::Ne => from_bool(a != b),
            _ => GuardResult::Unknown,
        },
        _ => GuardResult::Unknown,
    }
}
