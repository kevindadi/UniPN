mod common;

use std::collections::BTreeSet;

use proptest::prelude::*;
use unipn::{
    AnalysisConfig, ExternalCodec, LolaCodec, Marking, OrisCodec, PnmlCodec, RomeoCodec,
    TapaalCodec, TinaCodec, explore,
};

use common::{arb_discrete_lpn_model, arb_full_universal_model};

fn arb_fuzzy_text() -> impl Strategy<Value = String> {
    prop_oneof![
        ".{0,96}",
        prop::collection::vec(
            prop_oneof![
                Just("<pnml>".to_string()),
                Just("</pnml>".to_string()),
                Just("<place id=\"p0\">".to_string()),
                Just("</place>".to_string()),
                Just("<transition id=\"t0\"/>".to_string()),
                Just("<!DOCTYPE x [<!ENTITY a 'b'>]>".to_string()),
                Just("<![CDATA[raw]]>".to_string()),
                Just("&amp;&#x41;&#99999999;".to_string()),
                Just("net demo\npl p0 (1)\ntr t0 [0,1] p0 -> p0\n".to_string()),
                Just("PLACE p0; MARKING p0: 1; TRANSITION t0 CONSUME p0: 1; PRODUCE p0: 1;".to_string()),
                Just("{\"schema\":\"unipn-model/1\",\"model\":{}}".to_string()),
                Just("<a>".repeat(40)),
                Just("</a>".repeat(40)),
            ],
            0..=8,
        )
        .prop_map(|parts| parts.join("")),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn codecs_never_panic_on_arbitrary_input(input in arb_fuzzy_text()) {
        let codecs: Vec<&dyn ExternalCodec> = vec![
            &PnmlCodec,
            &TinaCodec,
            &LolaCodec,
            &RomeoCodec,
            &TapaalCodec,
            &OrisCodec,
            #[cfg(feature = "json")]
            &unipn::JsonCodec,
        ];
        for codec in codecs {
            if let Ok((model, _id_map, _deg)) = codec.import(&input) {
                prop_assert!(
                    model.validate().is_ok(),
                    "codec '{}' imported an invalid model from {:?}",
                    codec.format_id(),
                    input
                );
            }
        }
    }

    #[cfg(feature = "json")]
    #[test]
    fn json_codec_lossless_roundtrip(model in arb_full_universal_model()) {
        let codec = unipn::JsonCodec;
        let (json, _em, export_deg) = codec.export(&model).expect("valid full model exports");
        prop_assert!(export_deg.is_exact());
        let (imported, _im, import_deg) = codec.import(&json).expect("exported JSON imports");
        prop_assert!(import_deg.is_exact());
        prop_assert_eq!(imported, model);
    }

    #[test]
    fn forgetful_functors_preserve_validity_and_overapprox_soundness(
        full in arb_full_universal_model(),
        disc in arb_discrete_lpn_model(),
    ) {
        prop_assert!(full.validate().is_ok());
        prop_assert!(full.forget_stochastic().0.validate().is_ok());
        prop_assert!(full.forget_timing().0.validate().is_ok());
        prop_assert!(full.forget_data().0.validate().is_ok());
        prop_assert!(full.forget_color().0.validate().is_ok());
        prop_assert!(full.forget_priorities().0.validate().is_ok());
        prop_assert!(full.forget_to_lpn().0.validate().is_ok());
        prop_assert!(full.to_timed_skeleton().0.validate().is_ok());

        // Dropping priorities is an OverApprox: every priority-reachable marking stays reachable.
        let cfg = AnalysisConfig {
            max_states: 512,
            ..AnalysisConfig::default()
        };
        let disc_init = disc.initial_count_marking().unwrap();
        let prio_g = explore(&disc.net.with_priority(), disc_init.clone(), &cfg);
        let (relaxed, _) = disc.forget_priorities();
        let relax_g = explore(&relaxed.net, relaxed.initial_count_marking().unwrap(), &cfg);
        if !prio_g.truncated && !relax_g.truncated {
            let relax_set: BTreeSet<Marking> = relax_g.states.iter().cloned().collect();
            for m in &prio_g.states {
                prop_assert!(relax_set.contains(m));
            }
        }

        // Exact codec round-trips must preserve counts and reachable state counts.
        let codecs: [&dyn ExternalCodec; 6] = [
            &PnmlCodec,
            &TinaCodec,
            &LolaCodec,
            &RomeoCodec,
            &TapaalCodec,
            &OrisCodec,
        ];
        let orig_g = explore(&disc.net, disc_init.clone(), &cfg);
        for codec in codecs {
            if let Ok((text, _, exp_deg)) = codec.export(&disc)
                && exp_deg.is_exact()
                && let Ok((imp, _, imp_deg)) = codec.import(&text)
                && imp_deg.is_exact()
            {
                prop_assert_eq!(imp.net.num_places(), disc.net.num_places());
                prop_assert_eq!(imp.net.num_transitions(), disc.net.num_transitions());
                if !orig_g.truncated {
                    let imp_g = explore(&imp.net, imp.initial_count_marking().unwrap(), &cfg);
                    if !imp_g.truncated {
                        prop_assert_eq!(imp_g.state_count(), orig_g.state_count());
                    }
                }
            }
        }
    }
}
