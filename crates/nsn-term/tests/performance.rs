//! Release-only terminal throughput acceptance check.

use std::time::Instant;

use nsn_term::{OutputGenerator, TerminalModel};

#[test]
fn feed_100_mib_under_3_seconds_release() {
    let fixture_size = if cfg!(debug_assertions) {
        1024 * 1024
    } else {
        100 * 1024 * 1024
    };
    // Fixture generation and allocation are intentionally outside the timed region.
    let mut generator = OutputGenerator::new();
    let fixture = generator.chunk(fixture_size);
    let mut terminal = TerminalModel::new(160, 48, 1000);

    let started = Instant::now();
    terminal.feed(&fixture);
    let elapsed = started.elapsed();

    assert_eq!(terminal.bytes_fed(), fixture.len() as u64);
    println!("fed {} bytes in {:.3?}", fixture.len(), elapsed);
    #[cfg(not(debug_assertions))]
    assert!(
        elapsed.as_secs_f64() < 3.0,
        "100 MiB feed took {elapsed:.3?}"
    );
}
