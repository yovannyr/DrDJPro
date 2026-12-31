//! Random access to previously validated v4 data. This type stays on a worker.
//! The audio callback never owns a File or calls any method on this reader.
use super::{Bundle, BLOCK};
use crate::prepared_stems::{CacheLease, Data, PreparedStems, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

/// Frames per page on the common four-stem source clock.
pub const PAGE_FRAMES: usize = BLOCK;

/// A verified snapshot and per-page digests derived from the exact same bytes
/// as the four full payload hashes. No hash is accepted from portable metadata.
pub struct DeckPages {
    bundle: Box<Bundle>,
    _lease: CacheLease,
    digests: Vec<[u8; 32]>,
    buffer: Vec<u8>,
    samples: Vec<[f32; 8]>,
}

impl PreparedStems {
    /// Packed PCM16 needs sequential decompression and retains its bounded reader.
    pub fn paged(&self) -> bool {
        matches!(self.data, Data::Planar(..))
    }

    /// Build the checked seek table during the existing waveform statistics pass.
    /// No consumer may publish samples before this returns successfully.
    pub fn deck_pages(
        self,
        cancel: &dyn Fn() -> bool,
        mut analyze: impl FnMut(&[[f32; 8]]),
    ) -> Result<DeckPages> {
        let Data::Planar(mut bundle, lease) = self.data else {
            return Err("Packed stems require sequential decode".into());
        };
        let mut digests = Vec::new();
        digests.try_reserve_exact((self.frames as usize).div_ceil(BLOCK))?;
        bundle.scan(
            cancel,
            |block| {
                analyze(block);
                Ok(())
            },
            Some(&mut digests),
        )?;
        Ok(DeckPages::new(bundle, lease, digests))
    }
}

impl DeckPages {
    pub(super) fn new(bundle: Box<Bundle>, lease: CacheLease, digests: Vec<[u8; 32]>) -> Self {
        Self {
            bundle,
            _lease: lease,
            digests,
            buffer: vec![0; BLOCK * 8],
            samples: vec![[0.; 8]; BLOCK],
        }
    }

    /// Number of pages including a possibly short last page.
    pub fn count(&self) -> usize {
        self.digests.len()
    }

    /// Verify all four lanes before making any sample available to the caller.
    /// The open snapshot, rather than a path lookup, fixes file identity on seek.
    pub fn load(&mut self, page: usize) -> Result<&[[f32; 8]]> {
        let expected = self.digests.get(page).ok_or("Outside prepared stems")?;
        let start = page * BLOCK;
        let n = (self.bundle.manifest.frames as usize - start).min(BLOCK);
        read_page(
            &mut self.bundle.files,
            page,
            n,
            *expected,
            &mut self.buffer,
            &mut self.samples,
        )?;
        Ok(&self.samples[..n])
    }
}

pub(super) fn read_page(
    files: &mut [std::fs::File; 4],
    page: usize,
    n: usize,
    expected: [u8; 32],
    buffer: &mut [u8],
    samples: &mut [[f32; 8]],
) -> Result<()> {
    let start = page * BLOCK;
    let mut digest = Sha256::new();
    let data = &mut buffer[..n * 8];
    for (i, file) in files.iter_mut().enumerate() {
        file.seek(SeekFrom::Start((start * 8) as u64))?;
        file.read_exact(data)?;
        digest.update(&*data);
        super::decode(i, data, &mut samples[..n])?;
    }
    if <[u8; 32]>::from(digest.finalize()) != expected {
        return Err("Stem page changed after validation".into());
    }
    Ok(())
}
