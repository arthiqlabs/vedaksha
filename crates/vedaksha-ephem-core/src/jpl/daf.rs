// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! NAIF DAF (Double precision Array File) parser.
//!
//! Parses the file record and summary records from a DAF/SPK binary file
//! to extract segment metadata (target, center, epoch range, data addresses).

#[cfg(not(feature = "std"))]
use alloc::vec::Vec;

use crate::error::ComputeError;

/// Size of a DAF record in bytes.
const RECORD_SIZE: usize = 1024;

/// Bytes before the first summary in a summary record: next, previous and
/// summary count, three doubles.
const SUMMARY_HEADER_BYTES: usize = 24;

/// A segment descriptor from the DAF summary.
#[derive(Debug, Clone)]
pub struct DafSegment {
    /// NAIF target body ID.
    pub target_id: i32,
    /// NAIF center body ID.
    pub center_id: i32,
    /// Reference frame ID.
    pub frame_id: i32,
    /// SPK data type (e.g. 2 for Chebyshev position).
    pub spk_type: i32,
    /// Start epoch in seconds past J2000.
    pub start_epoch: f64,
    /// End epoch in seconds past J2000.
    pub end_epoch: f64,
    /// Start address (1-based f64 index into file).
    pub start_addr: usize,
    /// End address (1-based f64 index into file).
    pub end_addr: usize,
}

/// Parsed DAF file metadata.
#[derive(Debug)]
pub struct DafFile {
    /// Number of double-precision components per summary (ND).
    pub nd: usize,
    /// Number of integer components per summary (NI).
    pub ni: usize,
    /// Segment descriptors extracted from all summary records.
    pub segments: Vec<DafSegment>,
}

/// Reads a little-endian `i32` from a byte slice at the given offset.
///
/// # Panics
///
/// Panics if `offset + 4 > data.len()`.
#[must_use]
fn read_i32_le(data: &[u8], offset: usize) -> i32 {
    let bytes: [u8; 4] = [
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ];
    i32::from_le_bytes(bytes)
}

/// Reads a little-endian `f64` from a byte slice at the given offset.
///
/// # Panics
///
/// Panics if `offset + 8 > data.len()`.
#[must_use]
fn read_f64_le(data: &[u8], offset: usize) -> f64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&data[offset..offset + 8]);
    f64::from_le_bytes(bytes)
}

/// Converts a count or record number stored as an `f64` in a summary record
/// into a `usize`, refusing anything that is not a non-negative whole number
/// that an `f64` represents exactly (NaN, infinities, negatives, fractions and
/// values at or above 2^53).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn f64_to_count(x: f64) -> Option<usize> {
    const TWO_POW_53: f64 = 9_007_199_254_740_992.0;
    if x >= 0.0 && x < TWO_POW_53 && (x as u64) as f64 == x {
        usize::try_from(x as u64).ok()
    } else {
        None
    }
}

impl DafFile {
    /// Parses DAF file record and all summary records from raw file bytes.
    ///
    /// Every count, record number and address read from the file is checked
    /// before it is used, with checked arithmetic, so a malformed or truncated
    /// file yields an error and never a panic.
    ///
    /// # Errors
    ///
    /// Returns [`ComputeError::InvalidFormat`] if the file ID is not `"DAF/SPK "`,
    /// if `ND`/`NI` are not the SPK layout (`ND = 2`, `NI >= 6`) or a summary
    /// does not fit in a record, if a record number or summary count is not a
    /// valid whole number inside the file, if the summary chain revisits a
    /// record, or if a segment's epoch range or data addresses are invalid.
    pub fn parse(data: &[u8]) -> Result<Self, ComputeError> {
        if data.len() < RECORD_SIZE {
            return Err(ComputeError::InvalidFormat {
                detail: "file too small for DAF record",
            });
        }

        // Validate file ID
        let file_id = &data[0..8];
        if file_id != b"DAF/SPK " {
            return Err(ComputeError::InvalidFormat {
                detail: "not a DAF/SPK file",
            });
        }

        // SPK summaries are ND = 2 doubles (start, end epoch) followed by
        // NI >= 6 integers (target, center, frame, type, start, end address).
        let nd = usize::try_from(read_i32_le(data, 8)).ok();
        let ni = usize::try_from(read_i32_le(data, 12)).ok();
        let (Some(nd), Some(ni)) = (nd, ni) else {
            return Err(ComputeError::InvalidFormat {
                detail: "negative ND or NI in DAF file record",
            });
        };
        if nd != 2 || ni < 6 {
            return Err(ComputeError::InvalidFormat {
                detail: "DAF summary is not the SPK layout (ND = 2, NI >= 6)",
            });
        }

        // Summary size: nd doubles + ceil(ni / 2) doubles. A summary record
        // holds a 3-double header and then the summaries, so one must fit.
        let summary_size_bytes = nd
            .checked_add(ni.div_ceil(2))
            .and_then(|d| d.checked_mul(8))
            .filter(|b| b + SUMMARY_HEADER_BYTES <= RECORD_SIZE)
            .ok_or(ComputeError::InvalidFormat {
                detail: "DAF summary does not fit in a summary record",
            })?;

        let n_records_in_file = data.len() / RECORD_SIZE;
        let n_doubles_in_file = data.len() / 8;

        // FWARD: record number (1-based) of first summary record
        let fward =
            usize::try_from(read_i32_le(data, 76)).map_err(|_| ComputeError::InvalidFormat {
                detail: "negative FWARD in DAF file record",
            })?;

        let mut segments = Vec::new();
        let mut current_record = fward;
        // A well-formed chain visits each record at most once, so more hops
        // than the file has records means it loops.
        let mut hops = 0_usize;

        while current_record != 0 {
            hops += 1;
            if current_record > n_records_in_file || hops > n_records_in_file {
                return Err(ComputeError::InvalidFormat {
                    detail: "summary record beyond file end or chain loops",
                });
            }
            let record_offset = (current_record - 1) * RECORD_SIZE;

            // First 3 doubles: next_record, prev_record, n_summaries
            let next_record = f64_to_count(read_f64_le(data, record_offset)).ok_or(
                ComputeError::InvalidFormat {
                    detail: "summary record's next-record number is not a valid count",
                },
            )?;
            let n_summaries = f64_to_count(read_f64_le(data, record_offset + 16)).ok_or(
                ComputeError::InvalidFormat {
                    detail: "summary record's summary count is not a valid count",
                },
            )?;
            if n_summaries > (RECORD_SIZE - SUMMARY_HEADER_BYTES) / summary_size_bytes {
                return Err(ComputeError::InvalidFormat {
                    detail: "summary count exceeds what fits in a summary record",
                });
            }

            let summaries_start = record_offset + SUMMARY_HEADER_BYTES;
            for i in 0..n_summaries {
                // The count check above puts every summary inside this record,
                // which itself lies inside `data`.
                let s_offset = summaries_start + i * summary_size_bytes;

                // ND=2 doubles: start_epoch, end_epoch
                let start_epoch = read_f64_le(data, s_offset);
                let end_epoch = read_f64_le(data, s_offset + 8);
                if !(start_epoch.is_finite() && end_epoch.is_finite() && start_epoch <= end_epoch) {
                    return Err(ComputeError::InvalidFormat {
                        detail: "segment epoch range is not finite and ordered",
                    });
                }

                // NI=6 integers: target_id, center_id, frame_id, spk_type, start_addr, end_addr
                let int_offset = s_offset + nd * 8;
                let target_id = read_i32_le(data, int_offset);
                let center_id = read_i32_le(data, int_offset + 4);
                let frame_id = read_i32_le(data, int_offset + 8);
                let spk_type = read_i32_le(data, int_offset + 12);
                let start_addr = usize::try_from(read_i32_le(data, int_offset + 16)).ok();
                let end_addr = usize::try_from(read_i32_le(data, int_offset + 20)).ok();
                // Addresses are 1-based f64 indices into the file, and the end
                // is inclusive, so the segment is `start_addr..=end_addr` and
                // both must name a double that exists.
                let (Some(start_addr), Some(end_addr)) = (start_addr, end_addr) else {
                    return Err(ComputeError::InvalidFormat {
                        detail: "negative segment data address",
                    });
                };
                if start_addr == 0 || start_addr > end_addr || end_addr > n_doubles_in_file {
                    return Err(ComputeError::InvalidFormat {
                        detail: "segment data addresses are outside the file",
                    });
                }

                segments.push(DafSegment {
                    target_id,
                    center_id,
                    frame_id,
                    spk_type,
                    start_epoch,
                    end_epoch,
                    start_addr,
                    end_addr,
                });
            }

            current_record = next_record;
        }

        Ok(Self { nd, ni, segments })
    }
}
