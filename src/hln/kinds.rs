//! Node/arc kind payloads for High-Level Colored Petri Nets ([`HlnNet`]).
//!
//! Places strictly reuse [`PlaceClass`] (`Control(BasicBlock | FunctionStart |
//! FunctionEnd)` vs `Resource(HlnResource)`), with zero dedicated wait/reacquire
//! place variants and zero `Condvar` resource places.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::cvn::expr::{BoolExpr, Val, VarUpdate};
use crate::net::{
    ArcDir, ControlSub, Labeled, Net, NetBuilder, PlaceCapacity, PlaceClass, PlaceId,
    TransitionId, TransitionRole,
};

use super::token::{ControlToken, HlnState, HlnVal, RwState};

/// Resource kinds carried on `PlaceClass::Resource(HlnResource)`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum HlnResource {
    Mutex {
        id: usize,
        name: String,
    },
    RwLock {
        id: usize,
        name: String,
        max_readers: Option<usize>,
    },
    Semaphore {
        id: usize,
        name: String,
        permits: i64,
    },
    Channel {
        id: usize,
        name: String,
        capacity: usize,
    },
    Var {
        id: usize,
        name: String,
    },
    Atomic {
        id: usize,
        name: String,
    },
}

impl HlnResource {
    pub fn id(&self) -> usize {
        match self {
            Self::Mutex { id, .. }
            | Self::RwLock { id, .. }
            | Self::Semaphore { id, .. }
            | Self::Channel { id, .. }
            | Self::Var { id, .. }
            | Self::Atomic { id, .. } => *id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Mutex { name, .. }
            | Self::RwLock { name, .. }
            | Self::Semaphore { name, .. }
            | Self::Channel { name, .. }
            | Self::Var { name, .. }
            | Self::Atomic { name, .. } => name,
        }
    }
}

/// Strictly binary place classification shared with P/T and CVN nets.
pub type HlnPlaceKind = PlaceClass<HlnResource>;

impl PlaceCapacity for HlnPlaceKind {
    fn capacity(&self) -> Option<usize> {
        match self {
            Self::Control(_) => None,
            Self::Resource(HlnResource::Mutex { .. }) => Some(1),
            Self::Resource(HlnResource::RwLock { max_readers, .. }) => *max_readers,
            Self::Resource(HlnResource::Semaphore { .. }) => None,
            Self::Resource(HlnResource::Channel { capacity, .. }) => Some(*capacity),
            Self::Resource(HlnResource::Var { .. } | HlnResource::Atomic { .. }) => Some(1),
        }
    }
}

/// Semantic operation classification for transitions in [`HlnNet`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum HlnTransitionKind {
    Sequential,
    Goto,
    FunctionEnter,
    FunctionExit,
    Return,
    BranchTrue,
    BranchFalse,
    Switch { label: String },
    Lock,
    LockContend,
    Unlock,
    ReadLock,
    ReadLockContend,
    WriteLock,
    WriteLockContend,
    ReadUnlock,
    Acquire,
    AcquireContend,
    Release,
    Send,
    SendContend,
    Recv,
    RecvContend,
    VarRead,
    VarWrite,
    AtomicLoad,
    AtomicStore,
    AtomicCas,
    Spawn,
    Join,
    Scope,
    Call,
    CondvarWaitEnter,
    CondvarNotify,
    CondvarNotifyLost,
    CondvarNotifyAll,
    CondvarReacquire,
    SeqHole,
    ReqStep,
    Other(String),
}

/// Metadata attached to an [`HlnNet`] transition.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HlnTransition {
    pub kind: HlnTransitionKind,
    pub scope: Option<String>,
    pub func_id: Option<usize>,
    pub sid_idx: Option<usize>,
    pub sid: Option<String>,
    pub resource_id: Option<usize>,
    pub resource_name: Option<String>,
    /// Shared variable written by this transition (for true-concurrency data-race detection).
    pub writes_vars: Vec<usize>,
    /// Shared variable read by this transition (for true-concurrency data-race detection).
    pub reads_vars: Vec<usize>,
    /// Milestone tag anchored to a requirement net `N_req`.
    pub milestone: Option<String>,
    /// Disjunctive family tag for dead-transition folding.
    pub family: Option<String>,
    /// True if transition waits on a condvar at `resource_id`.
    pub condvar_id: Option<usize>,
}

impl HlnTransition {
    pub fn new(kind: HlnTransitionKind) -> Self {
        Self {
            kind,
            scope: None,
            func_id: None,
            sid_idx: None,
            sid: None,
            resource_id: None,
            resource_name: None,
            writes_vars: Vec::new(),
            reads_vars: Vec::new(),
            milestone: None,
            family: None,
            condvar_id: None,
        }
    }

    pub fn is_contend_transition(&self) -> bool {
        matches!(
            self.kind,
            HlnTransitionKind::LockContend
                | HlnTransitionKind::ReadLockContend
                | HlnTransitionKind::WriteLockContend
                | HlnTransitionKind::AcquireContend
                | HlnTransitionKind::SendContend
                | HlnTransitionKind::RecvContend
        )
    }
}

impl Labeled for HlnTransition {
    type Label = HlnTransitionKind;

    fn label(&self) -> &HlnTransitionKind {
        &self.kind
    }
}

impl TransitionRole for HlnTransition {
    fn is_acquire(&self) -> bool {
        matches!(
            self.kind,
            HlnTransitionKind::Lock
                | HlnTransitionKind::ReadLock
                | HlnTransitionKind::WriteLock
                | HlnTransitionKind::Acquire
                | HlnTransitionKind::Recv
                | HlnTransitionKind::CondvarReacquire
        )
    }

    fn is_release(&self) -> bool {
        matches!(
            self.kind,
            HlnTransitionKind::Unlock
                | HlnTransitionKind::ReadUnlock
                | HlnTransitionKind::Release
                | HlnTransitionKind::Send
                | HlnTransitionKind::CondvarWaitEnter
        )
    }

    fn is_thread_spawn(&self) -> bool {
        matches!(
            self.kind,
            HlnTransitionKind::Spawn | HlnTransitionKind::Scope
        )
    }

    fn is_thread_join(&self) -> bool {
        matches!(self.kind, HlnTransitionKind::Join)
    }

    fn is_atomic(&self) -> bool {
        matches!(
            self.kind,
            HlnTransitionKind::AtomicLoad
                | HlnTransitionKind::AtomicStore
                | HlnTransitionKind::AtomicCas
        )
    }

    fn is_unsafe_access(&self) -> bool {
        false
    }

    fn is_blocking_wait(&self) -> bool {
        matches!(
            self.kind,
            HlnTransitionKind::CondvarNotify
                | HlnTransitionKind::CondvarNotifyAll
                | HlnTransitionKind::Recv
                | HlnTransitionKind::Join
        )
    }
}

/// Guard/update payload carried by HLN arcs (used by standalone UniPN HLN models).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HlnArcKind {
    #[default]
    Plain,
    Guard(BoolExpr),
    Update(VarUpdate),
    /// Binds variable writes by variable name to `HlnVal::Unknown`.
    Havoc(Vec<String>),
}

/// The unified High-Level Colored Petri Net.
pub type HlnNet = Net<HlnPlaceKind, HlnTransition, HlnArcKind>;

/// Initial builder accumulator for standalone `HlnNet` models.
#[derive(Clone, Debug, Default)]
pub struct HlnBuilderExtra {
    pub var_names: BTreeMap<String, usize>,
    pub init_vars: BTreeMap<usize, HlnVal>,
    pub domains: BTreeMap<String, (i64, i64)>,
    pub init_tokens: BTreeMap<PlaceId, Vec<ControlToken>>,
    pub mutex_places: BTreeMap<usize, PlaceId>,
    pub rwlock_places: BTreeMap<usize, PlaceId>,
    pub semaphores: BTreeMap<usize, i64>,
    pub channel_places: BTreeMap<usize, PlaceId>,
}

/// Builder producing `(HlnNet, HlnState)`.
pub type HlnBuilder = NetBuilder<HlnPlaceKind, HlnTransition, HlnArcKind, HlnBuilderExtra>;

impl HlnBuilder {
    pub fn add_mutex(&mut self, id: usize, name: impl Into<String>) -> PlaceId {
        let n = name.into();
        let pid = self.add_marked_place(
            n.clone(),
            PlaceClass::Resource(HlnResource::Mutex { id, name: n }),
            1,
        );
        self.extra_mut().mutex_places.insert(id, pid);
        pid
    }

    pub fn add_rwlock(
        &mut self,
        id: usize,
        name: impl Into<String>,
        max_readers: Option<usize>,
    ) -> PlaceId {
        let n = name.into();
        let init = max_readers.unwrap_or(1);
        let pid = self.add_marked_place(
            n.clone(),
            PlaceClass::Resource(HlnResource::RwLock {
                id,
                name: n,
                max_readers,
            }),
            init,
        );
        self.extra_mut().rwlock_places.insert(id, pid);
        pid
    }

    pub fn add_semaphore(&mut self, id: usize, name: impl Into<String>, permits: i64) -> PlaceId {
        let n = name.into();
        let pid = self.add_marked_place(
            n.clone(),
            PlaceClass::Resource(HlnResource::Semaphore {
                id,
                name: n,
                permits,
            }),
            permits.max(0) as usize,
        );
        self.extra_mut().semaphores.insert(id, permits);
        pid
    }

    pub fn add_channel(&mut self, id: usize, name: impl Into<String>, capacity: usize) -> PlaceId {
        let n = name.into();
        let pid = self.add_place(
            n.clone(),
            PlaceClass::Resource(HlnResource::Channel {
                id,
                name: n,
                capacity,
            }),
        );
        self.extra_mut().channel_places.insert(id, pid);
        pid
    }

    pub fn add_var(&mut self, id: usize, name: impl Into<String>, init: HlnVal) -> PlaceId {
        let n = name.into();
        self.extra_mut().var_names.insert(n.clone(), id);
        self.extra_mut().init_vars.insert(id, init);
        self.add_marked_place(
            n.clone(),
            PlaceClass::Resource(HlnResource::Var { id, name: n }),
            1,
        )
    }

    pub fn add_atomic(&mut self, id: usize, name: impl Into<String>, init: HlnVal) -> PlaceId {
        let n = name.into();
        self.extra_mut().var_names.insert(n.clone(), id);
        self.extra_mut().init_vars.insert(id, init);
        self.add_marked_place(
            n.clone(),
            PlaceClass::Resource(HlnResource::Atomic { id, name: n }),
            1,
        )
    }

    pub fn add_control_place(&mut self, name: impl Into<String>, sub: ControlSub) -> PlaceId {
        self.add_place(name, PlaceClass::Control(sub))
    }

    pub fn spawn_initial_token(&mut self, place: PlaceId, token: ControlToken) {
        self.extra_mut()
            .init_tokens
            .entry(place)
            .or_default()
            .push(token);
        let cnt = self.extra().init_tokens[&place].len();
        self.set_initial_tokens(place, cnt);
    }

    pub fn add_guard_arc(&mut self, place: PlaceId, transition: TransitionId, guard: BoolExpr) {
        let kind = if guard == BoolExpr::True {
            HlnArcKind::Plain
        } else {
            HlnArcKind::Guard(guard)
        };
        self.add_arc(place, transition, ArcDir::Input, 1, kind);
    }

    pub fn add_update_arc(
        &mut self,
        transition: TransitionId,
        place: PlaceId,
        update: Option<VarUpdate>,
    ) {
        let kind = update.map_or(HlnArcKind::Plain, HlnArcKind::Update);
        self.add_arc(place, transition, ArcDir::Output, 1, kind);
    }

    pub fn add_broadcast_wait(&mut self, from: PlaceId, transition: TransitionId, to: PlaceId) {
        self.add_arc(from, transition, ArcDir::Broadcast { to }, 1, HlnArcKind::Plain);
    }

    pub fn set_variable_domain(&mut self, name: impl Into<String>, lo: i64, hi: i64) {
        self.extra_mut().domains.insert(name.into(), (lo, hi));
    }

    pub fn cvn_vars_to_hln(vars: BTreeMap<String, Val>, var_ids: &BTreeMap<String, usize>) -> BTreeMap<usize, HlnVal> {
        let mut out = BTreeMap::new();
        for (k, v) in vars {
            if let Some(&id) = var_ids.get(&k) {
                out.insert(id, HlnVal::from_cvn_val(&v));
            }
        }
        out
    }

    pub fn build(self) -> (HlnNet, HlnState) {
        let (net, marking, extra) = self.into_parts();
        let mut state = HlnState {
            marking,
            vars: extra.init_vars,
            semaphores: extra.semaphores,
            ..HlnState::default()
        };
        for &id in extra.mutex_places.keys() {
            state.mutexes.insert(id, None);
        }
        for &id in extra.rwlock_places.keys() {
            state.rwlocks.insert(id, RwState::Free);
        }
        for &id in extra.channel_places.keys() {
            state.channels.insert(id, Default::default());
        }
        let mut max_tid = 0u32;
        let mut max_fid = 0u32;
        for (pid, toks) in extra.init_tokens {
            for tok in toks {
                max_tid = max_tid.max(tok.tid + 1);
                for f in &tok.stack {
                    max_fid = max_fid.max(f.frame_id + 1);
                }
                state.put_control_token(pid, tok);
            }
        }
        state.alloc.next_thread = max_tid;
        state.alloc.next_frame = max_fid;
        let _ = BTreeSet::<usize>::new();
        (net, state)
    }
}
