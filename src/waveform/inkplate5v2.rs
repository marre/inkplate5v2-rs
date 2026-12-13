// SPDX-License-Identifier: MIT
// Copyright (c) 2020 Thorsten von Eicken
// Source: SolderedElectronics/Inkplate-micropython, 7496fca35f6ccce1acccb6efdf4bce5a15e42df9
// firmware/usermods/inkplate/display/board_config.c, wave_3b_inkplate5v2.
// Numerical values unchanged; converted from a C initializer to a Rust array.
// See LICENSES/Inkplate-micropython-MIT.txt.

//! Eight physical shades, nine phases, indexed [phase][shade].
//! This module is not wired into the driver until the encoder is implemented.

pub const GRAYSCALE_WAVEFORM: [[u8; 8]; 9] = [
    [0, 1, 0, 0, 1, 0, 1, 0],
    [0, 1, 1, 0, 2, 1, 1, 0],
    [1, 2, 2, 1, 1, 1, 1, 0],
    [1, 2, 2, 1, 2, 1, 2, 0],
    [2, 1, 1, 1, 1, 2, 2, 0],
    [1, 2, 1, 1, 1, 0, 2, 0],
    [1, 1, 2, 1, 1, 1, 1, 0],
    [1, 1, 1, 2, 2, 2, 2, 0],
    [0, 0, 0, 0, 0, 0, 0, 0],
];
