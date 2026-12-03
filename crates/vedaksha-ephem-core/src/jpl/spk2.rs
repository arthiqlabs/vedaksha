// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! SPK Type 2 Chebyshev position segment evaluator.
//!
//! Reads segment metadata (init, intlen, rsize, `n_records`) from the last
//! four doubles of a segment, locates the correct Chebyshev record for a
//! given epoch, and evaluates position and velocity via Clenshaw's algorithm.

use crate::error::ComputeError;
use vedaksha_math::chebyshev::chebyshev_compute;

/// SPK Type 2 segment metadata, stored at the end of each segment.
#[derive(Debug, Clone, Copy)]
pub struct Spk2Meta {
    /// Start epoch in seconds past J2000 (TDB).
    pub init: f64,
    /// Interval length in seconds.
    pub intlen: f64,
    /// Record size in doubles (2 + 3 * `n_coeffs`).
    pub rsize: usize,
    /// Number of Chebyshev records in this segment.
    pub n_records: usize,
}

/// A whole, non-negative `f64` below 2^53 as a `usize`, else `None`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn f64_to_count(x: f64) -> Option<usize> {
    const TWO_POW_53: f64 = 9_007_199_254_740_992.0;
    if x >= 0.0 && x < TWO_POW_53 && (x as u64) as f64 == x {
        usize::try_from(x as u64).ok()
    } else {
        None
    }
}

/// Smallest valid record size: midpoint, radius and one coefficient for each
/// of the three components.
const MIN_RSIZE: usize = 5;

impl Spk2Meta {
    /// Reads the SPK Type 2 metadata from the last 4 doubles of a segment and
    /// checks it against the segment's own length.
    ///
    /// # Errors
    ///
    /// Returns [`ComputeError::InvalidFormat`] if the segment data is too
    /// short, if `intlen` is not finite and positive, if `rsize` is not
    /// `2 + 3 * n` for some `n >= 1`, if `n_records` is not a positive whole
    /// number, or if `n_records * rsize` doubles of records do not fit in the
    /// segment ahead of the four metadata doubles.
    pub fn from_segment_data(segment_data: &[f64]) -> Result<Self, ComputeError> {
        let len = segment_data.len();
        if len < 4 {
            return Err(ComputeError::InvalidFormat {
                detail: "SPK Type 2 segment too short for metadata",
            });
        }
        let init = segment_data[len - 4];
        let intlen = segment_data[len - 3];
        if !init.is_finite() || !intlen.is_finite() || intlen <= 0.0 {
            return Err(ComputeError::InvalidFormat {
                detail: "SPK Type 2 init or interval length is not a finite positive value",
            });
        }
        let rsize = f64_to_count(segment_data[len - 2]).filter(|r| *r >= MIN_RSIZE);
        let n_records = f64_to_count(segment_data[len - 1]).filter(|n| *n >= 1);
        let (Some(rsize), Some(n_records)) = (rsize, n_records) else {
            return Err(ComputeError::InvalidFormat {
                detail: "SPK Type 2 record size or record count is not a valid count",
            });
        };
        if (rsize - 2) % 3 != 0 {
            return Err(ComputeError::InvalidFormat {
                detail: "SPK Type 2 record size is not 2 + 3 * coefficients",
            });
        }
        // The records occupy the segment ahead of its four trailing doubles.
        let fits = rsize
            .checked_mul(n_records)
            .is_some_and(|records| records <= len - 4);
        if !fits {
            return Err(ComputeError::InvalidFormat {
                detail: "SPK Type 2 records do not fit in the segment",
            });
        }
        Ok(Self {
            init,
            intlen,
            rsize,
            n_records,
        })
    }

    /// Returns the number of Chebyshev coefficients per component.
    #[must_use]
    pub fn n_coeffs(&self) -> usize {
        self.rsize.saturating_sub(2) / 3
    }
}

/// Evaluates an SPK Type 2 segment at the given epoch.
///
/// Returns position in km `[x, y, z]` and velocity in km/s `[vx, vy, vz]`.
///
/// # Errors
///
/// Returns [`ComputeError::DateOutOfRange`] if `epoch_seconds` is not finite
/// or falls outside the segment's time coverage, and
/// [`ComputeError::InvalidFormat`] if `meta` or the record it selects does not
/// fit `segment_data` (a zero record count, an undersized record, a record
/// past the end, or a non-finite or zero half-span).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn evaluate_type2(
    segment_data: &[f64],
    meta: &Spk2Meta,
    epoch_seconds: f64,
) -> Result<([f64; 3], [f64; 3]), ComputeError> {
    // Determine which record contains this epoch
    let dt = epoch_seconds - meta.init;
    // `dt < 0.0` is false for NaN, so a non-finite epoch is refused here
    // rather than cast to record 0.
    if !dt.is_finite() || dt < 0.0 {
        return Err(ComputeError::DateOutOfRange {
            jd: 0.0,
            min: 0.0,
            max: 0.0,
        });
    }
    if meta.n_records == 0 || meta.rsize < MIN_RSIZE {
        return Err(ComputeError::InvalidFormat {
            detail: "SPK Type 2 metadata has no records or an undersized record",
        });
    }

    let mut idx = (dt / meta.intlen) as usize;
    // Clamp to last record if at exact end
    if idx >= meta.n_records {
        if idx == meta.n_records {
            idx = meta.n_records - 1;
        } else {
            return Err(ComputeError::DateOutOfRange {
                jd: 0.0,
                min: 0.0,
                max: 0.0,
            });
        }
    }

    let n_coeffs = meta.n_coeffs();
    let truncated = ComputeError::InvalidFormat {
        detail: "SPK Type 2 record extends past the segment data",
    };
    let record_start = idx.checked_mul(meta.rsize).ok_or(truncated.clone())?;
    let record_end = record_start
        .checked_add(meta.rsize)
        .ok_or(truncated.clone())?;
    let record = segment_data
        .get(record_start..record_end)
        .ok_or(truncated.clone())?;
    if record.len() < 2 + 3 * n_coeffs {
        return Err(truncated);
    }
    let midpoint = record[0];
    let half_span = record[1];
    if !half_span.is_finite() || half_span == 0.0 {
        return Err(ComputeError::InvalidFormat {
            detail: "SPK Type 2 record has a zero or non-finite half-span",
        });
    }

    // Normalize time to [-1, 1]
    let tau = (epoch_seconds - midpoint) / half_span;

    let mut position = [0.0_f64; 3];
    let mut velocity = [0.0_f64; 3];

    for component in 0..3 {
        let coeff_start = 2 + component * n_coeffs;
        let coeffs = &record[coeff_start..coeff_start + n_coeffs];
        let (val, deriv) = chebyshev_compute(coeffs, tau);
        position[component] = val;
        // derivative wrt tau -> derivative wrt seconds: divide by half_span
        velocity[component] = deriv / half_span;
    }

    Ok((position, velocity))
}
