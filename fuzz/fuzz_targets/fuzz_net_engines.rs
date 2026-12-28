#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use unipn::analysis::invariants::{FarkasLimits, p_semiflows, t_semiflows};
use unipn::analysis::tpn::{TpnSemantics, state_class_graph};
use unipn::{
    AnalysisConfig, ArcDir, BoundedCapacity, CapacityPolicy, ExternalCodec, Interval, JsonCodec,
    TimingSpec, TokenInit, UniversalArcExt, UniversalBuilder, UniversalPlaceExt,
    UniversalTransitionExt,
};

#[derive(Arbitrary, Debug)]
struct FuzzArc {
    place: u8,
    transition: u8,
    dir: u8,
    bcast_to: u8,
    weight: u8,
}

#[derive(Arbitrary, Debug)]
struct FuzzNet {
    n_places: u8,
    n_transitions: u8,
    tokens: Vec<u8>,
    caps: Vec<Option<u8>>,
    priorities: Vec<i8>,
    arcs: Vec<FuzzArc>,
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(spec) = FuzzNet::arbitrary(&mut u) else {
        return;
    };
    let np = (spec.n_places as usize % 6) + 1;
    let nt = (spec.n_transitions as usize % 5) + 1;

    let mut b = UniversalBuilder::new();
    let mut places = Vec::with_capacity(np);
    for i in 0..np {
        let tok = spec.tokens.get(i).copied().unwrap_or(0) as usize % 4;
        let cap = spec
            .caps
            .get(i)
            .copied()
            .flatten()
            .map(|c| (c as usize % 4) + 1);
        let policy = if i % 2 == 0 {
            CapacityPolicy::Reject
        } else {
            CapacityPolicy::Clamp
        };
        places.push(b.add_place_with(
            format!("p{i}"),
            format!("P{i}"),
            BoundedCapacity::new(cap, policy),
            UniversalPlaceExt::default(),
            TokenInit::Count(tok),
        ));
    }
    let mut trs = Vec::with_capacity(nt);
    for i in 0..nt {
        let prio = spec.priorities.get(i).copied().unwrap_or(0) as i32;
        trs.push(b.add_transition_with(
            format!("t{i}"),
            format!("T{i}"),
            prio,
            Some(TimingSpec::interval(Interval::closed(0, (i as u64) + 1))),
            None,
            None,
            UniversalTransitionExt::default(),
        ));
    }
    let mut seen_bcast = std::collections::BTreeSet::new();
    for arc in spec.arcs.iter().take(12) {
        let p = places[(arc.place as usize) % np];
        let t = trs[(arc.transition as usize) % nt];
        let dir = match arc.dir % 6 {
            0 => ArcDir::Input,
            1 => ArcDir::Output,
            2 => ArcDir::Read,
            3 => ArcDir::Inhibitor,
            4 => ArcDir::Reset,
            _ => {
                if !seen_bcast.insert((t, p)) {
                    continue;
                }
                ArcDir::Broadcast {
                    to: places[(arc.bcast_to as usize) % np],
                }
            }
        };
        let weight = if matches!(dir, ArcDir::Reset | ArcDir::Broadcast { .. }) {
            1
        } else {
            (arc.weight as usize % 3) + 1
        };
        b.add_arc_with(
            p,
            t,
            dir,
            weight,
            None,
            None,
            UniversalArcExt::default(),
        );
    }

    let model = b.build_model();
    assert!(model.validate().is_ok());

    let _ = model.explore_lpn(&AnalysisConfig {
        max_states: 256,
        ..AnalysisConfig::default()
    });
    let _ = model.explore_higher_order(
        &AnalysisConfig {
            max_states: 128,
            ..AnalysisConfig::default()
        },
        unipn::HigherOrderConfig::default(),
    );
    let _ = model.explore_timed_higher_order(
        &AnalysisConfig {
            max_states: 64,
            ..AnalysisConfig::default()
        },
        unipn::HigherOrderConfig::default(),
        unipn::analysis::tpn::NewlyEnabled::Atomic,
    );
    let _ = model.instantiate(&std::collections::BTreeMap::new());
    let limits = FarkasLimits { max_rows: 1024 };
    let _ = p_semiflows(&model.net, limits);
    let _ = t_semiflows(&model.net, limits);

    let (timed, _deg) = model.to_timed_skeleton();
    if let Some(m0) = timed.initial_count_marking() {
        let _ = state_class_graph(
            &timed.net,
            m0,
            TpnSemantics::default(),
            &AnalysisConfig {
                max_states: 128,
                ..AnalysisConfig::default()
            },
        );
    }

    if let Ok((json, _, _)) = JsonCodec.export(&model) {
        let (round, _, _) = JsonCodec.import(&json).expect("exported model must re-import");
        assert_eq!(round, model);
    }
});
