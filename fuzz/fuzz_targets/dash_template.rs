//! A manifest's `SegmentTemplate` string through the expansion that builds each segment URL.
#![no_main]

use libfuzzer_sys::fuzz_target;
use prism_engine::fuzzing::dash_template;

fuzz_target!(|input: (u64, u64, u64, &str, &str)| {
    let (number, time, bandwidth, rep_id, tpl) = input;
    dash_template(tpl, rep_id, number, time, bandwidth);
});
