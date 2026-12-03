// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! SPK ephemeris reader (std-only).
//!
//! Reads an entire NAIF SPK/DAF binary file into memory, parses the DAF
//! structure, and implements [`EphemerisProvider`] for computing planetary
//! state vectors via Chebyshev interpolation.

use std::path::Path;

use crate::bodies::Body;
use crate::error::ComputeError;
use crate::jpl::daf::{DafFile, DafSegment};
use crate::jpl::spk2::{Spk2Meta, evaluate_type2};
use crate::jpl::{AU_KM, EphemerisProvider, Position, StateVector, Velocity};
use crate::julian::J2000;

/// Seconds per Julian day.
const SECONDS_PER_DAY: f64 = 86_400.0;

/// SPK ephemeris reader backed by an in-memory copy of the file.
pub struct SpkReader {
    daf: DafFile,
    /// Entire file contents reinterpreted as f64 values (little-endian).
    data: Vec<f64>,
}

impl SpkReader {
    /// Opens and reads an SPK file from the given path.
    ///
    /// The entire file is loaded into memory and the DAF structure is parsed
    /// to extract segment descriptors.
    ///
    /// # Errors
    ///
    /// Returns [`ComputeError::IoError`] if the file cannot be read, or
    /// [`ComputeError::InvalidFormat`] if the DAF structure is invalid.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, ComputeError> {
        let raw = std::fs::read(path.as_ref()).map_err(|e| ComputeError::IoError {
            detail: e.to_string(),
        })?;

        Self::from_bytes(&raw)
    }

    /// Builds a reader from an in-memory SPK file image.
    ///
    /// This is the whole of the reader's logic; [`Self::open`] is a thin
    /// filesystem wrapper around it. Hosts without a filesystem — wasm being
    /// the motivating case — supply the bytes themselves.
    ///
    /// # Errors
    ///
    /// Returns [`ComputeError::InvalidFormat`] if the DAF structure is invalid.
    pub fn from_bytes(raw: &[u8]) -> Result<Self, ComputeError> {
        let daf = DafFile::parse(raw)?;

        // Convert entire file to f64 array (little-endian)
        // Pad to multiple of 8 if needed
        let n_doubles = raw.len() / 8;
        let mut data = Vec::with_capacity(n_doubles);
        for i in 0..n_doubles {
            let offset = i * 8;
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&raw[offset..offset + 8]);
            data.push(f64::from_le_bytes(bytes));
        }

        Ok(Self { daf, data })
    }

    /// Finds the segment for the given NAIF target ID whose epoch range covers
    /// `epoch_seconds` (both ends inclusive). A kernel may hold several
    /// segments for one body, each covering a different span; among those that
    /// cover the epoch the first in file order wins, which is also how a shared
    /// boundary epoch resolves.
    ///
    /// # Errors
    ///
    /// [`ComputeError::BodyNotAvailable`] if no segment has this target, and
    /// [`ComputeError::DateOutOfRange`] (carrying the span the target's
    /// segments cover together) if none of them covers the epoch. A NaN epoch
    /// is covered by no range, so it takes the second path.
    fn find_segment(
        &self,
        target_id: i32,
        epoch_seconds: f64,
        jd: f64,
    ) -> Result<&DafSegment, ComputeError> {
        let mut span: Option<(f64, f64)> = None;
        for seg in self
            .daf
            .segments
            .iter()
            .filter(|s| s.target_id == target_id)
        {
            if (seg.start_epoch..=seg.end_epoch).contains(&epoch_seconds) {
                return Ok(seg);
            }
            span = Some(match span {
                None => (seg.start_epoch, seg.end_epoch),
                Some((lo, hi)) => (lo.min(seg.start_epoch), hi.max(seg.end_epoch)),
            });
        }
        match span {
            None => Err(ComputeError::BodyNotAvailable { body_id: target_id }),
            Some((lo, hi)) => Err(ComputeError::DateOutOfRange {
                jd,
                min: lo / SECONDS_PER_DAY + J2000,
                max: hi / SECONDS_PER_DAY + J2000,
            }),
        }
    }

    /// Extracts the segment data slice and metadata for a segment.
    fn segment_data_and_meta(&self, seg: &DafSegment) -> Result<(&[f64], Spk2Meta), ComputeError> {
        if seg.spk_type != 2 {
            return Err(ComputeError::InvalidFormat {
                detail: "only SPK Type 2 is supported",
            });
        }

        // Addresses are 1-based f64 indices and the end is inclusive. The
        // parser already checks them against the file; check again against
        // the data actually held, so this function cannot panic whatever
        // built the `DafSegment`.
        let segment_data = seg
            .start_addr
            .checked_sub(1)
            .and_then(|start_idx| self.data.get(start_idx..seg.end_addr))
            .ok_or(ComputeError::InvalidFormat {
                detail: "segment data addresses are outside the file",
            })?;

        let meta = Spk2Meta::from_segment_data(segment_data)?;
        Ok((segment_data, meta))
    }
}

impl EphemerisProvider for SpkReader {
    fn compute_state(&self, body: Body, jd: f64) -> Result<StateVector, ComputeError> {
        let target_id = body.naif_id();

        // Convert JD to seconds past J2000
        let epoch_seconds = (jd - J2000) * SECONDS_PER_DAY;

        // A non-finite date is covered by no segment, so `find_segment`
        // refuses it with `DateOutOfRange` after checking the body exists.
        let seg = self.find_segment(target_id, epoch_seconds, jd)?;

        let (segment_data, meta) = self.segment_data_and_meta(seg)?;
        let (pos_km, vel_km_s) = evaluate_type2(segment_data, &meta, epoch_seconds)?;

        // Convert km -> AU, km/s -> AU/day
        Ok(StateVector {
            position: Position {
                x: pos_km[0] / AU_KM,
                y: pos_km[1] / AU_KM,
                z: pos_km[2] / AU_KM,
            },
            velocity: Velocity {
                x: vel_km_s[0] * SECONDS_PER_DAY / AU_KM,
                y: vel_km_s[1] * SECONDS_PER_DAY / AU_KM,
                z: vel_km_s[2] * SECONDS_PER_DAY / AU_KM,
            },
        })
    }

    fn time_range(&self) -> (f64, f64) {
        let mut min_jd = f64::MAX;
        let mut max_jd = f64::MIN;
        for seg in &self.daf.segments {
            let seg_min = seg.start_epoch / SECONDS_PER_DAY + J2000;
            let seg_max = seg.end_epoch / SECONDS_PER_DAY + J2000;
            if seg_min < min_jd {
                min_jd = seg_min;
            }
            if seg_max > max_jd {
                max_jd = seg_max;
            }
        }
        (min_jd, max_jd)
    }
}

#[cfg(test)]
mod tests {
    //! In-memory SPK images, built byte by byte, so malformed files can be
    //! made on purpose without a kernel on disk. Every corrupt image must come
    //! back as an `Err`, and none may panic.

    use super::*;

    const REC: usize = 1024;
    /// Byte offset of the first segment's data (after the file record and one
    /// summary record).
    const DATA_START: usize = 2 * REC;
    /// Mars barycenter.
    const MARS: i32 = 4;
    const DAY: f64 = 86_400.0;

    fn put_i32(buf: &mut [u8], off: usize, v: i32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_f64(buf: &mut [u8], off: usize, v: f64) {
        buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }

    /// One Type 2 segment: `n_records` records of `intlen` seconds from
    /// `init`, three coefficients per component, every record the constant
    /// polynomial `x = value, y = 2 value, z = 3 value` (km).
    struct Seg {
        target: i32,
        init: f64,
        intlen: f64,
        n_records: usize,
        value: f64,
    }

    /// Byte offset, within the image, of the Seg's first summary integer
    /// block for summary `i`: summaries follow the 24-byte header at 40 bytes
    /// each (2 doubles + 6 integers).
    fn summary_off(i: usize) -> usize {
        REC + 24 + i * 40
    }

    fn image(segs: &[Seg]) -> Vec<u8> {
        const N_COEFFS: usize = 3;
        const RSIZE: usize = 2 + 3 * N_COEFFS;
        let mut buf = vec![0u8; DATA_START];
        buf[0..8].copy_from_slice(b"DAF/SPK ");
        put_i32(&mut buf, 8, 2);
        put_i32(&mut buf, 12, 6);
        put_i32(&mut buf, 76, 2); // FWARD
        put_f64(&mut buf, REC, 0.0); // next
        put_f64(&mut buf, REC + 8, 0.0); // prev
        #[allow(clippy::cast_precision_loss)]
        put_f64(&mut buf, REC + 16, segs.len() as f64);
        for (i, seg) in segs.iter().enumerate() {
            let first = buf.len() / 8 + 1; // 1-based address
            let mut doubles: Vec<f64> = Vec::new();
            for r in 0..seg.n_records {
                #[allow(clippy::cast_precision_loss)]
                let mid = seg.init + (r as f64 + 0.5) * seg.intlen;
                doubles.push(mid);
                doubles.push(seg.intlen / 2.0);
                for k in 1..=3 {
                    doubles.push(seg.value * f64::from(k));
                    doubles.extend([0.0; N_COEFFS - 1]);
                }
            }
            #[allow(clippy::cast_precision_loss)]
            doubles.extend([seg.init, seg.intlen, RSIZE as f64, seg.n_records as f64]);
            for d in &doubles {
                buf.extend_from_slice(&d.to_le_bytes());
            }
            let last = buf.len() / 8;
            let s = summary_off(i);
            #[allow(clippy::cast_precision_loss)]
            let end_epoch = seg.init + seg.n_records as f64 * seg.intlen;
            put_f64(&mut buf, s, seg.init);
            put_f64(&mut buf, s + 8, end_epoch);
            put_i32(&mut buf, s + 16, seg.target);
            put_i32(&mut buf, s + 20, 0);
            put_i32(&mut buf, s + 24, 1);
            put_i32(&mut buf, s + 28, 2);
            put_i32(&mut buf, s + 32, i32::try_from(first).unwrap());
            put_i32(&mut buf, s + 36, i32::try_from(last).unwrap());
        }
        buf
    }

    fn one_seg() -> Vec<u8> {
        image(&[Seg {
            target: MARS,
            init: 0.0,
            intlen: 10.0 * DAY,
            n_records: 10,
            value: 1000.0,
        }])
    }

    fn jd_at(seconds: f64) -> f64 {
        J2000 + seconds / DAY
    }

    /// The images are sound before they are corrupted, or every test below
    /// would pass for the wrong reason.
    #[test]
    fn the_uncorrupted_image_is_served() {
        let r = SpkReader::from_bytes(&one_seg()).expect("sound image parses");
        let s = r
            .compute_state(Body::Mars, jd_at(15.0 * DAY))
            .expect("in-range epoch evaluates");
        assert!((s.position.x * AU_KM - 1000.0).abs() < 1e-6);
        assert!((s.position.y * AU_KM - 2000.0).abs() < 1e-6);
        assert!((s.position.z * AU_KM - 3000.0).abs() < 1e-6);
    }

    fn assert_invalid_format(r: Result<SpkReader, ComputeError>, what: &str) {
        match r {
            Err(ComputeError::InvalidFormat { .. }) => {}
            Err(e) => panic!("{what}: expected InvalidFormat, got {e:?}"),
            Ok(_) => panic!("{what}: corrupt image was accepted"),
        }
    }

    /// Every corruption of the file record and summary record is refused when
    /// the file is parsed.
    #[test]
    fn corrupt_daf_headers_are_invalid_format_not_panics() {
        let cases: Vec<(&str, Box<dyn Fn(&mut Vec<u8>)>)> = vec![
            ("negative ND", Box::new(|b| put_i32(b, 8, -1))),
            ("ND of 3", Box::new(|b| put_i32(b, 8, 3))),
            ("negative NI", Box::new(|b| put_i32(b, 12, -6))),
            ("NI too small", Box::new(|b| put_i32(b, 12, 5))),
            ("NI of i32::MAX", Box::new(|b| put_i32(b, 12, i32::MAX))),
            (
                "NI too large for a record",
                Box::new(|b| put_i32(b, 12, 250)),
            ),
            ("negative FWARD", Box::new(|b| put_i32(b, 76, -2))),
            ("FWARD beyond the file", Box::new(|b| put_i32(b, 76, 9_000))),
            ("FWARD of i32::MAX", Box::new(|b| put_i32(b, 76, i32::MAX))),
            (
                "next record beyond the file",
                Box::new(|b| put_f64(b, REC, 1.0e9)),
            ),
            ("next record NaN", Box::new(|b| put_f64(b, REC, f64::NAN))),
            ("next record negative", Box::new(|b| put_f64(b, REC, -3.0))),
            ("next record fractional", Box::new(|b| put_f64(b, REC, 1.5))),
            ("next record 1e300", Box::new(|b| put_f64(b, REC, 1.0e300))),
            ("summary chain loops", Box::new(|b| put_f64(b, REC, 2.0))),
            ("n_summaries 1e9", Box::new(|b| put_f64(b, REC + 16, 1.0e9))),
            (
                "n_summaries NaN",
                Box::new(|b| put_f64(b, REC + 16, f64::NAN)),
            ),
            (
                "n_summaries negative",
                Box::new(|b| put_f64(b, REC + 16, -1.0)),
            ),
            (
                "n_summaries fractional",
                Box::new(|b| put_f64(b, REC + 16, 0.5)),
            ),
            (
                "n_summaries 26 overflows the record",
                Box::new(|b| put_f64(b, REC + 16, 26.0)),
            ),
            (
                "start address 0",
                Box::new(|b| put_i32(b, summary_off(0) + 32, 0)),
            ),
            (
                "negative start address",
                Box::new(|b| put_i32(b, summary_off(0) + 32, -5)),
            ),
            (
                "negative end address",
                Box::new(|b| put_i32(b, summary_off(0) + 36, -5)),
            ),
            (
                "end address beyond the file",
                Box::new(|b| put_i32(b, summary_off(0) + 36, i32::MAX)),
            ),
            (
                "start address after end",
                Box::new(|b| put_i32(b, summary_off(0) + 32, i32::MAX)),
            ),
            (
                "epoch NaN",
                Box::new(|b| put_f64(b, summary_off(0), f64::NAN)),
            ),
            (
                "epoch infinite",
                Box::new(|b| put_f64(b, summary_off(0) + 8, f64::INFINITY)),
            ),
            (
                "epochs reversed",
                Box::new(|b| put_f64(b, summary_off(0) + 8, -1.0)),
            ),
        ];
        for (what, corrupt) in &cases {
            let mut img = one_seg();
            corrupt(&mut img);
            assert_invalid_format(SpkReader::from_bytes(&img), what);
        }
    }

    /// A truncated image: the summary address points past what is left.
    #[test]
    fn a_truncated_image_is_invalid_format() {
        let img = one_seg();
        for cut in [DATA_START, DATA_START + 8, img.len() - 8, img.len() - 1] {
            assert_invalid_format(SpkReader::from_bytes(&img[..cut]), "truncated image");
        }
    }

    /// Corruption of the Type 2 trailer and records passes the DAF parse, since
    /// the addresses are sound, and must be refused when a state is asked for.
    #[test]
    fn corrupt_type2_segments_are_errors_not_panics() {
        let len = one_seg().len();
        let t = len - 32; // init, intlen, rsize, n_records
        let cases: Vec<(&str, Box<dyn Fn(&mut Vec<u8>)>)> = vec![
            ("n_records 0", Box::new(move |b| put_f64(b, t + 24, 0.0))),
            (
                "n_records 1e9",
                Box::new(move |b| put_f64(b, t + 24, 1.0e9)),
            ),
            (
                "n_records NaN",
                Box::new(move |b| put_f64(b, t + 24, f64::NAN)),
            ),
            (
                "n_records negative",
                Box::new(move |b| put_f64(b, t + 24, -1.0)),
            ),
            (
                "n_records 11 overruns the data",
                Box::new(move |b| put_f64(b, t + 24, 11.0)),
            ),
            ("rsize 0", Box::new(move |b| put_f64(b, t + 16, 0.0))),
            ("rsize 1", Box::new(move |b| put_f64(b, t + 16, 1.0))),
            ("rsize 2", Box::new(move |b| put_f64(b, t + 16, 2.0))),
            (
                "rsize not 2 + 3n",
                Box::new(move |b| put_f64(b, t + 16, 10.0)),
            ),
            ("rsize 1e9", Box::new(move |b| put_f64(b, t + 16, 1.0e9))),
            ("rsize NaN", Box::new(move |b| put_f64(b, t + 16, f64::NAN))),
            ("intlen 0", Box::new(move |b| put_f64(b, t + 8, 0.0))),
            ("intlen NaN", Box::new(move |b| put_f64(b, t + 8, f64::NAN))),
            (
                "intlen negative",
                Box::new(move |b| put_f64(b, t + 8, -DAY)),
            ),
            ("init NaN", Box::new(move |b| put_f64(b, t, f64::NAN))),
            ("half-span 0", Box::new(|b| put_f64(b, DATA_START + 8, 0.0))),
            (
                "half-span NaN",
                Box::new(|b| put_f64(b, DATA_START + 8, f64::NAN)),
            ),
        ];
        for (what, corrupt) in &cases {
            let mut img = one_seg();
            corrupt(&mut img);
            let reader = SpkReader::from_bytes(&img)
                .unwrap_or_else(|e| panic!("{what}: the DAF parse should pass, got {e:?}"));
            // Inside the first record, which is where a zero half-span lives.
            let r = reader.compute_state(Body::Mars, jd_at(0.5 * DAY));
            assert!(
                matches!(r, Err(ComputeError::InvalidFormat { .. })),
                "{what}: expected InvalidFormat, got {r:?}"
            );
        }
    }

    /// `evaluate_type2` is public and `Spk2Meta`'s fields are public, so it
    /// must hold up against metadata that never went through
    /// `from_segment_data`.
    #[test]
    fn evaluate_type2_refuses_hand_built_bad_metadata() {
        let data = vec![0.0_f64; 16];
        for (n_records, rsize) in [(0, 11), (1, 0), (1, 1), (1, 2), (3, 11), (1, usize::MAX)] {
            let meta = Spk2Meta {
                init: 0.0,
                intlen: 10.0,
                rsize,
                n_records,
            };
            // Epoch 0 and the epoch at the very end both select a record.
            for epoch in [0.0, 5.0, 10.0 * n_records as f64] {
                let r = evaluate_type2(&data, &meta, epoch);
                assert!(r.is_err(), "n_records {n_records} rsize {rsize} at {epoch}");
            }
        }
    }

    /// A non-finite date is refused with `DateOutOfRange`, as an out-of-range
    /// one is; a NaN date used to pass the `<`/`>` guard and reach the series.
    #[test]
    fn non_finite_dates_are_refused() {
        let r = SpkReader::from_bytes(&one_seg()).unwrap();
        for jd in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                matches!(
                    r.compute_state(Body::Mars, jd),
                    Err(ComputeError::DateOutOfRange { .. })
                ),
                "jd {jd}"
            );
        }
        // An absent body is still reported as absent, finite date or not.
        assert!(matches!(
            r.compute_state(Body::Jupiter, f64::NAN),
            Err(ComputeError::BodyNotAvailable { .. })
        ));
    }

    fn two_mars_segments() -> Vec<u8> {
        image(&[
            Seg {
                target: MARS,
                init: 0.0,
                intlen: 10.0 * DAY,
                n_records: 10,
                value: 1000.0,
            },
            Seg {
                target: MARS,
                init: 120.0 * DAY,
                intlen: 10.0 * DAY,
                n_records: 10,
                value: 2000.0,
            },
        ])
    }

    /// A kernel with two segments for one body, covering different spans: the
    /// query is answered by the segment that covers it, not the first one
    /// listed.
    #[test]
    fn find_segment_chooses_the_segment_that_covers_the_epoch() {
        let r = SpkReader::from_bytes(&two_mars_segments()).unwrap();
        let x_at = |days: f64| {
            r.compute_state(Body::Mars, jd_at(days * DAY))
                .map(|s| s.position.x * AU_KM)
        };
        assert!((x_at(50.0).unwrap() - 1000.0).abs() < 1e-6, "first span");
        assert!((x_at(150.0).unwrap() - 2000.0).abs() < 1e-6, "second span");
        // Between the spans nothing covers the epoch, and the error carries
        // the union of the body's spans.
        match x_at(110.0) {
            Err(ComputeError::DateOutOfRange { min, max, .. }) => {
                assert!((min - J2000).abs() < 1e-9, "union start {min}");
                assert!((max - (J2000 + 220.0)).abs() < 1e-9, "union end {max}");
            }
            other => panic!("expected DateOutOfRange in the gap, got {other:?}"),
        }
    }

    /// Where segments overlap, the first in file order wins.
    #[test]
    fn find_segment_keeps_first_match_order_among_covering_segments() {
        let img = image(&[
            Seg {
                target: MARS,
                init: 0.0,
                intlen: 10.0 * DAY,
                n_records: 10,
                value: 1000.0,
            },
            Seg {
                target: MARS,
                init: 50.0 * DAY,
                intlen: 10.0 * DAY,
                n_records: 10,
                value: 2000.0,
            },
        ]);
        let r = SpkReader::from_bytes(&img).unwrap();
        let x_at = |days: f64| {
            r.compute_state(Body::Mars, jd_at(days * DAY))
                .unwrap()
                .position
                .x
                * AU_KM
        };
        // 75 days is covered by both; the first segment covers 0..=100.
        assert!((x_at(75.0) - 1000.0).abs() < 1e-6);
        // The first segment's last instant is still the first segment's.
        assert!((x_at(100.0) - 1000.0).abs() < 1e-6);
        // Past the first segment only the second covers.
        assert!((x_at(120.0) - 2000.0).abs() < 1e-6);
    }
}
