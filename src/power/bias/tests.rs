// SPDX-License-Identifier: Apache-2.0

use super::*;
use core::cell::Cell;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};
use std::{vec, vec::Vec};

struct Bus {
    out: u8,
    gate: u8,
    pull_enable: u8,
    writes: [u8; 4],
    count: usize,
    pg_ready: bool,
    pin_ready: bool,
    fault: u8,
    lose_on_vcom: bool,
    fail_request: bool,
    missing_enable: u8,
    fail_oe: bool,
    lose_on_oe: bool,
    allow_oe: bool,
}

impl Bus {
    fn new() -> Self {
        Self {
            out: 0xc8,
            gate: 0xff,
            pull_enable: PGOOD,
            writes: [0; 4],
            count: 0,
            pg_ready: true,
            pin_ready: true,
            fault: 0,
            lose_on_vcom: false,
            fail_request: false,
            missing_enable: 0,
            fail_oe: false,
            lose_on_oe: false,
            allow_oe: false,
        }
    }

    fn ramped(&self) -> bool {
        self.out & REQUEST != 0
            && !(self.lose_on_vcom && self.out & VCOM != 0)
            && !(self.lose_on_oe && self.out & OE != 0)
    }
}

impl ErrorType for Bus {
    type Error = ErrorKind;
}

impl I2c for Bus {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                let registers = crate::power::test_read_registers(address, pointer, data.len());
                for (value, register) in data.iter_mut().zip(registers) {
                    *value = match (address, register) {
                        (0x20, 0) => {
                            (self.out & !PGOOD)
                                | if self.ramped() && self.pin_ready {
                                    PGOOD
                                } else {
                                    0
                                }
                        }
                        (0x20, 1 | 3) => self.gate,
                        (0x20, 2) => self.out,
                        (0x20, 6) => PGOOD,
                        (0x20, 7) => 0xfe,
                        (0x20, 0x46) => self.pull_enable,
                        (0x20, 0x48) => PGOOD,
                        (0x20, 4 | 5 | 0x44 | 0x45) => 0,
                        (ADDRESS, PG) => {
                            if self.ramped() && self.pg_ready {
                                READY_PG
                            } else {
                                0
                            }
                        }
                        (ADDRESS, ENABLE) => {
                            if self.ramped() {
                                RAIL_ENABLES & !self.missing_enable
                            } else {
                                0x20
                            }
                        }
                        (ADDRESS, INT1) => self.fault,
                        (ADDRESS, INT2) => 0,
                        _ => panic!("unexpected register read"),
                    };
                }
            }
            [Operation::Write(data)] => {
                assert_eq!(address, EXPANDER_ADDRESS);
                assert_eq!(data.len(), 2);
                assert_eq!(data[0], 2);
                assert_eq!(data[1] & !DISPLAY0, 0xc0);
                if !self.allow_oe {
                    assert_eq!(data[1] & OE, 0, "OE must remain disabled");
                }
                self.writes[self.count] = data[1];
                self.count += 1;
                self.out = data[1];
                if (self.fail_request && self.out & REQUEST != 0)
                    || (self.fail_oe && self.out & OE != 0)
                {
                    return Err(ErrorKind::Other);
                }
            }
            _ => panic!("unexpected transaction"),
        }
        Ok(())
    }
}

struct Delay<'a>(&'a Cell<u64>);

impl DelayNs for Delay<'_> {
    fn delay_ns(&mut self, ns: u32) {
        assert_eq!(ns, 1_000_000);
        self.0.set(self.0.get() + 1);
    }
}

fn run(bus: &mut Bus) -> Result<(), Error<ErrorKind>> {
    let time = Cell::new(0);
    ramp(bus, &mut Delay(&time), || time.get())
}

#[test]
fn bias_ramp_leaves_oe_low() {
    let mut bus = Bus::new();
    assert_eq!(run(&mut bus), Ok(()));
    assert_eq!(bus.writes, [0xce, 0xde, 0xfe, 0]);
    assert_eq!(verify_bias(&mut bus), Ok(()));
}

#[test]
fn gate_off_prevents_bias_request() {
    let mut bus = Bus::new();
    bus.gate = 0xfe;
    assert!(matches!(run(&mut bus), Err(Error::Logic(_))));
    assert_eq!(bus.count, 0);
}

#[test]
fn either_missing_power_good_indicator_times_out_before_vcom() {
    for pin_ready in [false, true] {
        let mut bus = Bus::new();
        bus.pin_ready = pin_ready;
        bus.pg_ready = !pin_ready;
        assert_eq!(
            run(&mut bus),
            Err(Error::Timeout {
                last_pg: Some(if pin_ready { 0 } else { READY_PG })
            })
        );
        assert_eq!(bus.count, 2);
        assert_eq!(bus.out & VCOM, 0);
    }
}

#[test]
fn power_fault_blocks_ramp() {
    let mut bus = Bus::new();
    bus.fault = 0x04;
    assert_eq!(run(&mut bus), Err(Error::Fault { int1: 4, int2: 0 }));
    assert_eq!(bus.count, 0);
}

#[test]
fn loss_of_rails_after_vcom_is_not_success() {
    let mut bus = Bus::new();
    bus.lose_on_vcom = true;
    assert!(matches!(run(&mut bus), Err(Error::ControlMismatch)));
    assert_eq!(bus.count, 3);
    assert_eq!(bus.out & 1, 0);
}

#[test]
fn uncertain_request_is_an_error_not_an_off_state() {
    let mut bus = Bus::new();
    bus.fail_request = true;
    assert_eq!(run(&mut bus), Err(Error::Bus(ErrorKind::Other)));
    assert_ne!(bus.out & REQUEST, 0);
    assert_eq!(bus.out & VCOM, 0);
}

#[test]
fn stalled_clock_cannot_poll_forever() {
    let mut bus = Bus::new();
    bus.pg_ready = false;
    let time = Cell::new(0);
    assert_eq!(
        ramp(&mut bus, &mut Delay(&time), || 0),
        Err(Error::Timeout { last_pg: Some(0) })
    );
    assert_eq!(time.get(), STARTUP_MS);
}

#[test]
fn output_activation_requires_verified_bias() {
    let mut bus = Bus::new();
    bus.allow_oe = true;
    assert_eq!(enable_output(&mut bus), Err(Error::ControlMismatch));
    assert_eq!(bus.count, 0);
    assert_eq!(run(&mut bus), Ok(()));
    assert_eq!(enable_output(&mut bus), Ok(()));
    assert_eq!(bus.writes, [0xce, 0xde, 0xfe, 0xff]);
    assert_eq!(verify_output(&mut bus), Ok(()));
}

#[test]
fn loss_of_good_before_oe_prevents_write() {
    let mut bus = Bus::new();
    assert_eq!(run(&mut bus), Ok(()));
    bus.pg_ready = false;
    assert!(matches!(
        enable_output(&mut bus),
        Err(Error::RailsLost { .. })
    ));
    assert_eq!(bus.count, 3);
    assert_eq!(bus.out & OE, 0);
}

#[test]
fn uncertain_output_write_and_post_write_rail_loss_fail_closed() {
    for uncertain in [false, true] {
        let mut bus = Bus::new();
        assert_eq!(run(&mut bus), Ok(()));
        bus.allow_oe = true;
        bus.fail_oe = uncertain;
        bus.lose_on_oe = !uncertain;
        assert!(enable_output(&mut bus).is_err());
        assert_ne!(bus.out & OE, 0);
        assert_eq!(bus.count, 4);
    }
}

#[test]
fn live_checks_detect_lost_gate_control_or_power() {
    let mut bus = Bus::new();
    assert_eq!(run(&mut bus), Ok(()));
    bus.allow_oe = true;
    assert_eq!(enable_output(&mut bus), Ok(()));
    bus.gate = 0xfe;
    assert_eq!(verify_output(&mut bus), Err(Error::ControlMismatch));
    bus.gate = 0xff;
    bus.pin_ready = false;
    assert!(matches!(
        verify_output(&mut bus),
        Err(Error::RailsLost { .. })
    ));
    bus.pin_ready = true;
    bus.fault = 0x04;
    assert_eq!(
        verify_output(&mut bus),
        Err(Error::Fault { int1: 4, int2: 0 })
    );
    bus.fault = 0;
    bus.out &= !OE;
    assert_eq!(verify_output(&mut bus), Err(Error::ControlMismatch));
    assert_eq!(bus.count, 4);
}

#[test]
fn missing_logic_or_bias_enable_blocks_vcom_even_with_both_pg_good() {
    for bit in [0x20, 0x08, 0x04, 0x02, 0x01] {
        let mut bus = Bus::new();
        bus.missing_enable = bit;
        assert_eq!(
            run(&mut bus),
            Err(Error::RailsLost {
                pg: READY_PG,
                enable: RAIL_ENABLES & !bit,
            })
        );
        assert_eq!(bus.count, 2);
        assert_eq!(bus.out & VCOM, 0);
    }
}

#[test]
fn unqualified_pull_blocks_bias_and_live_checks() {
    let mut bus = Bus::new();
    bus.pull_enable = 0;
    assert!(matches!(run(&mut bus), Err(Error::Logic(_))));
    assert_eq!(bus.count, 0);

    bus.pull_enable = PGOOD;
    assert_eq!(run(&mut bus), Ok(()));
    bus.pull_enable = 0;
    assert_eq!(
        verify_bias(&mut bus),
        Err(Error::Pull(pgood::Error::Unqualified))
    );
}

struct SpvBus {
    output: [u8; 2],
    direction: [u8; 2],
    input: [u8; 2],
    pgood: bool,
    follow_input: bool,
    ignore_write: bool,
    lose_pgood_on_write: bool,
    lose_gate_on_write: bool,
    fail_at: Option<usize>,
    reads: [u8; 16],
    read_count: usize,
    writes: [u8; 8],
    write_count: usize,
    transactions: usize,
}

impl SpvBus {
    fn new() -> Self {
        Self {
            output: [0xff, 0xff],
            direction: [PGOOD, 0xfe],
            input: [0x7f, 0xff],
            pgood: true,
            follow_input: true,
            ignore_write: false,
            lose_pgood_on_write: false,
            lose_gate_on_write: false,
            fail_at: None,
            reads: [0; 16],
            read_count: 0,
            writes: [0; 8],
            write_count: 0,
            transactions: 0,
        }
    }

    fn begin(&mut self) -> Result<usize, ErrorKind> {
        let index = self.transactions;
        self.transactions += 1;
        if self.fail_at == Some(index) {
            Err(ErrorKind::Other)
        } else {
            Ok(index)
        }
    }
}

impl ErrorType for SpvBus {
    type Error = ErrorKind;
}

impl I2c for SpvBus {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        assert_eq!(address, EXPANDER_ADDRESS);
        self.begin()?;
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                assert_eq!(pointer.len(), 1);
                assert_eq!(data.len(), 2);
                let register = pointer[0];
                self.reads[self.read_count] = register;
                self.read_count += 1;
                match register {
                    0x00 => {
                        data[0] = (self.input[0] & 0x7f) | if self.pgood { PGOOD } else { 0 };
                        data[1] = self.input[1];
                    }
                    0x02 => data.copy_from_slice(&self.output),
                    0x06 => data.copy_from_slice(&self.direction),
                    _ => panic!("unexpected SPV register read"),
                }
            }
            [Operation::Write(data)] => {
                assert_eq!(data.len(), 2);
                assert_eq!(data[0], 2);
                self.writes[self.write_count] = data[1];
                self.write_count += 1;
                if !self.ignore_write {
                    self.output[0] = data[1];
                    if self.follow_input {
                        self.input[0] = (data[1] & 0x7f) | 0x40;
                    }
                }
                if self.lose_pgood_on_write {
                    self.pgood = false;
                }
                if self.lose_gate_on_write {
                    self.output[1] &= !CLOCK_GATE;
                    self.input[1] &= !CLOCK_GATE;
                }
            }
            _ => panic!("unexpected SPV transaction"),
        }
        Ok(())
    }
}

#[test]
fn scan_spv_transition_uses_exact_six_transaction_order_and_preserves_bits() {
    let mut bus = SpvBus::new();
    assert_eq!(set_scan_spv(&mut bus, false), Ok(()));
    assert_eq!(bus.reads[..bus.read_count], [0x02, 0x06, 0x00, 0x02, 0x00]);
    assert_eq!(bus.read_count, 5);
    assert_eq!(bus.write_count, 1);
    assert_eq!(bus.writes[0], 0xfb);
    assert_eq!(bus.output[0], 0xfb);
    assert_eq!(bus.transactions, 6);

    assert_eq!(set_scan_spv(&mut bus, true), Ok(()));
    assert_eq!(bus.write_count, 2);
    assert_eq!(bus.writes[1], 0xff);
    assert_eq!(bus.output[0], 0xff);
    assert_eq!(bus.transactions, 12);
    assert_eq!(bus.read_count, 10);
    assert_eq!(bus.reads[5..10], [0x02, 0x06, 0x00, 0x02, 0x00]);
}

#[test]
fn scan_spv_transition_rejects_bad_pre_write_state_without_writing() {
    for (mutate, expected_reads) in [
        (0u8, 1usize),
        (1, 1),
        (2, 2),
        (3, 2),
        (4, 3),
        (5, 3),
        (6, 3),
    ] {
        let mut bus = SpvBus::new();
        match mutate {
            0 => bus.output[0] ^= 1,
            1 => bus.output[1] &= !CLOCK_GATE,
            2 => bus.direction[0] = 0xff,
            3 => bus.direction[1] |= CLOCK_GATE,
            4 => bus.input[0] ^= 1,
            5 => bus.pgood = false,
            _ => bus.input[1] &= !CLOCK_GATE,
        }
        assert_eq!(set_scan_spv(&mut bus, false), Err(Error::ControlMismatch));
        assert_eq!(bus.read_count, expected_reads);
        assert_eq!(bus.write_count, 0);
    }
}

#[test]
fn scan_spv_transition_rejects_bad_write_readback_or_post_checks() {
    for case in 0..4 {
        let mut bus = SpvBus::new();
        match case {
            0 => bus.ignore_write = true,
            1 => bus.follow_input = false,
            2 => bus.lose_pgood_on_write = true,
            _ => bus.lose_gate_on_write = true,
        }
        assert_eq!(set_scan_spv(&mut bus, false), Err(Error::ControlMismatch));
        assert_eq!(bus.write_count, 1);
        assert_eq!(bus.read_count, if case == 0 || case == 3 { 4 } else { 5 });
    }
}

#[test]
fn scan_spv_transition_propagates_bus_failure_without_retry() {
    for fail_at in 0..6 {
        let mut bus = SpvBus::new();
        bus.fail_at = Some(fail_at);
        assert_eq!(
            set_scan_spv(&mut bus, false),
            Err(Error::Bus(ErrorKind::Other))
        );
        assert_eq!(bus.transactions, fail_at + 1);
    }
}

fn blocking_ramp_with_clock(bus: &mut Bus) -> (Result<(), Error<ErrorKind>>, u64) {
    let time = Cell::new(0);
    let mut delay = Delay(&time);
    let result = ramp(bus, &mut delay, || time.get());
    (result, time.get())
}

fn event_ramp(
    bus: &mut Bus,
    clock: &Cell<u64>,
    mut on_wait: impl FnMut(&WaitRequest, &mut Bus, &Cell<u64>),
) -> (Result<(), Error<ErrorKind>>, Vec<WaitRequest>) {
    let mut machine = RampMachine::new();
    let mut waits = Vec::new();
    loop {
        let mut now = || clock.get();
        match machine.poll(bus, &mut now) {
            Step::Wait(wait) => {
                waits.push(wait);
                on_wait(&wait, bus, clock);
            }
            Step::Done(result) => return (result, waits),
        }
    }
}

#[test]
fn blocking_and_event_ramp_are_equivalent_across_outcomes() {
    let scenarios: &[fn(&mut Bus)] = &[
        |_| {},
        |bus| bus.gate = 0xfe,
        |bus| {
            bus.pin_ready = false;
            bus.pg_ready = true;
        },
        |bus| {
            bus.pin_ready = true;
            bus.pg_ready = false;
        },
        |bus| bus.fault = 0x04,
        |bus| bus.lose_on_vcom = true,
        |bus| bus.fail_request = true,
        |bus| bus.missing_enable = 0x20,
        |bus| bus.pull_enable = 0,
    ];
    for setup in scenarios {
        let mut blocking_bus = Bus::new();
        setup(&mut blocking_bus);
        let (blocking_result, blocking_clock) = blocking_ramp_with_clock(&mut blocking_bus);

        let mut event_bus = Bus::new();
        setup(&mut event_bus);
        let clock = Cell::new(0);
        let (event_result, waits) = event_ramp(&mut event_bus, &clock, |wait, _, clock| {
            clock.set(clock.get() + u64::from(wait.milliseconds));
        });

        assert_eq!(blocking_result, event_result);
        assert_eq!(blocking_bus.writes, event_bus.writes);
        assert_eq!(blocking_bus.count, event_bus.count);
        assert_eq!(blocking_bus.out, event_bus.out);
        assert_eq!(
            blocking_clock,
            waits
                .iter()
                .map(|wait| u64::from(wait.milliseconds))
                .sum::<u64>()
        );
    }
}

#[test]
fn event_ramp_wait_sequence_and_late_deadline_rejection() {
    let mut bus = Bus::new();
    let clock = Cell::new(0);
    let (result, waits) = event_ramp(&mut bus, &clock, |wait, _, clock| {
        clock.set(clock.get() + u64::from(wait.milliseconds));
    });
    assert_eq!(result, Ok(()));
    assert_eq!(
        waits,
        vec![
            WaitRequest {
                phase: WaitPhase::RampSettle,
                milliseconds: 1,
            },
            WaitRequest {
                phase: WaitPhase::BiasVerify,
                milliseconds: 1,
            },
        ]
    );

    let mut poll_timeout = Bus::new();
    poll_timeout.pg_ready = false;
    let clock = Cell::new(0);
    let (result, waits) = event_ramp(&mut poll_timeout, &clock, |wait, _, clock| {
        if wait.phase == WaitPhase::RampPoll {
            clock.set(clock.get() + STARTUP_MS);
        } else {
            clock.set(clock.get() + u64::from(wait.milliseconds));
        }
    });
    assert_eq!(result, Err(Error::Timeout { last_pg: Some(0) }));
    assert_eq!(poll_timeout.count, 2);
    assert_eq!(
        waits,
        vec![WaitRequest {
            phase: WaitPhase::RampPoll,
            milliseconds: 1,
        }]
    );

    let mut settle_timeout = Bus::new();
    let clock = Cell::new(0);
    let (result, waits) = event_ramp(&mut settle_timeout, &clock, |wait, _, clock| {
        if wait.phase == WaitPhase::RampSettle {
            clock.set(clock.get() + STARTUP_MS);
        } else {
            clock.set(clock.get() + u64::from(wait.milliseconds));
        }
    });
    assert_eq!(
        result,
        Err(Error::Timeout {
            last_pg: Some(READY_PG)
        })
    );
    assert_eq!(settle_timeout.count, 2);
    assert_eq!(settle_timeout.out & VCOM, 0);
    assert_eq!(
        waits,
        vec![WaitRequest {
            phase: WaitPhase::RampSettle,
            milliseconds: 1,
        }]
    );
}

#[test]
fn event_ramp_late_within_deadline_still_verifies() {
    let mut bus = Bus::new();
    let clock = Cell::new(0);
    let (result, _) = event_ramp(&mut bus, &clock, |wait, _, clock| {
        if wait.phase == WaitPhase::RampSettle {
            clock.set(100);
        } else {
            clock.set(clock.get() + u64::from(wait.milliseconds));
        }
    });
    assert_eq!(result, Ok(()));
    assert_eq!(clock.get(), 101);
    assert_eq!(bus.writes, [0xce, 0xde, 0xfe, 0]);
}

#[test]
fn stalled_event_ramp_clock_still_bounds_polling() {
    let mut bus = Bus::new();
    bus.pg_ready = false;
    let clock = Cell::new(0);
    let (result, waits) = event_ramp(&mut bus, &clock, |_, _, _| {});
    assert_eq!(result, Err(Error::Timeout { last_pg: Some(0) }));
    assert_eq!(bus.count, 2);
    assert_eq!(waits.len(), STARTUP_MS as usize);
    assert!(
        waits
            .iter()
            .all(|wait| wait.phase == WaitPhase::RampPoll && wait.milliseconds == 1)
    );
}

#[test]
fn event_ramp_clock_regression_and_rollover_fail_closed() {
    for start in [100u64, u64::MAX - 2] {
        let mut bus = Bus::new();
        let clock = Cell::new(start);
        let (result, waits) = event_ramp(&mut bus, &clock, |wait, _, clock| {
            if wait.phase == WaitPhase::RampSettle {
                if start == 100 {
                    clock.set(clock.get() - 5);
                } else {
                    clock.set(clock.get().wrapping_add(5));
                }
            } else {
                clock.set(clock.get().wrapping_add(u64::from(wait.milliseconds)));
            }
        });
        assert_eq!(result, Err(Error::ClockRegressed));
        assert_eq!(bus.count, 2);
        assert_eq!(bus.out & VCOM, 0);
        assert_eq!(
            waits,
            vec![WaitRequest {
                phase: WaitPhase::RampSettle,
                milliseconds: 1,
            }]
        );
    }
}
