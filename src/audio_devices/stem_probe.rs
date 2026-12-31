//! Explicit capability check. Neither the cache reader nor the audio path
//! discovers models. A fast diagnostic cannot establish release eligibility.
use crate::{output_preferences::OutputDeviceKey, playback::DualDeckEngine};
use drdjpro_ui_spike::prepared_stems::StemProfile;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Setup {
    device: Option<OutputDeviceKey>,
    pub rate: u32,
    format: Option<String>,
    pub frames: Option<u32>,
    pub decks: u8,
    jobs: u8,
    pair: u16,
    channels: u16,
    split: bool,
    errors: u64,
}

impl Setup {
    pub(crate) fn capture(engine: &DualDeckEngine) -> Self {
        let (frames, decks) = engine.stem_stream_config();
        Self {
            device: engine.output_device_key().cloned(),
            rate: engine.output_rate(),
            // Immutable for this engine. DeviceTest also checks Rc identity.
            format: engine.stem_sample_format().map(|f| f.to_string()),
            frames,
            decks,
            jobs: 1,
            channels: engine.output_channels(),
            pair: engine.output_pair(),
            split: engine.monitor_settings().split,
            errors: engine.output_error_reports(),
        }
    }

    /// The common UI-tick path only compares borrowed values.
    pub(crate) fn current(&self, engine: &DualDeckEngine) -> bool {
        !engine.output_failed()
            && self.errors == engine.output_error_reports()
            && self.device.as_ref() == engine.output_device_key()
            && (self.frames, self.decks) == engine.stem_stream_config()
            && self.rate == engine.output_rate()
            && self.pair == engine.output_pair()
            && self.channels == engine.output_channels()
            && self.split == engine.monitor_settings().split
    }
}

#[derive(Debug, Serialize)]
struct Hardware {
    os: Option<String>,
    cpu: Option<String>,
    simd: &'static str,
    workers: usize,
    ram_mib: Option<u64>,
    // Sorted installed audio/display drivers. Bind all candidates, since
    // CPAL does not expose a driver version for its selected endpoint.
    drivers: Vec<(String, String)>,
    graphics: Vec<(String, Option<u64>)>,
}

impl Hardware {
    fn detect() -> Self {
        let mut h = Self {
            os: None,
            cpu: None,
            simd: simd(),
            workers: std::thread::available_parallelism().map_or(0, usize::from),
            ram_mib: None,
            drivers: Vec::new(),
            graphics: Vec::new(),
        };
        #[cfg(target_os = "windows")]
        windows_inventory(&mut h);
        #[cfg(target_os = "linux")]
        {
            h.os = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok();
            h.cpu = std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| {
                s.lines()
                    .find(|line| line.starts_with("model name"))
                    .and_then(|line| line.split_once(':'))
                    .map(|(_, v)| v.trim().to_owned())
            });
            h.ram_mib = std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| {
                s.lines()
                    .find(|line| line.starts_with("MemTotal:"))?
                    .split_whitespace()
                    .nth(1)?
                    .parse::<u64>()
                    .ok()
                    .map(|kb| kb / 1024)
            });
        }
        #[cfg(target_os = "macos")]
        {
            let sysctl = |key: &str| {
                let out = std::process::Command::new("/usr/sbin/sysctl")
                    .args(["-n", key])
                    .output()
                    .ok()?;
                out.status
                    .success()
                    .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            };
            h.os = sysctl("kern.osversion");
            h.cpu = sysctl("machdep.cpu.brand_string");
            h.ram_mib = sysctl("hw.memsize")
                .and_then(|v| v.parse::<u64>().ok())
                .map(|b| b >> 20);
        }
        h
    }

    fn complete(&self) -> bool {
        self.os.as_ref().is_some_and(|s| !s.trim().is_empty())
            && self.cpu.as_ref().is_some_and(|s| !s.trim().is_empty())
            && self.workers > 0
            && self.ram_mib.is_some_and(|m| m > 0)
            && !self.graphics.is_empty()
            && self
                .graphics
                .iter()
                .all(|(g, v)| !g.is_empty() && v.is_some())
            && self
                .drivers
                .iter()
                .any(|(class, _)| class.starts_with("audio:"))
            && self
                .drivers
                .iter()
                .any(|(class, _)| class.starts_with("display:"))
            && self.drivers.iter().all(|(_, v)| !v.is_empty())
    }
}

fn simd() -> &'static str {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    {
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            return "avx2+fma";
        }
        if std::is_x86_feature_detected!("avx2") {
            return "avx2";
        }
        if std::is_x86_feature_detected!("avx") {
            return "avx";
        }
        if std::is_x86_feature_detected!("sse2") {
            return "sse2";
        }
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return "neon";
    }
    "scalar"
}

#[cfg(target_os = "windows")]
fn windows_inventory(h: &mut Hardware) {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_registry::LOCAL_MACHINE;
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: this initialized struct has the Windows ABI and its exact size.
    if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
        h.ram_mib = Some(memory.ullTotalPhys >> 20);
    }
    h.cpu = LOCAL_MACHINE
        .open(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .ok()
        .and_then(|k| k.get_string("ProcessorNameString").ok());
    if let Ok(key) = LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") {
        if let (Ok(build), Ok(update)) = (key.get_string("CurrentBuildNumber"), key.get_u32("UBR"))
        {
            h.os = Some(format!("{build}.{update}"));
        }
    }
    for (class, id) in [("audio", "4d36e96c"), ("display", "4d36e968")] {
        let path =
            format!(r"SYSTEM\CurrentControlSet\Control\Class\{{{id}-e325-11ce-bfc1-08002be10318}}");
        let Ok(group) = LOCAL_MACHINE.open(path) else {
            return;
        };
        let Ok(keys) = group.keys() else { return };
        for name in keys.filter(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())) {
            let Ok(key) = group.open(&name) else {
                h.drivers.clear();
                return;
            };
            let desc = key.get_string("DriverDesc").unwrap_or_default();
            let version = key.get_string("DriverVersion").unwrap_or_default();
            h.drivers.push((format!("{class}:{name}:{desc}"), version));
            if class == "display" {
                let dedicated = key
                    .get_u64("HardwareInformation.qwMemorySize")
                    .ok()
                    .map(|v| v >> 20);
                h.graphics.push((desc, dedicated));
            }
        }
    }
    h.drivers.sort();
    h.graphics.sort();
}

#[derive(Serialize)]
struct Profile<'a> {
    setup: &'a Setup,
    hardware: &'a Hardware,
    build: &'static str,
    build_profile: &'static str,
    ml_import: bool,
    target: &'static str,
    backend: &'static str,
    runtime: &'static str,
    model: [u8; 32],
    #[cfg(feature = "ml-import")]
    demand_model: [u8; 32],
    // The local-prepare manifest binds all graphs, runtime and rights review.
    manifest: Option<&'static str>,
}

impl<'a> Profile<'a> {
    fn new(setup: &'a Setup, hardware: &'a Hardware) -> Self {
        Self {
            setup,
            hardware,
            build: env!("DRDJ_BUILD_COMMIT"),
            build_profile: env!("DRDJ_BUILD_PROFILE"),
            ml_import: cfg!(feature = "ml-import"),
            target: env!("DRDJ_BUILD_TARGET"),
            backend: "ort-cpu-single-thread",
            runtime: "1.31.0.20261008.6.402979a",
            model: StemProfile::LOSSLESS.package_key(&[0; 32]),
            #[cfg(feature = "ml-import")]
            demand_model: StemProfile::DEMAND.package_key(&[0; 32]),
            manifest: option_env!("DRDJ_STEM_MANIFEST_SHA256"),
        }
    }

    fn key(&self, installation: Result<(), Status>) -> Option<String> {
        let bytes = serde_json::to_vec(&(self, installation)).ok()?;
        Some(format!("{:x}", Sha256::digest(bytes)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum Status {
    Missing,
    Unverified,
    UnknownAudio,
    Incomplete,
    Slow,
    EvidenceRequired,
    OnLoad,
}

pub(crate) struct Report {
    pub demand_verified: bool,
    pub status: Status,
    pub key: Option<String>,
    pub details: String,
}

// Reproducible, silent four-lane mixing workload. Exclude planning and
// allocation. This is a rejection screen, never a proxy for model latency.
fn stress(setup: &Setup, stop: &AtomicBool) -> Option<Duration> {
    let count = usize::try_from(setup.rate).ok()?;
    if !(8000..=384000).contains(&count) {
        return None;
    }
    let impulse: Vec<[f32; 8]> = (0..4096)
        .map(|i| std::array::from_fn(|lane| if i % (127 + lane) == 0 { 0.05 } else { 0. }))
        .collect();
    let mut sum = [0f32; 2];
    let start = Instant::now();
    for frame in 0..count {
        if frame % 1024 == 0 && stop.load(Ordering::Acquire) {
            return None;
        }
        for deck in 0..usize::from(setup.decks) {
            let sample = std::hint::black_box(impulse[(frame + deck * 17) % 4096]);
            for lane in sample.as_chunks::<2>().0 {
                for i in 0..2 {
                    sum[i] = sum[i] * 0.98 + lane[i];
                }
            }
        }
    }
    std::hint::black_box(sum);
    Some(start.elapsed())
}

#[cfg(feature = "ml-import")]
fn backend(stop: &AtomicBool) -> Result<(), Status> {
    use drdj_ml::stem_tracking::Separator;
    let path = |key: &str| {
        std::env::var_os(key)
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(Status::Missing)
    };
    let models = path("DRDJ_STEM_MODELS")?;
    let runtime = path("DRDJ_ORT_LIBRARY")?;
    Separator::probe(&models, &runtime, || stop.load(Ordering::Acquire))
        .map(|_| ())
        .map_err(|_| Status::Unverified)
}
#[cfg(not(feature = "ml-import"))]
fn backend(_: &AtomicBool) -> Result<(), Status> {
    Err(Status::Missing)
}

// A driver default is not evidence of a particular frame count.
// The stream must still open and the reviewed profile must match.
pub(crate) fn requested_frames(value: Option<&str>) -> Option<u32> {
    let value = value?;
    let frames = value.parse::<u32>().ok()?;
    ((64..=4096).contains(&frames) && value == frames.to_string()).then_some(frames)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Approval {
    version: u8,
    scope: String,
    device_key: String,
    dossier_sha256: String,
    review_sha256: String,
    release: bool,
}

fn fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && value.bytes().any(|b| b != b'0')
}

// A reviewed build carries the independent decision. The runtime cannot
// supply a replacement through preferences, the environment or an import.
fn approved(key: Option<&str>, embedded: Option<&str>, scope: &str) -> bool {
    let Some(key) = key.filter(|k| fingerprint(k)) else {
        return false;
    };
    let Some(grant) = embedded
        .filter(|s| s.trim_start().starts_with('{'))
        .and_then(|s| serde_json::from_str::<Approval>(s).ok())
    else {
        return false;
    };
    grant.version == 1
        && grant.scope == scope
        && grant.release
        && grant.device_key == key
        && fingerprint(&grant.dossier_sha256)
        && fingerprint(&grant.review_sha256)
        && grant.dossier_sha256 != grant.review_sha256
        && grant.review_sha256 != key
        && grant.dossier_sha256 != key
}

fn classify(
    profile: &Profile<'_>,
    installation: Result<(), Status>,
    elapsed: Duration,
    embedded: Option<&str>,
) -> (Status, Option<String>) {
    let key = profile.key(installation);
    let setup = profile.setup;
    let status = if let Err(reason) = installation {
        if reason == Status::Missing {
            Status::Missing
        } else {
            Status::Unverified
        }
    } else if setup.format.is_none()
        || setup.frames.is_none_or(|f| !(64..=4096).contains(&f))
        || setup
            .device
            .as_ref()
            .is_none_or(|d| d.validate().is_err() || d.endpoint_id.is_none())
        || setup.errors != 0
    {
        Status::UnknownAudio
    } else if !profile.hardware.complete()
        || profile.build == "unknown"
        || !profile.manifest.is_some_and(fingerprint)
        || !profile.ml_import
        || setup.jobs != 1
    {
        Status::Incomplete
    } else if elapsed >= Duration::from_secs(1) {
        Status::Slow
    } else if profile.build_profile == "release"
        && approved(key.as_deref(), embedded, "local-on-load")
    {
        Status::OnLoad
    } else {
        Status::EvidenceRequired
    };
    (status, key)
}

// Even a complete On Load review cannot authorize a different decoder,
// inference profile or time budget. No writable grant or user override.
fn demand_approved(
    profile: &Profile<'_>,
    status: Status,
    key: Option<&str>,
    embedded: Option<&str>,
) -> bool {
    cfg!(feature = "ml-import")
        && profile.build_profile == "release"
        && matches!(status, Status::EvidenceRequired | Status::OnLoad)
        && approved(key, embedded, "local-on-demand")
}

pub(crate) fn measure(setup: Setup, stop: &AtomicBool) -> Option<Report> {
    let hw = Hardware::detect();
    let profile = Profile::new(&setup, &hw);
    let elapsed = stress(&setup, stop)?;
    let installation = backend(stop);
    let (status, key) = classify(
        &profile,
        installation,
        elapsed,
        option_env!("DRDJ_ON_LOAD_APPROVAL"),
    );
    let frames = setup
        .frames
        .map_or_else(|| "?".to_string(), |v| v.to_string());
    let details = format!(
        "{} · {} Hz / {} · {}×{} · {:.1} ms · {}",
        hw.simd,
        setup.rate,
        frames,
        setup.decks,
        setup.jobs,
        elapsed.as_secs_f64() * 1000.,
        key.as_deref().and_then(|k| k.get(..12)).unwrap_or("?")
    );
    (!stop.load(Ordering::Acquire)).then_some(Report {
        demand_verified: demand_approved(
            &profile,
            status,
            key.as_deref(),
            option_env!("DRDJ_ON_DEMAND_APPROVAL"),
        ),
        status,
        key,
        details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> Setup {
        Setup {
            device: Some(OutputDeviceKey {
                backend: "WASAPI".into(),
                name: "A".into(),
                endpoint_id: Some("out1".into()),
                channels: 4,
            }),
            rate: 48000,
            format: Some("f32".into()),
            frames: Some(256),
            decks: 2,
            jobs: 1,
            pair: 0,
            channels: 4,
            split: false,
            errors: 0,
        }
    }

    fn hardware() -> Hardware {
        Hardware {
            os: Some("test1".into()),
            cpu: Some("cpu".into()),
            simd: "avx2",
            workers: 8,
            ram_mib: Some(8192),
            drivers: vec![
                ("audio:unit".into(), "1".into()),
                ("display:unit".into(), "1".into()),
            ],
            graphics: vec![("test".into(), Some(512))],
        }
    }

    #[test]
    fn stem_probe_buffer_requests_are_explicit_and_bounded() {
        assert_eq!(requested_frames(None), None);
        for bad in [
            "", "0", "32", " 256", "+512", "0256", "4097", "65536", "auto",
        ] {
            assert_eq!(requested_frames(Some(bad)), None);
        }
        for n in [64, 128, 256, 480, 512, 1024, 4096] {
            assert_eq!(requested_frames(Some(&n.to_string())), Some(n));
        }
    }

    #[test]
    fn stem_probe_approval_is_specific_to_the_verified_release_and_live_remains_locked() {
        let baseline = setup();
        let hw = hardware();
        fn config<'a>(s: &'a Setup, hw: &'a Hardware) -> Profile<'a> {
            let mut p = Profile::new(s, hw);
            p.ml_import = true;
            p.build_profile = "release";
            p.build = "1234567890123456789012345678901234567890";
            p.manifest = Some("acbd1234acbd1234acbd1234acbd1234acbd1234acbd1234acbd1234acbd1234");
            p
        }
        let p = config(&baseline, &hw);
        let key = p.key(Ok(())).unwrap();
        let record = serde_json::json!({"version":1,"scope":"local-on-load","deviceKey":key,
            "dossierSha256":"d".repeat(64),"reviewSha256":"c".repeat(64),"release":true});
        let grant = record.to_string();
        let fast = Duration::from_millis(100);
        let check = |p: &Profile<'_>| classify(p, Ok(()), fast, Some(&grant)).0;
        assert_eq!(check(&p), Status::OnLoad);
        assert_eq!(classify(&p, Ok(()), fast, None).0, Status::EvidenceRequired);
        assert_eq!(
            classify(&p, Ok(()), Duration::from_secs(1), Some(&grant)).0,
            Status::Slow
        );
        for status in [Status::Missing, Status::Unverified] {
            assert_eq!(classify(&p, Err(status), fast, Some(&grant)).0, status);
        }
        for (field, v) in [
            ("version", serde_json::json!(2)),
            ("release", false.into()),
            ("unknown", true.into()),
            ("deviceKey", "b".repeat(64).into()),
            ("reviewSha256", "d".repeat(64).into()),
            ("reviewSha256", "0".repeat(64).into()),
            ("dossierSha256", "none".into()),
            ("scope", "local-prepare".into()),
            ("scope", "local-on-demand".into()),
        ] {
            let mut bad = record.clone();
            bad[field] = v;
            assert_eq!(
                classify(&p, Ok(()), fast, Some(&bad.to_string())).0,
                Status::EvidenceRequired
            );
        }
        let mut changed = baseline.clone();
        changed.frames = Some(512);
        assert_eq!(check(&config(&changed, &hw)), Status::EvidenceRequired);
        changed.frames = None;
        assert_eq!(check(&config(&changed, &hw)), Status::UnknownAudio);
        let mut debug = config(&baseline, &hw);
        debug.build_profile = "debug";
        assert_eq!(check(&debug), Status::EvidenceRequired);
        debug.manifest = None;
        assert_eq!(check(&debug), Status::Incomplete);
    }

    #[test]
    fn release_approvals_require_objects_even_if_all_positional_values_match() {
        let key = "a".repeat(64);
        for scope in ["local-on-load", "local-on-demand"] {
            let array = serde_json::json!([1, scope, key, "d".repeat(64), "c".repeat(64), true]);
            assert!(!approved(Some(&key), Some(&array.to_string()), scope));
            let grant = serde_json::json!({"version":1,"scope":scope,"deviceKey":key,
                "dossierSha256":"d".repeat(64),"reviewSha256":"c".repeat(64),"release":true});
            assert!(approved(Some(&key), Some(&format!("  {grant}")), scope));
        }
    }

    #[test]
    fn demand_authorization_rejects_other_devices_modes_builds_and_probe_failures() {
        let base = setup();
        let hw = hardware();
        let mut profile = Profile::new(&base, &hw);
        profile.build_profile = "release";
        profile.ml_import = true;
        profile.build = "1234567890123456789012345678901234567890";
        profile.manifest = Some("acbd1234acbd1234acbd1234acbd1234acbd1234acbd1234acbd1234acbd1234");
        let key = profile.key(Ok(())).unwrap();
        let mut record = serde_json::json!({"version":1,"scope":"local-on-demand","deviceKey":key,
            "dossierSha256":"d".repeat(64),"reviewSha256":"c".repeat(64),"release":true});
        let grant = record.to_string();
        let fast = Duration::from_millis(100);
        let (status, observed) = classify(&profile, Ok(()), fast, Some(&grant));
        assert_eq!(status, Status::EvidenceRequired);
        let check = |p: &Profile<'_>, st, artifact: &str| {
            demand_approved(p, st, p.key(Ok(())).as_deref(), Some(artifact))
        };
        assert_eq!(observed.as_deref(), Some(key.as_str()));
        assert_eq!(check(&profile, status, &grant), cfg!(feature = "ml-import"));
        assert!(!demand_approved(
            &profile,
            status,
            observed.as_deref(),
            None
        ));
        for failure in [
            Status::Missing,
            Status::Unverified,
            Status::UnknownAudio,
            Status::Incomplete,
            Status::Slow,
        ] {
            assert!(!check(&profile, failure, &grant));
        }
        for scope in ["local-prepare", "local-on-load"] {
            record["scope"] = scope.into();
            assert!(!check(&profile, Status::OnLoad, &record.to_string()));
        }
        let mut changed = base.clone();
        changed.decks = if base.decks == 2 { 4 } else { 2 };
        profile.setup = &changed;
        assert!(!check(&profile, status, &grant));
        profile.setup = &base;
        #[cfg(feature = "ml-import")]
        {
            profile.demand_model[0] ^= 1;
            assert!(!check(&profile, status, &grant));
            profile.demand_model[0] ^= 1;
        }
        profile.build_profile = "debug";
        assert!(!demand_approved(
            &profile,
            status,
            observed.as_deref(),
            Some(&grant)
        ));
    }

    #[test]
    fn stem_probe_binds_every_device_and_workload_dimension() {
        let baseline = Profile::new(&setup(), &hardware()).key(Ok(())).unwrap();
        assert_eq!(baseline.len(), 64);
        let mut keys = std::collections::BTreeSet::from([baseline]);
        let changes: &[fn(&mut Setup)] = &[
            |s| s.device.as_mut().unwrap().endpoint_id = Some("out2".into()),
            |s| s.device.as_mut().unwrap().backend = "CoreAudio".into(),
            |s| s.rate = 44100,
            |s| s.format = Some("i16".into()),
            |s| s.frames = None,
            |s| s.frames = Some(512),
            |s| s.decks = 4,
            |s| s.jobs = 2,
            |s| s.channels = 2,
            |s| s.pair = 1,
            |s| s.split = true,
            |s| s.errors = 1,
        ];
        for change in changes {
            let mut s = setup();
            change(&mut s);
            assert!(keys.insert(Profile::new(&s, &hardware()).key(Ok(())).unwrap()));
        }
        let changes: &[fn(&mut Hardware)] = &[
            |h| h.os = Some("test2".into()),
            |h| h.cpu = Some("new".into()),
            |h| h.simd = "scalar",
            |h| h.workers = 4,
            |h| h.ram_mib = Some(4096),
            |h| h.drivers[0].1 = "2".into(),
            |h| h.graphics[0].0 = "GPU".into(),
            |h| h.graphics[0].1 = None,
        ];
        for change in changes {
            let mut h = hardware();
            assert!(h.complete());
            change(&mut h);
            assert!(keys.insert(Profile::new(&setup(), &h).key(Ok(())).unwrap()));
        }
        let setup = setup();
        let hw = hardware();
        let mut p = Profile::new(&setup, &hw);
        assert!(keys.insert(p.key(Err(Status::Missing)).unwrap()));
        assert!(keys.insert(p.key(Err(Status::Unverified)).unwrap()));
        p.ml_import = !p.ml_import;
        assert!(keys.insert(p.key(Ok(())).unwrap()));
        p.build_profile = "different-profile";
        assert!(keys.insert(p.key(Ok(())).unwrap()));
        p.model[0] ^= 1;
        assert!(keys.insert(p.key(Ok(())).unwrap()));
        p.runtime = "new";
        assert!(keys.insert(p.key(Ok(())).unwrap()));
        p.backend = "GPU";
        assert!(keys.insert(p.key(Ok(())).unwrap()));
        p.manifest = Some("different");
        assert!(keys.insert(p.key(Ok(())).unwrap()));
    }

    #[test]
    fn stem_probe_short_mix_obeys_cancel_and_never_uses_an_invalid_rate() {
        let stop = AtomicBool::new(true);
        let mut setup = setup();
        assert_eq!(stress(&setup, &stop), None);
        stop.store(false, Ordering::Release);
        for decks in [2, 4] {
            setup.decks = decks;
            assert!(stress(&setup, &stop).is_some());
        }
        setup.rate = 0;
        assert_eq!(stress(&setup, &stop), None);
        let mut h = hardware();
        h.graphics[0].1 = None;
        assert!(!h.complete());
        h.graphics[0].1 = Some(0);
        h.drivers[0].1.clear();
        assert!(!h.complete());
    }
}
