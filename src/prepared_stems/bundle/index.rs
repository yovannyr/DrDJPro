//! Derived local seek indexes for fully inspected lossless sets. An incoming
//! portable manifest never supplies an index. Every page is still verified
//! against the local digests before its first sample reaches the deck.
use super::{Bundle, DeckPages, BLOCK};
use crate::prepared_stems::{
    CacheLease, PackageKey, Result, StemIdentity, StemProfile, StemSnapshot,
};
use sha2::{Digest, Sha256};
use std::path::Path;

mod quality;

/// Summary values for the control-plane plots and correlation display.
pub struct DeckLevels {
    pub peaks: [[f32; 192]; 4],
    pub db: [f32; 4],
    pub clipped: [f32; 4],
    pub similar: [Option<u8>; 4],
}

/// Worker-side accumulation shared by the sequential and paged readers.
#[derive(Default)]
pub struct Meter {
    peaks: Vec<[f32; 192]>,
    sum: [f64; 4],
    clipped: [u64; 4],
    similarity: quality::Similarity,
    position: u64,
    frames: u64,
}

impl Meter {
    /// One pass over a validated recording with the declared frame count.
    pub fn new(frames: u64) -> Self {
        Self {
            peaks: vec![[0.; 192]; 4],
            frames,
            ..Self::default()
        }
    }

    /// Accumulate one complete stereo frame across all four stems.
    pub fn observe(&mut self, frame: &[f32; 8]) {
        if self.position >= self.frames {
            self.position = self.position.saturating_add(1);
            return;
        }
        if self.position.is_multiple_of(16) {
            self.similarity
                .observe(&frame.map(|x| (x * 32768.).round() as i16));
        }
        let bin = (self.position * 192 / self.frames) as usize;
        for i in 0..4 {
            for &f in &frame[i * 2..i * 2 + 2] {
                self.peaks[i][bin] = self.peaks[i][bin].max(f.abs());
                self.sum[i] += f64::from(f) * f64::from(f);
                self.clipped[i] += u64::from(f >= 32767. / 32768. || f <= -1.);
            }
        }
        self.position += 1;
    }

    /// Require exact duration before publishing the summary.
    pub fn finish(self) -> Result<DeckLevels> {
        if self.frames == 0 || self.position != self.frames {
            return Err("Incomplete prepared track".into());
        }
        let n = self.frames;
        Ok(DeckLevels {
            peaks: self.peaks.try_into().map_err(|_| "Invalid peak count")?,
            db: self
                .sum
                .map(|s| (10. * (s / (2. * n as f64)).max(1e-12).log10()) as f32),
            clipped: self.clipped.map(|c| 100. * c as f32 / (2. * n as f32)),
            similar: self.similarity.finish(),
        })
    }
}

/// Encoded local proof, intended solely for the destination library.
pub struct DeckIndex {
    pub media: [u8; 32],
    pub bytes: Vec<u8>,
}

const MAGIC: &[u8; 8] = b"DRDJPG01";

fn header(bundle: &Bundle, snapshot: StemSnapshot) -> Result<Vec<u8>> {
    let mut bytes = Vec::from(*MAGIC);
    bytes.extend_from_slice(&snapshot.checksum);
    for f in &bundle.files {
        let m = f.metadata()?;
        if m.len() != bundle.manifest.frames * 8 {
            return Err("Invalid stem length".into());
        }
        bytes.extend_from_slice(
            &m.modified()?
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
                .to_le_bytes(),
        );
    }
    Ok(bytes)
}

impl DeckIndex {
    pub(in crate::prepared_stems) fn build(
        root: &Path,
        identity: StemIdentity,
        expected: [u8; 32],
        pending: bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let (_, _, _, index) =
            Bundle::inspect_at(root, identity, cancel, pending, |bundle, snapshot| {
                if snapshot.checksum != expected {
                    return Err("Stem manifest changed".into());
                }
                let mut bytes = header(bundle, snapshot)?;
                let mut meter = Meter::new(bundle.manifest.frames);
                let mut pages = Vec::new();
                bundle.scan(
                    cancel,
                    |block| {
                        for frame in block {
                            meter.observe(frame);
                        }
                        Ok(())
                    },
                    Some(&mut pages),
                )?;
                if bytes != header(bundle, snapshot)? {
                    return Err("Stems changed during inspection".into());
                }
                let summary = meter.finish()?;
                for value in summary
                    .peaks
                    .iter()
                    .flatten()
                    .chain(&summary.db)
                    .chain(&summary.clipped)
                {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                bytes.extend(summary.similar.map(|s| s.unwrap_or(255)));
                bytes.extend_from_slice(pages.as_flattened());
                let check = Sha256::digest(&bytes);
                bytes.extend_from_slice(&check);
                Ok(Self {
                    media: identity.media_sha256,
                    bytes,
                })
            })?;
        Ok(index)
    }
}

/// The same reader and immutable snapshot as a complete synchronous open.
/// Startup uses the verified local index instead of scanning the whole set.
pub struct IndexedDeck {
    pub pages: DeckPages,
    pub lease: CacheLease,
    pub snapshot: StemSnapshot,
    pub frames: u64,
    pub levels: DeckLevels,
}

impl IndexedDeck {
    /// Only call with a record from the local catalog. Stale or damaged
    /// metadata is a cache miss. Never skip the per-page digest check.
    pub fn open(
        cache: &Path,
        media: [u8; 32],
        index: &[u8],
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let root = super::path(cache, &media);
        let identity = StemIdentity {
            media_sha256: media,
            key: PackageKey::Versioned(StemProfile::LOSSLESS.package_key(&media)),
        };
        let (bundle, lease, snapshot, (digests, levels)) =
            Bundle::inspect_at(&root, identity, cancel, false, |bundle, snapshot| {
                let prefix = header(bundle, snapshot)?;
                let count = (bundle.manifest.frames as usize).div_ceil(BLOCK);
                const LEVELS: usize = (4 * 192 + 8) * 4;
                if index.len() != prefix.len() + LEVELS + 4 + count * 32 + 32
                    || !index.starts_with(&prefix)
                {
                    return Err("Missing or stale deck index".into());
                }
                let (body, hash) = index.split_at(index.len() - 32);
                if &Sha256::digest(body)[..] != hash {
                    return Err("Invalid deck index".into());
                }
                let (meters, rest) = body[prefix.len()..].split_at(LEVELS);
                let mut levels = DeckLevels {
                    peaks: [[0.; 192]; 4],
                    db: [0.; 4],
                    clipped: [0.; 4],
                    similar: [None; 4],
                };
                for (dst, chunk) in levels
                    .peaks
                    .iter_mut()
                    .flatten()
                    .chain(&mut levels.db)
                    .chain(&mut levels.clipped)
                    .zip(meters.as_chunks::<4>().0)
                {
                    *dst = f32::from_le_bytes(*chunk);
                    if !dst.is_finite() {
                        return Err("Invalid deck levels".into());
                    }
                }
                for (dst, &v) in levels.similar.iter_mut().zip(rest) {
                    *dst = match v {
                        0..=100 => Some(v),
                        255 => None,
                        _ => return Err("Invalid stem correlation".into()),
                    };
                }
                Ok((rest[4..].as_chunks::<32>().0.to_vec(), levels))
            })?;
        super::touch(&root);
        Ok(Self {
            levels,
            snapshot,
            frames: bundle.manifest.frames,
            lease: lease.clone(),
            pages: DeckPages::new(Box::new(bundle), lease, digests),
        })
    }
}
