//! Multi-profile lossless JSON interchange (`unipn-model/2`) and external codecs.
//!
//! Demonstrates:
//! - Combining `Labeled`, `ExtendedArcs`, `Time`, `Color`, `Data`, and `Parametric`
//!   in one `UniversalModel`
//! - Lossless round-tripping via `JsonCodec` (`unipn-model/2`)
//! - Wrapping analysis payloads in `UnipnReportEnvelope` (`unipn-report/1`)
//! - Exporting to all 6 external tool codecs and printing each `DegradationReport`
//!
//! Run with: `cargo run --features json --example interchange_json_and_codecs`.

use unipn::{
    BuiltinLpnBackend, ColorSort, ControlSub, DataStoreSpec, DataVal, Expr, ExternalCodec,
    Interval, JsonCodec, LolaCodec, OrisCodec, ParamInterval, ParamSpec, PlaceRoleTag, PnBackend,
    PnmlCodec, QuerySpec, RomeoCodec, SymEndpoint, TapaalCodec, TinaCodec, TimingSpec, TokenBag,
    UNIPN_MODEL_SCHEMA, UNIPN_REPORT_SCHEMA, UnipnReportEnvelope, UniversalBuilder,
    UniversalPlace,
};

fn main() {
    let mut b = UniversalBuilder::new();
    let p_count = b.add_marked_place(
        "p_count",
        UniversalPlace::labeled("Count").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        2,
    );
    let p_bag = b.add_bag_place(
        "p_bag",
        UniversalPlace::labeled("Bag").with_color_sort(ColorSort::Int {
            domain: Some((0, 10)),
        }),
        TokenBag::from_tokens([DataVal::int(3), DataVal::int(7)]),
    );
    let p_sym = b.add_symbolic_place(
        "p_sym",
        UniversalPlace::labeled("Sym").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        Expr::param("N"),
    );

    let t = b.add_timed_transition(
        "step",
        "step",
        TimingSpec::interval(Interval::closed(1, 5)).with_param_interval(ParamInterval {
            lower: SymEndpoint::Const(1),
            lower_open: false,
            upper: Some((SymEndpoint::Expr(Expr::param("hi")), false)),
        }),
    );
    b.add_input(p_count, t, 1);
    b.add_read(p_bag, t, 1);
    b.add_output(t, p_sym, 1);

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("mode".into(), DataVal::str("auto"));
    let mut params = ParamSpec::new();
    params.declare(
        "N",
        ColorSort::Int {
            domain: Some((1, 10)),
        },
        None,
    );
    params.declare(
        "hi",
        ColorSort::Int {
            domain: Some((1, 10)),
        },
        Some(DataVal::int(5)),
    );

    let model = b.build_model().with_data_store(store).with_param_spec(params);
    assert_eq!(model.validate(), Ok(()));

    // Lossless JSON envelope (`unipn-model/2`).
    let (json, _, exp_deg) = JsonCodec.export(&model).expect("JSON export");
    assert!(exp_deg.is_exact());
    assert!(json.contains(UNIPN_MODEL_SCHEMA));
    let (decoded, _, imp_deg) = JsonCodec.import(&json).expect("JSON import");
    assert!(imp_deg.is_exact());
    assert_eq!(decoded, model);

    // Versioned report envelope (`unipn-report/1`).
    let res = BuiltinLpnBackend::default().verify(&model, &QuerySpec::DeadlockFreedom);
    let envelope = UnipnReportEnvelope::new("backend-result", res);
    let report_json = serde_json::to_string_pretty(&envelope).expect("report JSON");
    assert!(report_json.contains(UNIPN_REPORT_SCHEMA));

    println!(
        "interchange_json_and_codecs: profile={:?}, json_bytes={}, model_schema={}, report_schema={}",
        model.profiles.flags(),
        json.len(),
        UNIPN_MODEL_SCHEMA,
        UNIPN_REPORT_SCHEMA
    );

    let codecs: [&dyn ExternalCodec; 6] = [
        &PnmlCodec,
        &TinaCodec,
        &LolaCodec,
        &RomeoCodec,
        &TapaalCodec,
        &OrisCodec,
    ];
    for codec in codecs {
        let (encoded, _, deg) = codec.export(&model).expect("external export");
        println!(
            "  codec={:<6} bytes={:<4} approx={:?} entries={}",
            codec.format_id(),
            encoded.len(),
            deg.overall_kind(),
            deg.entries.len()
        );
    }
}
