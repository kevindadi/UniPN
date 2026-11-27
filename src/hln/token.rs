//! High-Level Colored Petri Net tokens, frames, resources, and runtime state.
//!
//! Static nets keep **strictly one subnet per function**. Per-thread identity,
//! call stacks, local variable frames, held-lock sets, and typed wait reasons
//! live inside [`ControlToken`] values residing in ordinary places.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::cvn::expr::{ConcreteVal, Val};
use crate::net::{Marking, PlaceId};

/// Lossless typed runtime value carried by HLN variables, channels, and locals.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum HlnVal {
    Bool(bool),
    Int(i64),
    Float(u64),
    Str(String),
    Enum(String),
    Struct(BTreeMap<String, HlnVal>),
    Array(Vec<HlnVal>),
    Unknown,
}

impl HlnVal {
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

    /// Project an `HlnVal` to a scalar `cvn::expr::Val` when evaluating CVN guards.
    pub fn to_cvn_val(&self) -> Val {
        match self {
            Self::Bool(b) => Val::Concrete(ConcreteVal::Bool(*b)),
            Self::Int(i) => Val::Concrete(ConcreteVal::Int(*i)),
            Self::Float(bits) => Val::Concrete(ConcreteVal::Float(f64::from_bits(*bits))),
            Self::Str(s) => Val::Concrete(ConcreteVal::Str(s.clone())),
            Self::Enum(s) => Val::Concrete(ConcreteVal::Enum(s.clone())),
            Self::Struct(_) | Self::Array(_) | Self::Unknown => Val::Unknown,
        }
    }

    pub fn from_cvn_val(v: &Val) -> Self {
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

impl fmt::Display for HlnVal {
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
            Self::Unknown => write!(f, "⊤"),
        }
    }
}

/// How a thread holds a lock resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum LockHoldMode {
    Exclusive,
    Shared,
}

/// Reason a [`ControlToken`] is parked in an ordinary control place.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum WaitTag {
    Mutex(usize),
    RwRead(usize),
    RwWrite(usize),
    Semaphore { resource: usize, count: i64 },
    ChannelSend { channel: usize, value: HlnVal },
    ChannelRecv(usize),
    Condvar { condvar: usize, lock: usize },
    Join(u32),
    Scope(u32),
}

/// Return destination on a caller's frame.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HlnRetAddr {
    pub return_place: PlaceId,
    pub pc_next: usize,
    pub dst_local: Option<usize>,
    pub dst_shared: Option<usize>,
}

/// One activation frame carried inside a thread's [`ControlToken`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HlnFrame {
    pub frame_id: u32,
    pub func: usize,
    pub pc: usize,
    pub locals: BTreeMap<usize, HlnVal>,
    pub handles: BTreeMap<String, u32>,
    pub ret: Option<HlnRetAddr>,
}

/// Colored token identifying one OS/async thread executing inside shared
/// function subnets without copying subnets per thread.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ControlToken {
    pub tid: u32,
    pub entry_func: usize,
    pub stack: Vec<HlnFrame>,
    pub handle_children: BTreeMap<u32, u32>,
    pub held_locks: BTreeMap<usize, LockHoldMode>,
    pub parent_scope: Option<u32>,
    pub wait_tag: Option<WaitTag>,
}

impl ControlToken {
    pub fn current_frame(&self) -> Option<&HlnFrame> {
        self.stack.last()
    }

    pub fn current_frame_mut(&mut self) -> Option<&mut HlnFrame> {
        self.stack.last_mut()
    }

    pub fn current_func(&self) -> usize {
        self.stack
            .last()
            .map_or(self.entry_func, |frame| frame.func)
    }

    pub fn current_pc(&self) -> Option<usize> {
        self.stack.last().map(|frame| frame.pc)
    }

    pub fn holds_lock(&self, res_id: usize) -> bool {
        self.held_locks.contains_key(&res_id)
    }

    pub fn holds_exclusive(&self, res_id: usize) -> bool {
        self.held_locks.get(&res_id) == Some(&LockHoldMode::Exclusive)
    }
}

/// State of an `RwLock` resource.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub enum RwState {
    #[default]
    Free,
    Reading(BTreeSet<u32>),
    Writing(u32),
}

/// Structured concurrency scope tracked across spawned member threads.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HlnScope {
    pub id: u32,
    pub owner: u32,
    pub owner_frame: u32,
    pub owner_func: usize,
    pub owner_sid: usize,
    pub remaining: BTreeSet<u32>,
}

/// Fresh ID counters (excluded from semantic state equality/hashing).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HlnAlloc {
    pub next_thread: u32,
    pub next_frame: u32,
    pub next_scope: u32,
    pub next_handle: u32,
}

impl PartialEq for HlnAlloc {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for HlnAlloc {}

impl std::hash::Hash for HlnAlloc {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        0u8.hash(state);
    }
}

/// Complete high-level colored net state.
///
/// `marking` stays synchronized with the token counts on every place so
/// `AsRef<Marking>` analyses (deadlock checks, P-semiflow invariants) read
/// directly without conversion overhead.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct HlnState {
    pub marking: Marking,
    pub control_tokens: BTreeMap<PlaceId, Vec<ControlToken>>,
    pub vars: BTreeMap<usize, HlnVal>,
    pub mutexes: BTreeMap<usize, Option<u32>>,
    pub rwlocks: BTreeMap<usize, RwState>,
    pub semaphores: BTreeMap<usize, i64>,
    pub channels: BTreeMap<usize, VecDeque<HlnVal>>,
    pub scopes: BTreeMap<u32, HlnScope>,
    pub finished: BTreeSet<u32>,
    pub completed_functions: BTreeMap<usize, usize>,
    pub completed_scopes: BTreeSet<(usize, usize)>,
    pub reached: BTreeSet<(usize, usize)>,
    pub alloc: HlnAlloc,
}

impl AsRef<Marking> for HlnState {
    fn as_ref(&self) -> &Marking {
        &self.marking
    }
}

impl HlnState {
    pub fn empty(num_places: usize) -> Self {
        Self {
            marking: Marking::new(vec![0; num_places]),
            ..Self::default()
        }
    }

    pub fn tokens_at(&self, pid: PlaceId) -> &[ControlToken] {
        self.control_tokens.get(&pid).map_or(&[], Vec::as_slice)
    }

    pub fn sync_control_count(&mut self, pid: PlaceId) {
        let len = self.control_tokens.get(&pid).map_or(0, Vec::len);
        self.marking.set(pid, len);
    }

    pub fn put_control_token(&mut self, pid: PlaceId, token: ControlToken) {
        self.control_tokens.entry(pid).or_default().push(token);
        self.sync_control_count(pid);
    }

    pub fn take_control_token(&mut self, pid: PlaceId, tid: u32) -> Option<ControlToken> {
        let list = self.control_tokens.get_mut(&pid)?;
        let pos = list.iter().position(|t| t.tid == tid)?;
        let tok = list.remove(pos);
        if list.is_empty() {
            self.control_tokens.remove(&pid);
        }
        self.sync_control_count(pid);
        Some(tok)
    }

    pub fn drain_control_tokens(&mut self, pid: PlaceId) -> Vec<ControlToken> {
        let drained = self.control_tokens.remove(&pid).unwrap_or_default();
        self.marking.set(pid, 0);
        drained
    }

    /// Find `(place, &ControlToken)` for a live thread anywhere in the net.
    pub fn find_thread(&self, tid: u32) -> Option<(PlaceId, &ControlToken)> {
        for (&pid, list) in &self.control_tokens {
            if let Some(tok) = list.iter().find(|t| t.tid == tid) {
                return Some((pid, tok));
            }
        }
        None
    }

    /// Iterator over all `(PlaceId, &ControlToken)` currently on the net.
    pub fn all_tokens(&self) -> impl Iterator<Item = (PlaceId, &ControlToken)> {
        self.control_tokens
            .iter()
            .flat_map(|(&pid, list)| list.iter().map(move |tok| (pid, tok)))
    }
}
