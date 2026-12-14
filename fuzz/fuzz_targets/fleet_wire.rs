#![no_main]
//! Bytes from the broker, before anything is trusted: decoding a question or an answer never
//! panics, and what decodes round-trips.
use church_actor::Codec;
use cleansys_fleet::protocol::{Answer, Json, Question};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let q = Json::<Question>::new();
    if let Ok(v) = q.decode(data) {
        assert_eq!(q.decode(&q.encode(&v)).ok(), Some(v));
    }
    let a = Json::<Answer>::new();
    if let Ok(v) = a.decode(data) {
        assert_eq!(a.decode(&a.encode(&v)).ok(), Some(v));
    }
});
