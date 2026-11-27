//! Canonical thread-ID symmetry reduction and state serialization for [`HlnState`].
//!
//! Assigns deterministic canonical IDs `T0..Tk`, `F0..Fm`, `S0..Sp`, `h0..hq`
//! independent of fresh runtime allocation numbers or symmetric worker
//! permutation order. Guarantees that equal keys imply identical observable
//! predicates and identical successor quotients.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::net::PlaceId;

use super::token::{ControlToken, HlnScope, HlnState, HlnVal, LockHoldMode, RwState, WaitTag};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FrameSig {
    func: usize,
    pc: usize,
    locals: Vec<(usize, HlnVal)>,
    handle_names: Vec<String>,
    ret: Option<(usize, usize, Option<usize>, Option<usize>)>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct WaitSig {
    tag_kind: u8,
    a: usize,
    b: usize,
    val: Option<HlnVal>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ThreadSig {
    places: Vec<usize>,
    finished: bool,
    entry_func: usize,
    stack: Vec<FrameSig>,
    held_locks: Vec<(usize, u8)>,
    has_parent_scope: bool,
    num_children: usize,
    wait: Option<WaitSig>,
}

fn frame_sig(f: &super::token::HlnFrame) -> FrameSig {
    FrameSig {
        func: f.func,
        pc: f.pc,
        locals: f.locals.iter().map(|(&k, v)| (k, v.clone())).collect(),
        handle_names: f.handles.keys().cloned().collect(),
        ret: f.ret.as_ref().map(|r| {
            (
                r.return_place.index(),
                r.pc_next,
                r.dst_local,
                r.dst_shared,
            )
        }),
    }
}

fn wait_sig(w: &WaitTag) -> WaitSig {
    match w {
        WaitTag::Mutex(r) => WaitSig { tag_kind: 1, a: *r, b: 0, val: None },
        WaitTag::RwRead(r) => WaitSig { tag_kind: 2, a: *r, b: 0, val: None },
        WaitTag::RwWrite(r) => WaitSig { tag_kind: 3, a: *r, b: 0, val: None },
        WaitTag::Semaphore { resource, count } => WaitSig {
            tag_kind: 4,
            a: *resource,
            b: (*count).max(0) as usize,
            val: None,
        },
        WaitTag::ChannelSend { channel, value } => WaitSig {
            tag_kind: 5,
            a: *channel,
            b: 0,
            val: Some(value.clone()),
        },
        WaitTag::ChannelRecv(c) => WaitSig { tag_kind: 6, a: *c, b: 0, val: None },
        WaitTag::Condvar { condvar, lock } => WaitSig {
            tag_kind: 7,
            a: *condvar,
            b: *lock,
            val: None,
        },
        WaitTag::Join(_) => WaitSig { tag_kind: 8, a: 0, b: 0, val: None },
        WaitTag::Scope(_) => WaitSig { tag_kind: 9, a: 0, b: 0, val: None },
    }
}

/// Produce a symmetry-canonicalized clone of `state` whose `tid`, `frame_id`,
/// `scope_id`, and `handle_id` values are renumbered deterministically `0..N`.
pub fn canonicalize_state(state: &HlnState) -> HlnState {
    // 1. Collect all referenced thread IDs.
    let mut thread_places: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut tok_by_tid: BTreeMap<u32, &ControlToken> = BTreeMap::new();
    for (&pid, list) in &state.control_tokens {
        for tok in list {
            thread_places.entry(tok.tid).or_default().push(pid.index());
            tok_by_tid.entry(tok.tid).or_insert(tok);
        }
    }
    let mut all_tids: BTreeSet<u32> = tok_by_tid.keys().copied().collect();
    all_tids.extend(state.finished.iter().copied());
    for owner_opt in state.mutexes.values() {
        if let Some(tid) = owner_opt {
            all_tids.insert(*tid);
        }
    }
    for rw in state.rwlocks.values() {
        match rw {
            RwState::Free => {}
            RwState::Reading(rs) => all_tids.extend(rs.iter().copied()),
            RwState::Writing(w) => {
                all_tids.insert(*w);
            }
        }
    }
    for sc in state.scopes.values() {
        all_tids.insert(sc.owner);
        all_tids.extend(sc.remaining.iter().copied());
    }

    // 2. Order threads deterministically by structural signature, tie-breaking on original tid rank.
    let mut ranked_tids: Vec<(ThreadSig, u32)> = all_tids
        .into_iter()
        .map(|tid| {
            let places = thread_places.get(&tid).cloned().unwrap_or_default();
            let sig = if let Some(tok) = tok_by_tid.get(&tid) {
                ThreadSig {
                    places,
                    finished: state.finished.contains(&tid),
                    entry_func: tok.entry_func,
                    stack: tok.stack.iter().map(frame_sig).collect(),
                    held_locks: tok
                        .held_locks
                        .iter()
                        .map(|(&r, m)| {
                            (
                                r,
                                match m {
                                    LockHoldMode::Exclusive => 1,
                                    LockHoldMode::Shared => 0,
                                },
                            )
                        })
                        .collect(),
                    has_parent_scope: tok.parent_scope.is_some(),
                    num_children: tok.handle_children.len(),
                    wait: tok.wait_tag.as_ref().map(wait_sig),
                }
            } else {
                ThreadSig {
                    places,
                    finished: state.finished.contains(&tid),
                    entry_func: usize::MAX,
                    stack: Vec::new(),
                    held_locks: Vec::new(),
                    has_parent_scope: false,
                    num_children: 0,
                    wait: None,
                }
            };
            (sig, tid)
        })
        .collect();
    ranked_tids.sort();

    let mut tmap: BTreeMap<u32, u32> = BTreeMap::new();
    for (i, (_, tid)) in ranked_tids.iter().enumerate() {
        tmap.insert(*tid, i as u32);
    }
    let mtid = |t: u32| -> u32 { tmap.get(&t).copied().unwrap_or(t) };

    // 3. Assign canonical frame IDs in canonical thread stack order.
    let mut fmap: BTreeMap<u32, u32> = BTreeMap::new();
    let mut next_f = 0u32;
    for (_, tid) in &ranked_tids {
        if let Some(tok) = tok_by_tid.get(tid) {
            for fr in &tok.stack {
                fmap.entry(fr.frame_id).or_insert_with(|| {
                    let id = next_f;
                    next_f += 1;
                    id
                });
            }
        }
    }
    for sc in state.scopes.values() {
        fmap.entry(sc.owner_frame).or_insert_with(|| {
            let id = next_f;
            next_f += 1;
            id
        });
    }
    let mfid = |f: u32| -> u32 { fmap.get(&f).copied().unwrap_or(f) };

    // 4. Canonical scope mapping ordered by canonical scope metadata.
    let mut ranked_scopes: Vec<_> = state
        .scopes
        .values()
        .map(|sc| {
            let mut rem: Vec<u32> = sc.remaining.iter().map(|&t| mtid(t)).collect();
            rem.sort();
            (
                (mtid(sc.owner), mfid(sc.owner_frame), sc.owner_func, sc.owner_sid, rem),
                sc.id,
            )
        })
        .collect();
    ranked_scopes.sort();
    let mut smap: BTreeMap<u32, u32> = BTreeMap::new();
    for (i, (_, old_id)) in ranked_scopes.iter().enumerate() {
        smap.insert(*old_id, i as u32);
    }
    let msid = |s: u32| -> u32 { smap.get(&s).copied().unwrap_or(s) };

    // 5. Canonical handle ID mapping ordered by canonical (tid, stack_pos, handle_name, child_tid).
    let mut ranked_handles: Vec<((u32, usize, String, u32), u32)> = Vec::new();
    for (_, tid) in &ranked_tids {
        let new_tid = mtid(*tid);
        if let Some(tok) = tok_by_tid.get(tid) {
            for (pos, fr) in tok.stack.iter().enumerate() {
                for (name, &hid) in &fr.handles {
                    let c = tok
                        .handle_children
                        .get(&hid)
                        .map(|&ct| mtid(ct))
                        .unwrap_or(u32::MAX);
                    ranked_handles.push(((new_tid, pos, name.clone(), c), hid));
                }
            }
            for (&hid, &ct) in &tok.handle_children {
                ranked_handles.push(((new_tid, usize::MAX, String::new(), mtid(ct)), hid));
            }
        }
    }
    ranked_handles.sort();
    let mut hmap: BTreeMap<u32, u32> = BTreeMap::new();
    let mut next_h = 0u32;
    for (_, old_h) in ranked_handles {
        hmap.entry(old_h).or_insert_with(|| {
            let id = next_h;
            next_h += 1;
            id
        });
    }
    let mhid = |h: u32| -> u32 { hmap.get(&h).copied().unwrap_or(h) };

    // 6. Rebuild canonical state.
    let mut out = HlnState::empty(state.marking.len());
    out.marking = state.marking.clone();
    out.vars = state.vars.clone();
    out.semaphores = state.semaphores.clone();
    out.channels = state.channels.clone();
    out.completed_functions = state.completed_functions.clone();
    out.completed_scopes = state.completed_scopes.clone();
    out.reached = state.reached.clone();

    for (&r, owner_opt) in &state.mutexes {
        out.mutexes.insert(r, owner_opt.map(mtid));
    }
    for (&r, rw) in &state.rwlocks {
        let mapped = match rw {
            RwState::Free => RwState::Free,
            RwState::Reading(rs) => RwState::Reading(rs.iter().map(|&t| mtid(t)).collect()),
            RwState::Writing(w) => RwState::Writing(mtid(*w)),
        };
        out.rwlocks.insert(r, mapped);
    }
    for &t in &state.finished {
        out.finished.insert(mtid(t));
    }
    for sc in state.scopes.values() {
        let new_id = msid(sc.id);
        out.scopes.insert(
            new_id,
            HlnScope {
                id: new_id,
                owner: mtid(sc.owner),
                owner_frame: mfid(sc.owner_frame),
                owner_func: sc.owner_func,
                owner_sid: sc.owner_sid,
                remaining: sc.remaining.iter().map(|&t| mtid(t)).collect(),
            },
        );
    }

    for (&pid, list) in &state.control_tokens {
        let mut new_list: Vec<ControlToken> = list
            .iter()
            .map(|tok| ControlToken {
                tid: mtid(tok.tid),
                entry_func: tok.entry_func,
                stack: tok
                    .stack
                    .iter()
                    .map(|fr| super::token::HlnFrame {
                        frame_id: mfid(fr.frame_id),
                        func: fr.func,
                        pc: fr.pc,
                        locals: fr.locals.clone(),
                        handles: fr
                            .handles
                            .iter()
                            .map(|(k, &h)| (k.clone(), mhid(h)))
                            .collect(),
                        ret: fr.ret.clone(),
                    })
                    .collect(),
                handle_children: tok
                    .handle_children
                    .iter()
                    .map(|(&h, &c)| (mhid(h), mtid(c)))
                    .collect(),
                held_locks: tok.held_locks.clone(),
                parent_scope: tok.parent_scope.map(msid),
                wait_tag: tok.wait_tag.as_ref().map(|w| match w {
                    WaitTag::Join(h) => WaitTag::Join(mhid(*h)),
                    WaitTag::Scope(s) => WaitTag::Scope(msid(*s)),
                    other => other.clone(),
                }),
            })
            .collect();
        new_list.sort_by_key(|t| t.tid);
        out.control_tokens.insert(pid, new_list);
    }

    out
}

fn encode_hln_val(v: &HlnVal, out: &mut String) {
    match v {
        HlnVal::Bool(b) => {
            out.push('B');
            out.push(if *b { '1' } else { '0' });
        }
        HlnVal::Int(i) => {
            let _ = write!(out, "I{i};");
        }
        HlnVal::Float(bits) => {
            let _ = write!(out, "F{bits};");
        }
        HlnVal::Str(s) => {
            let _ = write!(out, "T{}:{}", s.len(), s);
        }
        HlnVal::Enum(e) => {
            let _ = write!(out, "E{}:{}", e.len(), e);
        }
        HlnVal::Struct(fields) => {
            let _ = write!(out, "S{}[", fields.len());
            for (k, val) in fields {
                let _ = write!(out, "{}:{}=", k.len(), k);
                encode_hln_val(val, out);
                out.push(';');
            }
            out.push(']');
        }
        HlnVal::Array(items) => {
            let _ = write!(out, "A{}[", items.len());
            for val in items {
                encode_hln_val(val, out);
                out.push(';');
            }
            out.push(']');
        }
        HlnVal::Unknown => out.push('U'),
    }
}

/// Deterministic canonical string key for `state` under thread-symmetry reduction.
pub fn state_key(state: &HlnState) -> String {
    let c = canonicalize_state(state);
    let mut s = String::new();
    for (p, cnt) in c.marking.iter_nonzero() {
        let _ = write!(s, "m{}:{cnt};", p.index());
    }
    let _ = write!(s, "|V:");
    for (id, v) in &c.vars {
        let _ = write!(s, "{id}=");
        encode_hln_val(v, &mut s);
        s.push(';');
    }
    let _ = write!(s, "|M:");
    for (id, o) in &c.mutexes {
        let _ = write!(s, "{id}={:?};", o);
    }
    let _ = write!(s, "|RW:");
    for (id, rw) in &c.rwlocks {
        let _ = write!(s, "{id}={:?};", rw);
    }
    let _ = write!(s, "|S:");
    for (id, p) in &c.semaphores {
        let _ = write!(s, "{id}={p};");
    }
    let _ = write!(s, "|CH:");
    for (id, q) in &c.channels {
        let _ = write!(s, "{id}=[");
        for v in q {
            encode_hln_val(v, &mut s);
            s.push(',');
        }
        let _ = write!(s, "];");
    }
    let _ = write!(s, "|SC:");
    for (id, sc) in &c.scopes {
        let _ = write!(
            s,
            "{id}(o={},f={},rem={:?});",
            sc.owner, sc.owner_frame, sc.remaining
        );
    }
    let _ = write!(
        s,
        "|FIN:{:?}|CF:{:?}|CS:{:?}|R:{:?}|T:",
        c.finished, c.completed_functions, c.completed_scopes, c.reached
    );
    for (PlaceId(p), list) in &c.control_tokens {
        let _ = write!(s, "@{p}[");
        for tok in list {
            let _ = write!(s, "(t={},e={},st=[", tok.tid, tok.entry_func);
            for fr in &tok.stack {
                let _ = write!(s, "(f={},fn={},pc={},l=[", fr.frame_id, fr.func, fr.pc);
                for (slot, val) in &fr.locals {
                    let _ = write!(s, "{slot}=");
                    encode_hln_val(val, &mut s);
                    s.push(',');
                }
                let _ = write!(s, "],h={:?},ret={:?})", fr.handles, fr.ret);
            }
            let _ = write!(
                s,
                "],hc={:?},hl={:?},ps={:?},wt=",
                tok.handle_children, tok.held_locks, tok.parent_scope
            );
            match &tok.wait_tag {
                None => s.push('-'),
                Some(WaitTag::ChannelSend { channel, value }) => {
                    let _ = write!(s, "CS({channel},");
                    encode_hln_val(value, &mut s);
                    s.push(')');
                }
                Some(other) => {
                    let _ = write!(s, "{other:?}");
                }
            }
            s.push(')');
        }
        let _ = write!(s, "]");
    }
    s
}
