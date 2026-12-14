#![no_main]
//! The trusted-machines file is edited by hand: whatever is in it, parsing never panics, and a
//! file that was written reads back the same.
use cleansys_fleet::identity::{Peers, hex};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    if let Ok(peers) = Peers::parse(text) {
        let dir = std::env::temp_dir().join(format!("cs-fuzz-peers-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("peers.txt");
        if peers.save(&path).is_ok() {
            let back = Peers::load(&path).expect("what was written reads back");
            assert_eq!(back.len(), peers.len());
            for ((a, x), (b, y)) in peers.iter().zip(back.iter()) {
                assert_eq!((a, hex(&x.to_bytes())), (b, hex(&y.to_bytes())));
            }
        }
    }
});
