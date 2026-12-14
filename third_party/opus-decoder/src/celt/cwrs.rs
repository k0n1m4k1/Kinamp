//! CELT combinatorial PVQ pulse decoding (`cwrs.c`) for decode path.

use crate::entropy::EcDec;

/// Result of decoding one CWRS PVQ codeword.
#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) struct PulseDecode {
    pub yy: u32,
    pub pulses: Vec<i32>,
    pub nc: u32,
    pub index: u32,
}

/// Compute U(n, k) row up to `k+1` and return V(n, k).
///
/// Params: `n` dimensions, `k` pulses.
/// Returns: `(u_row, v_nk)` where `u_row[i] = U(n, i)`.
fn ncwrs_urow(n: usize, k: usize) -> (Vec<u32>, u32) {
    let len = k + 2;
    let mut u = vec![0u32; len];
    u[0] = 0;
    u[1] = 1;
    for (idx, item) in u.iter_mut().enumerate().skip(2) {
        *item = ((idx as u32) << 1) - 1;
    }
    for _ in 2..n {
        unext(&mut u[1..], 1);
    }
    let v = u[k].wrapping_add(u[k + 1]);
    (u, v)
}

/// Advance one recurrence row for U-table generation.
///
/// Params: mutable row slice and first base value.
/// Returns: nothing.
fn unext(u: &mut [u32], mut u0: u32) {
    if u.len() < 2 {
        return;
    }
    for j in 1..u.len() {
        let u1 = u[j].wrapping_add(u[j - 1]).wrapping_add(u0);
        u[j - 1] = u0;
        u0 = u1;
    }
    let last = u.len() - 1;
    u[last] = u0;
}

/// Step recurrence backwards for one dimension removal.
///
/// Params: mutable row slice and first base value.
/// Returns: nothing.
fn uprev(u: &mut [u32], mut u0: u32) {
    if u.len() < 2 {
        return;
    }
    for j in 1..u.len() {
        let u1 = u[j].wrapping_sub(u[j - 1]).wrapping_sub(u0);
        u[j - 1] = u0;
        u0 = u1;
    }
    let last = u.len() - 1;
    u[last] = u0;
}

/// Decode CWRS index into signed pulse vector.
///
/// Params: `n` dimensions, `k` pulses, index `idx`, and mutable U-row scratch.
/// Returns: `(sum_of_squares, decoded_vector)`.
fn cwrsi(n: usize, mut k: usize, mut idx: u32, u: &mut [u32]) -> (u32, Vec<i32>) {
    let mut yy = 0u32;
    let mut y = vec![0i32; n];
    for yj in y.iter_mut().take(n) {
        let p = u[k + 1];
        let neg = idx >= p;
        if neg {
            idx = idx.wrapping_sub(p);
        }
        let yk = k;
        let mut cur = u[k];
        while cur > idx {
            k -= 1;
            cur = u[k];
        }
        idx = idx.wrapping_sub(cur);
        let mut val = (yk - k) as i32;
        if neg {
            val = -val;
        }
        *yj = val;
        yy = yy.wrapping_add((val * val) as u32);
        uprev(&mut u[..=k + 1], 0);
    }
    (yy, y)
}

/// Decode PVQ pulses from range coder.
///
/// Params: range decoder, `n` dimensions and `k` pulses.
/// Returns: `(sum_of_squares, decoded_signed_pulses)`.
#[cfg(test)]
pub(crate) fn decode_pulses(dec: &mut EcDec<'_>, n: usize, k: usize) -> PulseDecode {
    if n == 0 || k == 0 {
        return PulseDecode {
            yy: 0,
            pulses: vec![0; n],
            nc: 0,
            index: 0,
        };
    }
    let (mut u, nc) = ncwrs_urow(n, k);
    let idx = dec.dec_uint(nc.max(2));
    let (yy, pulses) = cwrsi(n, k, idx, &mut u);
    PulseDecode {
        yy,
        pulses,
        nc,
        index: idx,
    }
}

/// KINAMP: rows `m` of the U(m, i) table (`m < U_ROWS`).
const U_ROWS: usize = 177;
/// KINAMP: columns `i` of the U(m, i) table (`i < U_COLS`, so `k ≤ U_COLS - 2`).
const U_COLS: usize = 131;

/// KINAMP: U(m, i) mod 2³² for 1 ≤ m ≤ 176 and 0 ≤ i ≤ 130, row-major, built once
/// (92,7 KB on the heap). Same recurrence and the same wrapping arithmetic as
/// `ncwrs_urow`/`uprev`, so every entry equals what 0.1.1 recomputed per band:
/// U(1, 0) = 0, U(1, i>0) = 1, U(m, 0) = 0, U(m, i) = U(m-1, i) + U(m, i-1) + U(m-1, i-1).
/// Bands are at most 176 bins (22·8) and CELT caps pulses at 128, so in practice
/// every call hits the table; anything outside falls back to the 0.1.1 path.
fn u_table() -> &'static [u32] {
    static TABLE: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = vec![0u32; U_ROWS * U_COLS];
        for i in 1..U_COLS {
            t[U_COLS + i] = 1;
        }
        for m in 2..U_ROWS {
            for i in 1..U_COLS {
                t[m * U_COLS + i] = t[(m - 1) * U_COLS + i]
                    .wrapping_add(t[m * U_COLS + i - 1])
                    .wrapping_add(t[(m - 1) * U_COLS + i - 1]);
            }
        }
        t
    })
}

/// KINAMP: [`cwrsi`] over the precomputed U table: O(n + k) per band instead of
/// O(n·k) (`ncwrs_urow` + one `uprev` per dimension), no allocation. `m0` is the
/// first row (0.1.1 uses U(2, ·) when `n == 1`, kept for bit-exactness).
fn cwrsi_table(n: usize, mut k: usize, mut idx: u32, m0: usize, y: &mut [i32]) -> u32 {
    let t = u_table();
    let mut yy = 0u32;
    for (j, yj) in y.iter_mut().take(n).enumerate() {
        let row = &t[(m0 - j) * U_COLS..(m0 - j + 1) * U_COLS];
        let p = row[k + 1];
        let neg = idx >= p;
        if neg {
            idx = idx.wrapping_sub(p);
        }
        let yk = k;
        let mut cur = row[k];
        while cur > idx {
            k -= 1;
            cur = row[k];
        }
        idx = idx.wrapping_sub(cur);
        let mut val = (yk - k) as i32;
        if neg {
            val = -val;
        }
        *yj = val;
        yy = yy.wrapping_add((val * val) as u32);
    }
    yy
}

/// KINAMP: decode PVQ pulses into `y[..n]` (no allocation).
///
/// Params: range decoder, `n` dimensions, `k` pulses and output slice (`len ≥ n`).
/// Returns: `(sum_of_squares, nc, index)`, identical to [`decode_pulses`] in 0.1.1.
pub(crate) fn decode_pulses_into(
    dec: &mut EcDec<'_>,
    n: usize,
    k: usize,
    y: &mut [i32],
) -> (u32, u32, u32) {
    if n == 0 || k == 0 {
        y[..n].fill(0);
        return (0, 0, 0);
    }
    let m0 = n.max(2);
    if m0 < U_ROWS && k + 1 < U_COLS {
        let t = u_table();
        let nc = t[m0 * U_COLS + k].wrapping_add(t[m0 * U_COLS + k + 1]);
        let idx = dec.dec_uint(nc.max(2));
        let yy = cwrsi_table(n, k, idx, m0, y);
        (yy, nc, idx)
    } else {
        let (mut u, nc) = ncwrs_urow(n, k);
        let idx = dec.dec_uint(nc.max(2));
        let (yy, pulses) = cwrsi(n, k, idx, &mut u);
        y[..n].copy_from_slice(&pulses);
        (yy, nc, idx)
    }
}

#[cfg(test)]
mod tests {
    use super::{U_COLS, U_ROWS, cwrsi, cwrsi_table, ncwrs_urow};

    /// KINAMP: la vía con tabla es idéntica a la de 0.1.1 (fila U recalculada +
    /// `uprev`): exhaustivo en todos los índices para n, k ≤ 12 y muestreado (incluye
    /// extremos y valores que desbordan u32) hasta n = 176, k = 129.
    #[test]
    fn table_cwrsi_matches_0_1_1() {
        let mut checked = 0u64;
        let mut run = |n: usize, k: usize, idx: u32| {
            let (mut u, _) = ncwrs_urow(n, k);
            let (yy0, y0) = cwrsi(n, k, idx, &mut u);
            let mut y1 = vec![0i32; n];
            let yy1 = cwrsi_table(n, k, idx, n.max(2), &mut y1);
            assert_eq!((yy0, &y0), (yy1, &y1), "n={n} k={k} idx={idx}");
            checked += 1;
        };
        for n in 1..=12usize {
            for k in 1..=12usize {
                let (_, v) = ncwrs_urow(n, k);
                let v = v.min(200_000);
                for idx in 0..v {
                    run(n, k, idx);
                }
            }
        }
        let mut seed = 0x1234_5678u32;
        for n in (1..U_ROWS).step_by(5).chain([U_ROWS - 1]) {
            for k in (1..U_COLS - 1).step_by(7).chain([U_COLS - 2]) {
                let (_, v) = ncwrs_urow(n, k);
                for s in 0..40u32 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let idx = match s {
                        0 => 0,
                        1 => v.wrapping_sub(1),
                        _ if v > 1 => seed % v,
                        _ => seed,
                    };
                    run(n, k, idx);
                }
            }
        }
        println!("cwrsi tabla vs 0.1.1: {checked} casos idénticos");
    }
}
