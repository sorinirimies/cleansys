#![no_main]
use cleansys_core::engine::schedule::{cron_with_block, parse_time, parse_weekday, strip_cron_block};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: (&str, &str, &str)| {
    let (a, b, c) = data;
    let _ = parse_time(a);
    let _ = parse_weekday(a);
    let _ = strip_cron_block(a, b);
    let _ = cron_with_block(a, b, c);
});
