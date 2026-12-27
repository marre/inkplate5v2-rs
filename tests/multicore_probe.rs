// SPDX-License-Identifier: Apache-2.0

#[path = "../examples/multicore/probe.rs"]
mod probe;

use probe::{
    BOUNDED_CHUNKS, BOUNDED_PAUSE_CYCLES, BOUNDED_ROWS_PER_CHUNK, CHUNK_WORDS, HALF_WORDS, Mapping,
    Mode, Operation, PACED_DURATION_MS, PACED_MAX_PHASES, PACED_WINDOW_MS, PASSES, PRO_WORDS,
    PROFILE_PAIRS, RENDER_CHUNKS, RENDER_ROWS_PER_CHUNK, SHARED_WORDS, SOAK_WINDOW_MS,
    SOAK_WINDOWS, Stats, checksum, command, progress_ok, sweep, verify, word,
};

#[test]
fn commands_are_explicit_and_never_accept_powered_operations() {
    assert_eq!(
        command(b"ARM STRESS NORMAL"),
        Some((Mode::Stress, Operation::Normal, Mapping::Evenodd))
    );
    assert_eq!(
        command(b"ARM IDLE INVERT"),
        Some((Mode::Idle, Operation::Invert, Mapping::Evenodd))
    );
    assert_eq!(
        command(b"ARM SINGLE MEMORY"),
        Some((Mode::Single, Operation::Memory, Mapping::Normal))
    );
    assert_eq!(
        command(b"ARM SINGLE FIXTURE"),
        Some((Mode::Single, Operation::Fixture, Mapping::Normal))
    );
    for invalid in [
        b"ARM STRESS REFRESH".as_slice(),
        b"STRESS NORMAL",
        b"ARM IDLE NORMAL EXTRA",
        b"ARM SINGLE",
        b"ARM STRESS PROFILED",
    ] {
        assert_eq!(command(invalid), None);
    }
}

#[test]
fn pattern_detects_address_aliases_and_epoch_changes() {
    let mut values = std::collections::HashSet::new();
    for index in 0..2 * HALF_WORDS {
        assert!(values.insert(word(index, 0)));
        assert_ne!(word(index, 0), word(index, 1));
    }
    assert_eq!(PASSES, 8);
}

#[test]
fn sweeps_detect_corruption_and_count_partial_chunks() {
    let offset = HALF_WORDS;
    let mut data: Vec<_> = (0..CHUNK_WORDS + 1).map(|i| word(offset + i, 0)).collect();
    let mut stats = Stats::default();
    let mut now = u32::MAX - 10;
    let mut clock = || {
        now = now.wrapping_add(60_000);
        now
    };
    sweep(&mut data, offset, 0, &mut stats, &mut clock).unwrap();
    assert_eq!(stats.chunks, 2);
    assert_eq!(stats.max_cycles, 60_000);
    assert_eq!(stats.histogram, [0, 2, 0, 0, 0, 0]);
    assert_eq!(data[CHUNK_WORDS], word(offset + CHUNK_WORDS, 1));
    data[CHUNK_WORDS] ^= 1;
    assert_eq!(
        sweep(&mut data, offset, 1, &mut stats, &mut clock),
        Err(offset + CHUNK_WORDS)
    );
}

#[test]
fn histogram_inclusive_boundaries() {
    let mut stats = Stats::default();
    for cycles in [
        24_000, 24_001, 60_000, 60_001, 120_000, 120_001, 240_000, 240_001, 480_000, 480_001,
    ] {
        stats.record(cycles);
    }
    assert_eq!(stats.histogram, [1, 2, 2, 2, 2, 1]);
    assert_eq!(stats.max_cycles, 480_001);
}

#[test]
fn workload_and_soak_commands_and_progress_contract() {
    for (line, mode) in [
        (b"ARM RENDER SOAK".as_slice(), Mode::Render),
        (b"ARM CPU SOAK", Mode::Cpu),
        (b"ARM IRQ SOAK", Mode::Irq),
        (b"ARM STRESS SOAK", Mode::Stress),
        (b"ARM SINGLE SOAK", Mode::Single),
        (b"ARM IDLE SOAK", Mode::Idle),
    ] {
        let mapping = if mode == Mode::Single {
            Mapping::Normal
        } else {
            Mapping::Evenodd
        };
        assert_eq!(command(line), Some((mode, Operation::Soak, mapping)));
        assert!(progress_ok(mode, u32::MAX, 0));
        assert_eq!(progress_ok(mode, 7, 7), !mode.active());
    }
    assert_eq!(SOAK_WINDOWS as u64 * SOAK_WINDOW_MS, 300_000);
    assert_eq!(command(b"ARM IRQ REFRESH"), None);
    assert_eq!(command(b"ARM RENDER POWERED"), None);
}

#[test]
fn deadline_fixture_is_separate_from_powered_refresh() {
    assert_eq!(
        command(b"ARM STRESS DEADLINE"),
        Some((Mode::Stress, Operation::Deadline, Mapping::Evenodd))
    );
    assert_eq!(command(b"ARM DEADLINE"), None);
    assert_eq!(command(b"ARM STRESS DEADLINE POWERED"), None);
}

#[test]
fn producer_commands_and_profile_parameters() {
    assert_eq!(
        command(b"ARM STRESS PRODUCER"),
        Some((Mode::Stress, Operation::Producer, Mapping::Evenodd))
    );
    assert_eq!(
        command(b"ARM RENDER PRODUCER LOWHIGH"),
        Some((Mode::Render, Operation::Producer, Mapping::LowHigh))
    );
    assert_eq!(
        command(b"ARM SINGLE PRODUCER"),
        Some((Mode::Single, Operation::Producer, Mapping::Normal))
    );
    assert_eq!(command(b"ARM SINGLE PRODUCER EVENODD"), None);
    assert_eq!(PROFILE_PAIRS, 6);
}

#[test]
fn paced_commands_require_render_and_are_bounded() {
    assert_eq!(
        command(b"ARM RENDER PACED LOWHIGH"),
        Some((Mode::Render, Operation::Paced, Mapping::LowHigh))
    );
    assert_eq!(
        command(b"ARM RENDER PACED"),
        Some((Mode::Render, Operation::Paced, Mapping::Evenodd))
    );
    assert_eq!(
        command(b"ARM RENDER PACED_INVERT LOWHIGH"),
        Some((Mode::Render, Operation::PacedInvert, Mapping::LowHigh))
    );
    assert_eq!(command(b"ARM IDLE PACED_INVERT"), None);
    assert_eq!(
        command(b"ARM BOUNDED PACED LOWHIGH"),
        Some((Mode::Bounded, Operation::Paced, Mapping::LowHigh))
    );
    assert_eq!(
        command(b"ARM BOUNDED PACED_INVERT LOWHIGH"),
        Some((Mode::Bounded, Operation::PacedInvert, Mapping::LowHigh))
    );
    assert!(Mode::Bounded.active());
    assert!(!progress_ok(Mode::Bounded, 1, 1));
    assert_eq!(command(b"ARM SINGLE PACED"), None);
    assert_eq!(command(b"ARM IDLE PACED LOWHIGH"), None);
    assert_eq!(command(b"ARM STRESS PACED LOWHIGH"), None);
    assert_eq!(command(b"ARM RENDER PACED LOWHIGH EXTRA"), None);
    assert_eq!(PACED_DURATION_MS, 60_000);
    assert_eq!(PACED_WINDOW_MS, 5_000);
    assert_eq!(PACED_MAX_PHASES, 1024);
    assert_eq!(BOUNDED_ROWS_PER_CHUNK, 1);
    assert_eq!(BOUNDED_CHUNKS, 720);
    assert_eq!(BOUNDED_PAUSE_CYCLES, 24_000_000);
    assert_eq!(checksum(b"abc"), 0xe71fa2190541574b);
}

#[test]
fn shared_mapping_is_explicit_and_never_uses_normal_with_app() {
    assert_eq!(
        command(b"ARM STRESS MEMORY LOWHIGH"),
        Some((Mode::Stress, Operation::Memory, Mapping::LowHigh))
    );
    assert_eq!(
        command(b"ARM IRQ NORMAL EVENODD"),
        Some((Mode::Irq, Operation::Normal, Mapping::Evenodd))
    );
    assert_eq!(command(b"ARM SINGLE MEMORY LOWHIGH"), None);
    assert_eq!(command(b"ARM STRESS MEMORY NORMAL"), None);
    assert_eq!(command(b"ARM STRESS MEMORY LOWHIGH EXTRA"), None);
}

#[test]
fn render_chunks_cover_every_row_and_match_evidence_units() {
    assert_eq!(RENDER_CHUNKS * RENDER_ROWS_PER_CHUNK, inkplate5v2::HEIGHT);
    assert_eq!(RENDER_CHUNKS, 72);
    assert_eq!(
        inkplate5v2::FRAME_BYTES,
        RENDER_CHUNKS * RENDER_ROWS_PER_CHUNK * inkplate5v2::ROW_BYTES
    );
}

#[test]
fn shared_region_is_read_only_and_disjoint_from_mutable_regions() {
    assert_eq!(PRO_WORDS + SHARED_WORDS, HALF_WORDS);
    assert_eq!(PRO_WORDS % CHUNK_WORDS, 0);
    assert_eq!(SHARED_WORDS % CHUNK_WORDS, 0);
    let mut shared: Vec<_> = (0..SHARED_WORDS).map(|i| word(PRO_WORDS + i, 0)).collect();
    verify(&shared, PRO_WORDS, 0).unwrap();
    let last = shared.len() - 1;
    shared[last] ^= 0x80;
    assert_eq!(verify(&shared, PRO_WORDS, 0), Err(HALF_WORDS - 1));
}
