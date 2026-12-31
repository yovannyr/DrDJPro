//! Offline CPU Spleeter 4stems. Stream stereo 44.1 kHz f32le into the model.
//! Output frames contain L/R pairs for vocals, drums, bass and other, in order.
use crate::{
    ort_backend::{LocalFile, LocalRuntime},
    Threads,
};
use ort::{environment::Environment, session::Session, value::Tensor};
use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    fmt,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

mod segment;

const FFT: usize = 4096;
const HOP: usize = 1024;
const FRAMES: usize = 512;
const BINS: usize = 1024;
const LEFT: usize = 32 * HOP;
/// Maximum number of source frames emitted by one inference window.
pub const BLOCK: usize = 448 * HOP;
const WINDOW: usize = (FRAMES - 1) * HOP + FFT;
// Independent pins from G01_AUDIT_STATUS (g02_d4_stems and the Windows CPU
// runtime in g01_spec03_bpm_teilmessung). These identify bytes, not rights.
const MANIFEST: &str = "spleeter-4stems.manifest";
const REVIEW: &str = "spleeter-4stems.review";
const VERSION: &str = "drdj-spleeter-4stems-fp16-v1 486643021f18a4d057d282fff1d11b89a30e9887";
const ORT_VERSION: &str = "1.31.0.20261008.6.402979a";
const GRAPHS: [(&str, usize, &str); 4] = [
    (
        "vocals.fp16.onnx",
        19_714_141,
        "db47148ab1c52709ce694893f532c91abfe3edc4d46238939570e036a22878ca",
    ),
    (
        "drums.fp16.onnx",
        19_714_140,
        "7ae4002e5633634674f74dc3356d5875b0da894d59ce0f60e844bb8f9cb8aa92",
    ),
    (
        "bass.fp16.onnx",
        19_714_139,
        "ba4c4949a27222492cca49859901a873b4b71461dc48c7c5a51f93d31eb11f55",
    ),
    (
        "other.fp16.onnx",
        19_714_140,
        "3cc59116cb7195946ab9596d8ca25984d09c0f8a70db8cf85d063132f97bc61d",
    ),
];
type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;

struct Pins<'a> {
    graphs: [(&'static str, usize, &'a str); 4],
    target: (&'static str, &'static str),
    runtime: &'a str,
    reviewed_manifest: Option<&'a str>,
}

const SPLEETER: Pins<'static> = Pins {
    graphs: GRAPHS,
    target: ("windows", "x86_64"),
    runtime: "0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c",
    // Only the trusted build can pin a reviewed local Prepare grant. Neither
    // the installation nor a runtime environment setting can grant itself use.
    reviewed_manifest: option_env!("DRDJ_STEM_MANIFEST_SHA256"),
};

/// Reason a local installation cannot be used for offline preparation.
#[derive(Debug, PartialEq, Eq)]
pub enum ProbeError {
    Manifest,
    Version,
    Rights,
    Runtime,
    Graph(&'static str),
    Cancelled,
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Manifest => "Missing or invalid Spleeter installation manifest",
            Self::Version => "Unsupported Spleeter manifest or model version",
            Self::Rights => "No verified local Prepare grant for this Spleeter installation",
            Self::Runtime => "Missing, incompatible or modified Spleeter CPU runtime",
            Self::Graph(name) => return write!(f, "Missing or modified Spleeter graph: {name}"),
            Self::Cancelled => "separation cancelled",
        })
    }
}
impl Error for ProbeError {}

/// One worker's verified graph snapshots. Keep the CPU DLL read-locked until
/// ORT has opened it so a writer cannot replace it between probe and load.
pub struct VerifiedSpleeter {
    graphs: [Vec<u8>; 4],
    runtime: LocalRuntime,
}

fn probe_error(error: io::Error, failure: ProbeError) -> ProbeError {
    if error.kind() == io::ErrorKind::Interrupted {
        ProbeError::Cancelled
    } else {
        failure
    }
}

impl Pins<'_> {
    fn check_manifest<'a>(&self, text: &'a str) -> Result<&'a str, ProbeError> {
        let mut lines = text.lines();
        if lines.next() != Some(VERSION) {
            return Err(ProbeError::Version);
        }
        let mut grant = || {
            lines
                .next()
                .ok_or(ProbeError::Manifest)?
                .strip_suffix(" local-prepare")
                .ok_or(ProbeError::Rights)
        };
        for (name, size, hash) in self.graphs {
            if grant()? != format!("{name} {size} {hash}") {
                return Err(ProbeError::Manifest);
            }
        }
        let (os, arch) = self.target;
        let runtime = format!(
            "onnxruntime.dll {os}-{arch} cpu-api31 {ORT_VERSION} {}",
            self.runtime
        );
        if grant()? != runtime {
            return Err(ProbeError::Runtime);
        }
        let evidence = lines
            .next()
            .and_then(|line| line.strip_prefix("review-sha256 "))
            .ok_or(ProbeError::Rights)?;
        if lines.next().is_some()
            || self.reviewed_manifest
                != Some(format!("{:x}", Sha256::digest(text.as_bytes())).as_str())
        {
            return Err(ProbeError::Rights);
        }
        Ok(evidence)
    }

    fn probe(
        &self,
        dir: &Path,
        runtime: &Path,
        cancel: &impl Fn() -> bool,
    ) -> Result<VerifiedSpleeter, ProbeError> {
        if cancel() {
            return Err(ProbeError::Cancelled);
        }
        // Even a metadata lookup can follow a remote mount. Only inspect the
        // installation on the platform covered by the trusted runtime pin.
        if self.target != (std::env::consts::OS, std::env::consts::ARCH) {
            return Err(ProbeError::Runtime);
        }
        let mut text = String::new();
        LocalFile::open(&dir.join(MANIFEST), 4096)
            .and_then(|f| f.reader().read_to_string(&mut text))
            .map_err(|_| ProbeError::Manifest)?;
        let evidence = self.check_manifest(&text)?;
        let review = LocalFile::open(&dir.join(REVIEW), 1 << 20)
            .and_then(|file| file.sha256(cancel))
            .map_err(|e| probe_error(e, ProbeError::Rights))?;
        if review != evidence {
            return Err(ProbeError::Rights);
        }
        let runtime =
            LocalRuntime::open(runtime, cancel).map_err(|e| probe_error(e, ProbeError::Runtime))?;
        if !runtime.matches(self.runtime) {
            return Err(ProbeError::Runtime);
        }
        let mut graphs: [Vec<u8>; 4] = Default::default();
        for (bytes, (name, size, hash)) in graphs.iter_mut().zip(self.graphs) {
            if cancel() {
                return Err(ProbeError::Cancelled);
            }
            let file = LocalFile::open(&dir.join(name), size as u64)
                .map_err(|_| ProbeError::Graph(name))?;
            bytes.reserve_exact(size + 1);
            file.reader()
                .read_to_end(bytes)
                .map_err(|_| ProbeError::Graph(name))?;
            if bytes.len() != size || format!("{:x}", Sha256::digest(bytes)) != hash {
                return Err(ProbeError::Graph(name));
            }
        }
        Ok(VerifiedSpleeter { graphs, runtime })
    }
}

/// Single-threaded graphs and preplanned transforms, owned by one import worker.
pub struct Separator {
    sessions: Vec<Session>,
    _environment: Environment,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    hann: Vec<f32>,
}
impl Separator {
    /// Validate the complete local Prepare installation without starting ORT.
    pub fn probe(
        dir: &Path,
        runtime: &Path,
        cancel: impl Fn() -> bool,
    ) -> Result<VerifiedSpleeter, ProbeError> {
        SPLEETER.probe(dir, runtime, &cancel)
    }

    /// Load only a fully verified installation, including for direct callers.
    pub fn load(dir: &Path, runtime: &Path) -> Result<Self> {
        Self::from_verified(Self::probe(dir, runtime, || false)?, || false)
    }

    /// Consume the exact bytes verified by the probe, without reopening graphs.
    pub fn from_verified(verified: VerifiedSpleeter, cancel: impl Fn() -> bool) -> Result<Self> {
        let mut sessions = Vec::with_capacity(4);
        let mut environment = None;
        for bytes in verified.graphs {
            if cancel() {
                return Err(ProbeError::Cancelled.into());
            }
            let (builder, env) = verified.runtime.builder(Threads::new(1)?)?;
            sessions.push(
                builder
                    .with_intra_op_spinning(false)?
                    .with_inter_op_spinning(false)?
                    .commit_from_memory(&bytes)?,
            );
            environment = Some(env);
        }
        let mut planner = FftPlanner::new();
        Ok(Self {
            sessions,
            _environment: environment.expect("four graphs"),
            forward: planner.plan_fft_forward(FFT),
            inverse: planner.plan_fft_inverse(FFT),
            hann: (0..FFT)
                .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos())
                .collect(),
        })
    }

    /// Discard the context margins on each model window. Weighted overlap-add
    /// reconstructs the center under the periodic Hann window. No track-sized PCM.
    pub fn stream(
        &mut self,
        mut pcm: impl Read,
        mut emit: impl FnMut(&[[f32; 8]]) -> Result<()>,
        cancelled: impl Fn() -> bool,
    ) -> Result<()> {
        let mut bytes = vec![0; LEFT * 8];
        loop {
            if cancelled() {
                return Err("separation cancelled".into());
            }
            let need = WINDOW * 8 - bytes.len();
            (&mut pcm).take(need as u64).read_to_end(&mut bytes)?;
            if !bytes.len().is_multiple_of(8) {
                return Err("partial stereo PCM frame".into());
            }
            let available = bytes.len() / 8 - LEFT;
            if available == 0 {
                break;
            }
            let count = available.min(BLOCK);
            let block = self.window(&bytes, count, &cancelled)?;
            emit(&block)?;
            if available <= BLOCK {
                break;
            }
            bytes.drain(..BLOCK * 8);
        }
        Ok(())
    }

    fn window(
        &mut self,
        bytes: &[u8],
        count: usize,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Vec<[f32; 8]>> {
        let mut pcm = Vec::with_capacity(WINDOW * 2);
        for raw in bytes.as_chunks::<4>().0 {
            let sample = f32::from_le_bytes(*raw);
            if !sample.is_finite() {
                return Err("non-finite PCM".into());
            }
            pcm.push(sample);
        }
        pcm.resize(WINDOW * 2, 0.);
        let mut spec = Vec::with_capacity(2 * FRAMES * (FFT / 2 + 1));
        let mut mags = Vec::with_capacity(2 * FRAMES * BINS);
        let mut frame = vec![Complex32::default(); FFT];
        let mut scratch = vec![
            Complex32::default();
            self.forward
                .get_inplace_scratch_len()
                .max(self.inverse.get_inplace_scratch_len())
        ];
        for channel in 0..2 {
            for t in 0..FRAMES {
                for (i, x) in frame.iter_mut().enumerate() {
                    *x = Complex32::new(pcm[(t * HOP + i) * 2 + channel] * self.hann[i], 0.);
                }
                self.forward.process_with_scratch(&mut frame, &mut scratch);
                spec.extend_from_slice(&frame[..=FFT / 2]);
                mags.extend(frame[..BINS].iter().map(|c| c.norm()));
            }
        }
        let mut total = vec![1e-10f32; mags.len()];
        let input = Tensor::from_array(([2usize, 1, FRAMES, BINS], mags))?;
        let mut powers = Vec::new();
        for session in &mut self.sessions {
            if cancelled() {
                return Err("separation cancelled".into());
            }
            let output = session.run(ort::inputs![&input])?;
            let (shape, y) = output[0].try_extract_tensor::<f32>()?;
            if shape.as_ref() != [2, 1, 512, 1024] || y.iter().any(|v| !v.is_finite()) {
                return Err("invalid stem estimate".into());
            }
            let power: Vec<_> = y.iter().map(|v| v * v).collect();
            for (sum, p) in total.iter_mut().zip(&power) {
                *sum += p;
            }
            powers.push(power);
        }
        let mut result = vec![[0.; 8]; count];
        for (stem, power) in powers.into_iter().enumerate() {
            for (n, (spectrum, est)) in spec
                .as_chunks::<{ FFT / 2 + 1 }>()
                .0
                .iter()
                .zip(power.as_chunks::<BINS>().0.iter())
                .enumerate()
            {
                let channel = n / FRAMES;
                let offset = (n % FRAMES) * HOP;
                if offset + FFT <= LEFT || offset >= LEFT + count {
                    continue;
                }
                let mut mean = 0.;
                for k in 0..BINS {
                    let mask = (est[k] + 2.5e-11) / total[n * BINS + k];
                    mean += mask;
                    frame[k] = spectrum[k] * mask;
                }
                for k in BINS..=FFT / 2 {
                    frame[k] = spectrum[k] * (mean / BINS as f32);
                }
                for k in 1..FFT / 2 {
                    frame[FFT - k] = frame[k].conj();
                }
                self.inverse.process_with_scratch(&mut frame, &mut scratch);
                for i in LEFT.saturating_sub(offset)..FFT.min(LEFT + count - offset) {
                    // Four overlapping periodic Hann windows sum to 1.5 in power.
                    result[offset + i - LEFT][2 * stem + channel] +=
                        frame[i].re * self.hann[i] / (1.5 * FFT as f32);
                }
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    // Exercise the real disk probe with small, distinct payloads. The fixture
    // trust root is private to these tests and the DLL must never be executed.
    fn installation(test: impl FnOnce(&Path, &Path, Pins<'_>, &str)) {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("local").join("models");
        fs::create_dir_all(&directory).unwrap();
        let dir = directory.as_path();
        let runtime = dir.join("onnxruntime.dll");
        fs::write(&runtime, b"test runtime").unwrap();
        fs::write(dir.join(REVIEW), b"test review").unwrap();
        let digest = |data: &str| format!("{:x}", Sha256::digest(data.as_bytes()));
        let runtime_hash = digest("test runtime");
        let hashes = GRAPHS.map(|(name, ..)| digest(name));
        let mut manifest = format!("{VERSION}\n");
        let graphs = std::array::from_fn(|i| {
            let name = GRAPHS[i].0;
            fs::write(dir.join(name), name).unwrap();
            let hash = hashes[i].as_str();
            manifest.push_str(&format!("{name} {} {hash} local-prepare\n", name.len()));
            (name, name.len(), hash)
        });
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        manifest.push_str(&format!(
            "onnxruntime.dll {os}-{arch} cpu-api31 {ORT_VERSION} {runtime_hash} local-prepare\nreview-sha256 {}\n",
            digest("test review")
        ));
        fs::write(dir.join(MANIFEST), &manifest).unwrap();
        let approved = digest(&manifest);
        let pins = Pins {
            graphs,
            target: (os, arch),
            runtime: &runtime_hash,
            reviewed_manifest: Some(&approved),
        };
        test(dir, &runtime, pins, &manifest);
    }

    #[cfg(windows)]
    #[test]
    fn probe_rejects_redirected_ancestors_before_manifest_or_runtime_lookup() {
        installation(|dir, runtime, pins, _| {
            // A junction is a real directory reparse point and needs neither
            // symlink privileges nor a connection to a remote share.
            let root = dir.parent().unwrap().parent().unwrap();
            let result = std::process::Command::new("cmd.exe")
                .current_dir(root)
                .args(["/d", "/c", "mklink", "/J", "redirect", "local"])
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            let via = root.join("redirect").join("models");
            assert_eq!(fs::canonicalize(&via).unwrap(), dir.canonicalize().unwrap());
            assert!(pins.probe(dir, runtime, &|| false).is_ok());
            assert_eq!(
                pins.probe(&via, runtime, &|| false).err(),
                Some(ProbeError::Manifest)
            );
            assert_eq!(
                pins.probe(dir, &via.join("onnxruntime.dll"), &|| false)
                    .err(),
                Some(ProbeError::Runtime)
            );
            fs::remove_dir(root.join("redirect")).unwrap();
        });
    }

    #[cfg(windows)]
    #[test]
    fn import_runtime_is_bound_to_first_load_even_after_same_path_replacement() {
        use crate::{ort_backend, InferenceError};
        use std::env;

        if !ort_backend::in_runtime_child(
            "stem_tracking::tests::import_runtime_is_bound_to_first_load_even_after_same_path_replacement",
        ) {
            return;
        }

        installation(|dir, runtime, pins, _| {
            // Prove the synthetic installation passes in a fresh process.
            // Release its file lock before simulating an earlier import.
            let graphs = pins.probe(dir, runtime, &|| false).unwrap().graphs;
            let fixture = fs::read(env::var_os("DRDJ_ML_FIXTURE").unwrap()).unwrap();
            let dll = fs::read(env::var_os("DRDJ_ORT_LIBRARY").unwrap()).unwrap();
            fs::write(runtime, &dll).unwrap();
            let threads = Threads::new(1).unwrap();
            let mut import = ort_backend::load_bytes(&fixture, threads, Some(runtime)).unwrap();
            let original_path = runtime.canonicalize().unwrap();
            let hash = format!("{:x}", Sha256::digest(&dll));
            // Import expanded the temp path. Probe the original spelling as
            // supplied by Windows (possibly an 8.3 user directory), then both
            // checks must reject even a byte-identical copy at the long name.
            let same = LocalRuntime::open(runtime, &|| false).unwrap();
            assert!(same.matches(&hash));
            drop(same.builder(threads).unwrap());
            drop(same);

            // Rename the mapped image, never modify the Factory installation.
            fs::rename(runtime, dir.join("loaded.dll")).unwrap();
            fs::write(&original_path, &dll).unwrap();
            let copy = LocalRuntime::open(&original_path, &|| false).unwrap();
            assert!(!copy.matches(&hash));
            assert!(matches!(
                copy.builder(threads),
                Err(InferenceError::RuntimeConflict)
            ));
            drop(copy);

            // The original synthetic manifest now matches every file on disk.
            fs::write(runtime, b"test runtime").unwrap();
            assert_eq!(runtime.canonicalize().unwrap(), original_path);
            assert_eq!(
                pins.probe(dir, runtime, &|| false).err(),
                Some(ProbeError::Runtime)
            );

            // Exercise the second check independently of the preflight.
            let replacement = VerifiedSpleeter {
                graphs,
                runtime: LocalRuntime::open(runtime, &|| false).unwrap(),
            };
            let error = Separator::from_verified(replacement, || false)
                .err()
                .unwrap();
            assert_eq!(error.downcast_ref(), Some(&InferenceError::RuntimeConflict));
            assert_eq!(
                import.infer(&[0.; crate::INPUT_LEN]).unwrap().len(),
                crate::OUTPUT_LEN
            );
        });
    }

    #[test]
    fn offline_model_update_rechecks_the_review_and_allows_separate_removal() {
        installation(|original, runtime, old, manifest| {
            let root = original.parent().unwrap();
            let next = root.join("candidate");
            fs::create_dir(&next).unwrap();
            let dll = next.join("onnxruntime.dll");
            let check = |pins: &Pins<'_>| pins.probe(&next, &dll, &|| false).err();
            let previous = || old.probe(original, runtime, &|| false).err();
            assert_eq!(previous(), None);
            assert_eq!(check(&old), Some(ProbeError::Manifest));

            // A new local review for the same model requires its own trusted build.
            let evidence = b"second synthetic review";
            let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
            let updated = manifest.replace(&hash(b"test review"), &hash(evidence));
            let reviewed = hash(updated.as_bytes());
            let new = Pins {
                reviewed_manifest: Some(&reviewed),
                ..old
            };
            fs::write(next.join(MANIFEST), updated).unwrap();
            fs::copy(original.join(REVIEW), next.join(REVIEW)).unwrap();
            assert_eq!(check(&new), Some(ProbeError::Rights));
            fs::write(next.join(REVIEW), evidence).unwrap();
            assert_eq!(check(&new), Some(ProbeError::Runtime));
            fs::copy(runtime, &dll).unwrap();
            for (name, ..) in new.graphs {
                assert_eq!(check(&new), Some(ProbeError::Graph(name)));
                fs::copy(original.join(name), next.join(name)).unwrap();
            }
            assert_eq!(check(&new), None);
            assert_eq!(check(&old), Some(ProbeError::Rights));
            assert_eq!(
                new.probe(original, runtime, &|| false).err(),
                Some(ProbeError::Rights)
            );

            // An update must not overwrite the previous installation. Simulate
            // closing the app and removing only the candidate's known files.
            let (name, size, _) = new.graphs[1];
            fs::write(next.join(name), vec![0; size]).unwrap();
            assert_eq!(check(&new), Some(ProbeError::Graph(name)));
            assert_eq!(previous(), None);
            let unrelated = next.join("notes.txt");
            fs::write(&unrelated, b"keep").unwrap();
            for leaf in [MANIFEST, REVIEW, "onnxruntime.dll"]
                .into_iter()
                .chain(new.graphs.map(|g| g.0))
            {
                fs::remove_file(next.join(leaf)).unwrap();
            }
            assert_eq!(check(&new), Some(ProbeError::Manifest));
            assert_eq!(fs::read(unrelated).unwrap(), b"keep");
            assert_eq!(previous(), None);
        });
    }

    #[test]
    fn probe_checks_all_four_graphs_and_keeps_only_verified_bytes() {
        installation(|dir, runtime, pins, _| {
            let verified = pins.probe(dir, runtime, &|| false).unwrap();
            assert_eq!(verified.graphs.len(), 4);
            for (i, (name, size, _)) in pins.graphs.into_iter().enumerate() {
                let path = dir.join(name);
                fs::write(&path, vec![0; size]).unwrap();
                assert_eq!(verified.graphs[i], name.as_bytes());
                assert_eq!(
                    pins.probe(dir, runtime, &|| false).err(),
                    Some(ProbeError::Graph(name))
                );
                fs::remove_file(&path).unwrap();
                assert_eq!(
                    pins.probe(dir, runtime, &|| false).err(),
                    Some(ProbeError::Graph(name))
                );
                fs::write(path, name).unwrap();
            }
            #[cfg(windows)]
            assert!(fs::write(runtime, b"replacement").is_err());
            let err = Separator::from_verified(verified, || true).err().unwrap();
            assert_eq!(err.downcast_ref(), Some(&ProbeError::Cancelled));
        });
    }

    #[test]
    fn even_a_pinned_manifest_must_match_version_roles_runtime_and_use() {
        use ProbeError::{Manifest, Rights, Runtime, Version};
        installation(|dir, runtime, pins, manifest| {
            let target = format!("{}-{}", pins.target.0, pins.target.1);
            for (invalid, expected) in [
                (manifest.replace("-v1 ", "-v2 "), Version),
                (manifest.replace("48664302", "48664303"), Version),
                (manifest.replace("bass.fp16", "drums.fp16"), Manifest),
                (
                    manifest.replace(pins.graphs[3].2, pins.graphs[0].2),
                    Manifest,
                ),
                (manifest.replace(ORT_VERSION, "1.30.0"), Runtime),
                (manifest.replace(&target, "unsupported-cpu"), Runtime),
                (manifest.replace("cpu-api31", "cpu-api30"), Runtime),
                (manifest.replace(pins.runtime, pins.graphs[0].2), Runtime),
                (manifest.replacen("local-prepare", "denied", 1), Rights),
                (
                    manifest.replace(" local-prepare\nreview-", "\nreview-"),
                    Rights,
                ),
                (format!("{manifest}live\n"), Rights),
            ] {
                fs::write(dir.join(MANIFEST), &invalid).unwrap();
                let digest = format!("{:x}", Sha256::digest(invalid.as_bytes()));
                let repinned = Pins {
                    reviewed_manifest: Some(&digest),
                    ..pins
                };
                assert_eq!(
                    repinned.probe(dir, runtime, &|| false).err(),
                    Some(expected),
                    "{invalid}"
                );
            }
        });
    }

    #[test]
    fn local_files_cannot_authorize_themselves_or_replace_review_evidence() {
        installation(|dir, runtime, mut pins, manifest| {
            let probe = || pins.probe(dir, runtime, &|| false).err();
            fs::write(dir.join(MANIFEST), manifest.trim_end()).unwrap();
            assert_eq!(probe(), Some(ProbeError::Rights));
            fs::write(dir.join(MANIFEST), manifest).unwrap();
            fs::write(dir.join(REVIEW), b"fake review").unwrap();
            assert_eq!(probe(), Some(ProbeError::Rights));
            fs::remove_file(dir.join(REVIEW)).unwrap();
            assert_eq!(probe(), Some(ProbeError::Rights));
            fs::write(dir.join(REVIEW), b"test review").unwrap();
            pins.reviewed_manifest = None;
            assert_eq!(
                pins.probe(dir, runtime, &|| false).err(),
                Some(ProbeError::Rights)
            );
            fs::remove_file(dir.join(MANIFEST)).unwrap();
            let err = Separator::load(dir, runtime).err().unwrap();
            let expected = if cfg!(all(windows, target_arch = "x86_64")) {
                ProbeError::Manifest
            } else {
                ProbeError::Runtime
            };
            assert_eq!(err.downcast_ref(), Some(&expected));
        });
    }

    #[test]
    fn unsupported_platform_is_rejected_before_manifest_lookup() {
        installation(|dir, runtime, pins, _| {
            let wrong_target = Pins {
                target: ("unsupported", "cpu"),
                ..pins
            };
            // A lookup would fail with Manifest, and parsing would fail with
            // Version. Exercise both cases even on a Windows x64 test host.
            let check = |expected| {
                assert_eq!(pins.probe(dir, runtime, &|| false).err(), Some(expected));
                assert_eq!(
                    wrong_target.probe(dir, runtime, &|| false).err(),
                    Some(ProbeError::Runtime)
                );
            };
            fs::remove_file(dir.join(MANIFEST)).unwrap();
            check(ProbeError::Manifest);
            fs::write(dir.join(MANIFEST), b"unknown-version").unwrap();
            check(ProbeError::Version);
        });
    }

    #[test]
    fn probe_rejects_corrupt_or_absent_runtime_before_loading() {
        installation(|dir, runtime, pins, _| {
            let probe = || pins.probe(dir, runtime, &|| false).err();
            fs::write(runtime, b"fake runtime").unwrap();
            assert_eq!(probe(), Some(ProbeError::Runtime));
            fs::remove_file(runtime).unwrap();
            assert_eq!(probe(), Some(ProbeError::Runtime));
        });
    }
}
