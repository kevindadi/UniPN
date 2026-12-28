#![no_main]

use libfuzzer_sys::fuzz_target;
use unipn::{
    ExternalCodec, JsonCodec, LolaCodec, OrisCodec, PnmlCodec, RomeoCodec, TapaalCodec, TinaCodec,
};

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    let codecs: [&dyn ExternalCodec; 7] = [
        &PnmlCodec,
        &TinaCodec,
        &LolaCodec,
        &RomeoCodec,
        &TapaalCodec,
        &OrisCodec,
        &JsonCodec,
    ];
    let codec = codecs[(selector as usize) % codecs.len()];
    if let Ok((model, _id_map, _deg)) = codec.import(&text) {
        assert!(
            model.validate().is_ok(),
            "codec '{}' imported an invalid model",
            codec.format_id()
        );
        if let Ok((json, _, exp_deg)) = JsonCodec.export(&model) {
            assert!(
                exp_deg.is_exact(),
                "JsonCodec export of model imported by '{}' must be exact",
                codec.format_id()
            );
            let (round, _, imp_deg) = JsonCodec
                .import(&json)
                .expect("exported JSON model must re-import");
            assert!(imp_deg.is_exact());
            assert_eq!(round, model);
        }
    }
});
