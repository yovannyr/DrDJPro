//! Worker-only read access to a growing local preparation. No package key,
//! manifest, path or binding is available through this type. Only the producer
//! can extend the authenticated prefix. Keep one read handle per lane and
//! close them under the same lock as the Windows directory rename.
use super::{filename, pages::read_page, Result, BLOCK, MAX_FRAMES};
use crate::prepared_stems::{open_input, CacheLease};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

struct Prefix {
    root: PathBuf,
    files: Option<[File; 4]>,
    digests: Vec<[u8; 32]>,
    frames: usize,
    revoked: bool,
    lease: Option<CacheLease>,
}

pub(super) struct Producer {
    prefix: Arc<Mutex<Prefix>>,
    expected: usize,
}

/// In-process, transient preview of the deck's own preparation. Worker only.
/// A preview is never a cache hit or proof of a complete package.
pub struct ProgressivePages {
    prefix: Arc<Mutex<Prefix>>,
    buffer: Vec<u8>,
    samples: Vec<[f32; 8]>,
}

fn lock(state: &Mutex<Prefix>) -> Result<MutexGuard<'_, Prefix>> {
    let guard = state.lock().map_err(|_| "Stem preview unavailable")?;
    if guard.revoked {
        return Err("Stem preview cancelled".into());
    }
    Ok(guard)
}

impl Producer {
    pub(super) fn start(root: &Path, frames: u64) -> Result<(Self, ProgressivePages)> {
        if !(1..=MAX_FRAMES).contains(&frames) {
            return Err("Invalid stem preview length".into());
        }
        let expected = frames as usize;
        let mut digests = Vec::new();
        digests.try_reserve_exact(expected.div_ceil(BLOCK))?;
        let prefix = Arc::new(Mutex::new(Prefix {
            root: root.to_owned(),
            files: None,
            digests,
            frames: 0,
            revoked: false,
            lease: None,
        }));
        let reader = ProgressivePages {
            prefix: prefix.clone(),
            buffer: vec![0; BLOCK * 8],
            samples: vec![[0.; 8]; BLOCK],
        };
        Ok((Self { prefix, expected }, reader))
    }

    pub(super) fn append(&self, n: usize, hash: [u8; 32]) -> Result<()> {
        let mut prefix = lock(&self.prefix)?;
        // Separator::stream emits a multiple of BLOCK except at EOF.
        if n == 0 || n != (self.expected - prefix.frames).min(BLOCK) {
            return Err("Stem preview does not match the deck clock".into());
        }
        prefix.digests.push(hash);
        prefix.frames += n;
        Ok(())
    }

    pub(super) fn rename(&self, source: &Path, target: &Path) -> Result<()> {
        let mut prefix = lock(&self.prefix)?;
        if prefix.frames != self.expected {
            return Err("Incomplete stem preview".into());
        }
        prefix.files = None;
        fs::rename(source, target)?;
        prefix.root = target.to_owned();
        Ok(())
    }

    pub(super) fn pin(&self, lease: CacheLease) -> Result<()> {
        lock(&self.prefix)?.lease = Some(lease);
        Ok(())
    }

    pub(super) fn revoke(&self) {
        let mut state = self.prefix.lock().unwrap_or_else(|e| e.into_inner());
        state.revoked = true;
        state.files = None;
        state.lease = None;
    }
}

impl ProgressivePages {
    /// Number of independently readable pages. An aborted writer invalidates
    /// the entire prefix, even if an earlier page was already requested.
    pub fn available(&self) -> Result<usize> {
        Ok(lock(&self.prefix)?.digests.len())
    }

    /// Check all lanes against the writer's digest, never one from disk.
    /// No waiting for future inference. An absent page is not silence.
    pub fn load(&mut self, page: usize) -> Result<Option<&[[f32; 8]]>> {
        let mut prefix = lock(&self.prefix)?;
        let Some(&digest) = prefix.digests.get(page) else {
            return Ok(None);
        };
        let count = (prefix.frames - page * BLOCK).min(BLOCK);
        if prefix.files.is_none() {
            let [a, b, c, d] = [0, 1, 2, 3].map(|i| open_input(&prefix.root.join(filename(i))));
            prefix.files = Some([a?, b?, c?, d?]);
        }
        let files = prefix.files.as_mut().ok_or("Missing stem preview")?;
        read_page(
            files,
            page,
            count,
            digest,
            &mut self.buffer,
            &mut self.samples,
        )?;
        Ok(Some(&self.samples[..count]))
    }
}
