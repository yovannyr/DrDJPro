use super::*;
use crate::test_support::wav_samples;

fn source(path: PathBuf, title: &str, position: u64) -> Source {
    Source {
        path,
        title: title.into(),
        in_ns: position,
        grid: None,
        out_ns: Some(position + 1_000_000),
        cues: vec![Mark {
            slot: 2,
            ns: position,
            label: "bridge".into(),
            rgb: 0x336699,
        }],
        attach: false,
    }
}

#[test]
fn d08_offline_media_and_repeated_entries_survive_a_move_and_detect_single_byte_damage() {
    let dir = tempfile::tempdir().unwrap();
    let sources = dir.path().join("originals");
    let mut entries = Vec::new();
    for (i, sample) in [1100i16, -2000].into_iter().enumerate() {
        let folder = sources.join(i.to_string());
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("same.wav");
        fs::copy(wav_samples(&[sample; 400], 8000, 1).path(), &path).unwrap();
        entries.push(source(
            path,
            &format!("Track {i}"),
            (i as u64 + 1) * 10_000_000,
        ));
    }
    let mut repeated = entries[0].clone();
    repeated.in_ns = 5_000_000;
    repeated.out_ns = Some(9_000_000);
    entries.push(repeated);
    // A separate filesystem can be supplied for the native offline-transfer check.
    let volume = std::env::var_os("DRDJ_TEST_PACKAGE_DESTINATION");
    let package_dir = match volume {
        Some(path) => tempfile::tempdir_in(path),
        None => tempfile::tempdir(),
    }
    .unwrap();
    let dest = package_dir.path().join("Set");
    let cancel = Cancellation::default();
    export(&entries, "Gig", &dest, true, &cancel).unwrap();
    let published = fs::read(dest.join(MANIFEST)).unwrap();
    // Pin the same package on all three CI systems. The manifest itself fixes every
    // medium's SHA-256, which inspect and verify_paths independently recompute below.
    assert_eq!(
        format!("{:x}", Sha256::digest(&published)),
        "4b7398450b21d5e1aa1373b8dd2277cddcff7c65c672f3c59c58a5e4b5096468"
    );
    let next = package_dir.path().join("Second set");
    let err = export_with_media(&entries, "Gig", &next, true, None, &cancel, |_, file, _| {
        file.write_all(b"first block").unwrap();
        Err(std::io::Error::from(std::io::ErrorKind::StorageFull).to_string())
    })
    .unwrap_err();
    assert_eq!(
        err,
        std::io::Error::from(std::io::ErrorKind::StorageFull).to_string()
    );
    assert!(!next.exists());
    assert_eq!(fs::read_dir(package_dir.path()).unwrap().count(), 1);
    assert_eq!(fs::read(dest.join(MANIFEST)).unwrap(), published);
    fs::rename(&sources, dir.path().join("disconnected")).unwrap();
    let expected_manifest = fs::read(dest.join(MANIFEST)).unwrap();
    let set = inspect(&dest, |_| Ok(vec![]), &cancel).unwrap();
    assert!(!set.damaged);
    verify_paths(&set.set, &cancel).unwrap();
    let paths = &set.set.paths;
    assert!(paths.iter().all(Option::is_some));
    assert_eq!(paths[0], paths[2]);
    assert_ne!(paths[0], paths[1]);
    let actual: Vec<_> = set
        .set
        .manifest
        .entries
        .iter()
        .map(|e| (&e.title, e.in_ns, e.out_ns, e.cues[0].ns))
        .collect();
    let expected: Vec<_> = entries
        .iter()
        .map(|e| (&e.title, e.in_ns, e.out_ns, e.cues[0].ns))
        .collect();
    assert_eq!(actual, expected);
    let media = fs::read_dir(dest.join("media"))
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .collect::<Vec<_>>();
    assert_eq!(media.len(), 2);
    let size = media.iter().sum::<u64>() + expected_manifest.len() as u64;
    assert!(export(&entries, "overwrite", &dest, true, &cancel).is_err());
    assert_eq!(fs::read(dest.join(MANIFEST)).unwrap(), expected_manifest);
    let path = paths[0].as_ref().unwrap();
    let mut damaged = fs::read(path).unwrap();
    let last = damaged.last_mut().unwrap();
    *last ^= 1;
    fs::write(path, damaged).unwrap();
    let bad = inspect(&dest, |_| Ok(vec![]), &cancel).unwrap();
    assert!(
        bad.damaged
            && bad.set.paths[0].is_none()
            && bad.set.paths[1].is_some()
            && bad.set.paths[2].is_none()
    );
    assert!(verify_paths(&set.set, &cancel).is_err());
    let mut invalid = set.set.manifest;
    invalid.entries[0].media = Some("../outside.wav".into());
    fs::write(dest.join(MANIFEST), serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(inspect(&dest, |_| Ok(vec![]), &cancel).is_err());
    assert!(!package_dir.path().join("outside.wav").exists());
    println!(
        "D08: 3 entries, 2 same-name recordings, {size} package bytes, one changed byte detected"
    );
}

#[test]
fn m06_metadata_only_and_selective_media_match_hashes_in_a_different_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let a = wav_samples(&[1024; 800], 8000, 1);
    let b = wav_samples(&[2048; 800], 8000, 1);
    let c = wav_samples(&[-4096; 800], 8000, 1);
    let mut entries = [
        source(a.path().to_owned(), "A", 100),
        source(b.path().to_owned(), "B", 200),
        source(c.path().to_owned(), "C", 300),
    ];
    let catalog = dir.path().join("new-catalog");
    fs::create_dir(&catalog).unwrap();
    let paths = [
        catalog.join("renamed A.wav"),
        catalog.join("renamed B.wav"),
        catalog.join("same name, wrong edit.wav"),
    ];
    for (src, dst) in [
        a.path(),
        b.path(),
        wav_samples(&[-4095; 800], 8000, 1).path(),
    ]
    .iter()
    .zip(&paths)
    {
        fs::copy(src, dst).unwrap();
    }
    let dest = dir.path().join("handoff");
    let token = Cancellation::default();
    export(&entries, "Gig", &dest, false, &token).unwrap();
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    let files = [
        (2, paths[1].clone()),
        (75, paths[2].clone()),
        (108, paths[0].clone()),
    ];
    let mut imported = inspect(
        &dest,
        |after| {
            Ok(files
                .iter()
                .filter(|(id, _)| *id > after)
                .cloned()
                .collect())
        },
        &token,
    )
    .unwrap();
    assert_eq!(
        imported.set.paths,
        [Some(paths[0].clone()), Some(paths[1].clone()), None]
    );
    assert!(resolve(&mut imported.set, 2, &paths[2], &token).is_err());
    assert_eq!(imported.set.manifest.entries[1].cues[0].ns, 200);
    let duplicate = catalog.join("copy.wav");
    fs::copy(&paths[0], &duplicate).unwrap();
    let matches = [(10, paths[0].clone()), (11, duplicate.clone())];
    let mut ambiguous = inspect(
        &dest,
        |after| {
            Ok(matches
                .iter()
                .filter(|(id, _)| *id > after)
                .cloned()
                .collect())
        },
        &token,
    )
    .unwrap();
    assert!(ambiguous.set.paths[0].is_none());
    resolve(&mut ambiguous.set, 0, &duplicate, &token).unwrap();
    assert_eq!(
        ambiguous.set.paths[0],
        Some(duplicate.canonicalize().unwrap())
    );
    entries[2].attach = true;
    let chosen = dir.path().join("with-clip");
    export(&entries, "Gig", &chosen, false, &token).unwrap();
    assert_eq!(fs::read_dir(chosen.join("media")).unwrap().count(), 1);
    let chosen_set = inspect(&chosen, |_| Ok(vec![]), &token).unwrap();
    assert!(
        chosen_set.set.paths[0].is_none()
            && chosen_set.set.paths[1].is_none()
            && chosen_set.set.paths[2].is_some()
    );
    token.request();
    let unfinished = dir.path().join("cancelled");
    assert!(export(&entries, "Gig", &unfinished, true, &token).is_err());
    assert!(!unfinished.exists());
}

#[test]
fn d08_cancel_during_real_media_copy_removes_the_partial_staging_directory() {
    struct CancelAfterWrite<'a> {
        file: &'a mut File,
        cancel: &'a Cancellation,
    }
    impl Write for CancelAfterWrite<'_> {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.file.write_all(data)?;
            self.cancel.request();
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.file.flush()
        }
    }

    let volume = std::env::var_os("DRDJ_TEST_PACKAGE_DESTINATION");
    let dir = volume
        .map_or_else(tempfile::tempdir, tempfile::tempdir_in)
        .unwrap();
    let recording = wav_samples(&vec![42; 40_000], 8000, 1);
    let entries = [source(recording.path().to_owned(), "Cancel test", 0)];
    let cancel = Cancellation::default();
    let published = dir.path().join("Existing");
    export(&entries, "Existing", &published, true, &cancel).unwrap();
    let manifest = fs::read(published.join(MANIFEST)).unwrap();
    let source_bytes = fs::metadata(recording.path()).unwrap().len();
    let finished_bytes = manifest.len() as u64 + source_bytes;
    let partial_bytes = std::cell::Cell::new(0);
    let target = dir.path().join("Next");
    let result = export_with_media(
        &entries,
        "Next",
        &target,
        true,
        None,
        &cancel,
        |path, file, token| {
            let result = copy_hash(
                path,
                Some(&mut CancelAfterWrite {
                    file,
                    cancel: token,
                }),
                token,
            );
            partial_bytes.set(file.metadata().unwrap().len());
            result
        },
    );
    assert_eq!(result.unwrap_err(), cancel.check().unwrap_err());
    assert_eq!(partial_bytes.get(), 65_536);
    assert!(partial_bytes.get() < source_bytes);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(fs::read(published.join(MANIFEST)).unwrap(), manifest);
    let fresh = Cancellation::default();
    let restored = inspect(&published, |_| Ok(vec![]), &fresh).unwrap();
    verify_paths(&restored.set, &fresh).unwrap();
    eprintln!("D08 destination file bytes: existing={finished_bytes} additional_stage={} after_cleanup={finished_bytes}", partial_bytes.get());
}

// Construct an independent v4 fixture without invoking an inference runtime.
fn fixture(cache: &Path, recording: &Path) -> PathBuf {
    fixture_frames(cache, recording, 44100)
}
pub(crate) fn fixture_frames(cache: &Path, recording: &Path, frames: u64) -> PathBuf {
    use drdjpro_ui_spike::prepared_stems::StemProfile;
    let profile = StemProfile::LOSSLESS;
    let media: [u8; 32] = Sha256::digest(fs::read(recording).unwrap()).into();
    let key = profile.package_key(&media);
    let name = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let folder = cache.join(format!("stems-v4-{name}"));
    fs::create_dir_all(&folder).unwrap();
    let mut payloads = Vec::new();
    for (i, role) in ["vocals", "drums", "bass", "other"].iter().enumerate() {
        let mut bytes = vec![0; frames as usize * 8];
        bytes[800..804].copy_from_slice(&((i + 1) as f32 / 8.).to_le_bytes());
        if frames > 44100 {
            bytes[808..812].copy_from_slice(&f32::MAX.to_le_bytes());
            bytes[816..820].copy_from_slice(&(-f32::MAX).to_le_bytes());
        }
        let end = bytes.len();
        bytes[end - 4..].copy_from_slice(&((i + 1) as f32 * 0.0000001).to_le_bytes());
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        let name = format!("{role}.f32le");
        fs::write(folder.join(&name), &bytes).unwrap();
        payloads
            .push(serde_json::json!({"role":role,"file":name,"bytes":bytes.len(),"sha256":hash}));
    }
    let manifest = serde_json::json!({
        "schema":4,"media_sha256":media,"package_key":key,"model":profile.model,
        "weights_sha256":profile.weights_sha256,"decoder":profile.decoder,
        "parameters":profile.parameters,"profile":profile.quality,"quality_status":"unassessed",
        "created_unix_ms":1_780_000_000_000i64,"format":"stereo-f32le","sample_rate":44100,
        "channels_per_stem":2,"frames":frames,"duration_us":frames * 1_000_000 / 44_100,"offset_frames":0,
        "payloads":payloads
    });
    fs::write(
        folder.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    folder
}

#[test]
fn d08_stems_are_local_optional_deduplicated_and_never_implicit_media() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("offline");
    let track = wav_samples(&vec![4; 8000], 8000, 1);
    let slot = fixture(&cache, track.path());
    let single = source(track.path().to_owned(), "One", 0);
    let cancel = Cancellation::default();
    let bad = dir.path().join("WrongCopy");
    let result = export_with_media(
        &[single],
        "Gig",
        &bad,
        true,
        Some(&cache),
        &cancel,
        |source, dest, cancel| {
            dest.write_all(b"wrong copied bytes").unwrap();
            copy_hash(source, None, cancel)
        },
    );
    assert!(result.unwrap_err().contains("Staged recording"));
    assert!(!bad.exists());
    let mut entries = [
        source(track.path().to_owned(), "One", 0),
        source(track.path().to_owned(), "Again", 10),
    ];
    let cancel = Cancellation::default();
    let out = dir.path().join("Export");
    export_prepared(&entries, "Gig", &out, false, &cache, &cancel).unwrap();
    assert!(!out.join("media").exists());
    let bytes = fs::read(out.join(MANIFEST)).unwrap();
    let local: local::LocalSet = serde_json::from_slice(&bytes).unwrap();
    local.validate().unwrap();
    assert_eq!(local.set.entries.len(), 2);
    assert!(local.set.entries.iter().all(|e| e.media.is_none()));
    assert_eq!(local.stems.len(), 1);
    let info = &local.stems[0];
    assert_eq!(
        measure_stems(&entries, &cache, &cancel).unwrap(),
        info.bytes()
    );
    let folder = out.join("stems").join(&local.set.entries[0].sha256);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 5);
    for f in fs::read_dir(&slot).unwrap() {
        let entry = f.unwrap();
        assert_eq!(
            fs::read(folder.join(entry.file_name())).unwrap(),
            fs::read(entry.path()).unwrap()
        );
    }
    info.verify(&out, &|| false).unwrap();
    let cloud = cloud_manifest(&entries, "Gig".into(), &cancel).unwrap();
    assert_eq!(cloud.version, 1);
    let cloud_json = serde_json::to_string(&cloud).unwrap();
    assert!(!cloud_json.contains("stems") && !cloud_json.contains("f32le"));
    assert!(serde_json::from_slice::<Manifest>(&bytes).is_err());
    assert!(export_prepared(&entries, "Gig", &out, true, &cache, &cancel).is_err());
    assert_eq!(fs::read(out.join(MANIFEST)).unwrap(), bytes);
    entries[1].attach = true;
    let with_media = dir.path().join("Selected");
    export_prepared(&entries, "Gig", &with_media, false, &cache, &cancel).unwrap();
    assert_eq!(fs::read_dir(with_media.join("media")).unwrap().count(), 1);
    fs::write(slot.join("bass.f32le"), b"truncated").unwrap();
    let bad = dir.path().join("Broken");
    assert!(export_prepared(&entries, "Gig", &bad, false, &cache, &cancel).is_err());
    assert!(!bad.exists());
    assert_eq!(fs::read(out.join(MANIFEST)).unwrap(), bytes);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn d08_stem_copy_obeys_cancel_and_directory_publication_is_exclusive() {
    use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile};
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let track = wav_samples(&vec![2; 8000], 8000, 1);
    fixture(&cache, track.path());
    let file = PreparedStems::cached_for(
        &mut File::open(track.path()).unwrap(),
        &cache,
        &StemProfile::LOSSLESS,
        || false,
    )
    .unwrap();
    let stage = tempfile::tempdir_in(dir.path()).unwrap();
    let root = stage.path().to_owned();
    fs::create_dir(root.join("stems")).unwrap();
    let first = root
        .join("stems")
        .join(file.transfer().unwrap().recording())
        .join("vocals.f32le");
    let polls = std::cell::Cell::new(0);
    // Cancel after the first actual 64 KiB write, before publication.
    let result = file.stage_transfer(&root, &|| {
        if first.exists() {
            polls.set(polls.get() + 1);
        }
        polls.get() >= 2
    });
    assert!(result.is_err());
    assert_eq!(fs::metadata(first).unwrap().len(), 65536);
    let existing = dir.path().join("already here");
    fs::create_dir(&existing).unwrap();
    assert!(local::publish(&root, &existing).is_err());
    assert!(root.exists() && fs::read_dir(&existing).unwrap().next().is_none());
    drop(stage);
    assert!(!root.exists());
}

#[test]
fn d08_stem_preview_rejects_traversal_duplicates_links_and_damage() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("offline");
    let track = wav_samples(&vec![4; 8000], 8000, 1);
    fixture(&cache, track.path());
    let cancel = Cancellation::default();
    let root = dir.path().join("export");
    export_prepared(
        &[source(track.path().to_owned(), "One", 0)],
        "Gig",
        &root,
        true,
        &cache,
        &cancel,
    )
    .unwrap();
    let inspect_local = || inspect(&root, |_| Ok(vec![]), &cancel);
    let set = inspect_local().unwrap();
    assert!(set.attachments.is_some());
    let manifest = root.join(MANIFEST);
    let bytes = fs::read(&manifest).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let info = json["stems"][0].clone();
    json["stems"][0]["relative"] = "../outside".into();
    fs::write(&manifest, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(inspect_local().is_err());
    json["stems"] = serde_json::json!([info, info]);
    fs::write(&manifest, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(inspect_local().is_err());
    fs::write(&manifest, &bytes).unwrap();
    let folder = root.join("stems").join(&set.set.manifest.entries[0].sha256);
    let moved = dir.path().join("outside");
    let linked = dir.path().join("duplicate");
    fs::hard_link(folder.join("bass.f32le"), &linked).unwrap();
    assert!(inspect_local().is_err());
    fs::remove_file(linked).unwrap();
    fs::rename(&folder, &moved).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&moved, &folder).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/D", "/C", "mklink", "/J"])
        .current_dir(dir.path())
        .arg(folder.strip_prefix(dir.path()).unwrap())
        .arg("outside")
        .status()
        .unwrap()
        .success());
    assert!(inspect_local().is_err());
    #[cfg(windows)]
    fs::remove_dir(&folder).unwrap();
    #[cfg(unix)]
    fs::remove_file(&folder).unwrap();
    fs::rename(&moved, &folder).unwrap();
    assert!(inspect_local().is_ok());
    let packaged = set.set.paths[0].clone().unwrap();
    fs::write(packaged, b"changed original").unwrap();
    assert!(inspect_local().is_err());
}

#[test]
fn m06_stem_import_offline_rolls_back_then_reopens_by_target_identity() {
    use crate::library_store::{Event, Worker};
    use drdjpro_ui_spike::prepared_stems::{cache_directory, cache_usage, PreparedStems};
    const CHILD: &str = "DRDJ_H1_08_TEST";
    if std::env::var_os(CHILD).is_none() {
        let temp = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","portable_set::acceptance::m06_stem_import_offline_rolls_back_then_reopens_by_target_identity"])
            .env(CHILD,"1").env("DRDJ_H108_TEMP",temp.path()).env("DRDJ_STEM_CACHE",temp.path().join("cache"))
            .env_remove("DRDJ_STEM_MODELS").env_remove("DRDJ_ORT_LIBRARY").output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let scenario = std::env::var(CHILD).unwrap();
    if matches!(scenario.as_str(), "full" | "crash") {
        let parent = PathBuf::from(std::env::var_os("DRDJ_H108_TEMP").unwrap());
        let root = parent.join("export");
        let selected = parent.join("selected.wav");
        let other = parent.join("renamed.wav");
        let cancel = Cancellation::default();
        let p = inspect(
            &root,
            |after| {
                Ok(if after == 0 {
                    vec![(1, selected.clone()), (2, other.clone())]
                } else {
                    vec![]
                })
            },
            &cancel,
        )
        .unwrap();
        let staged = p
            .attachments
            .as_ref()
            .unwrap()
            .stage(&p.set, &cancel)
            .unwrap();
        if scenario == "full" {
            let error = staged
                .publish_indexed(&|| false, |indexes| {
                    crate::library_store::portable::import_at_page_limit(
                        parent.join("stage.sqlite3"),
                        &p.set,
                        indexes,
                    )
                })
                .unwrap_err();
            assert!(
                error.to_string().contains("database or disk is full"),
                "{error}"
            );
            return;
        }
        // Exit without unwinding or running the import guard's cleanup.
        let _ = staged.publish(&|| false, || std::process::exit(73));
        panic!("child did not reach publication");
    }
    let dir = tempfile::tempdir_in(std::env::var_os("DRDJ_H108_TEMP").unwrap()).unwrap();
    let sender = dir.path().join("sender");
    let root = dir.path().join("export");
    let db = dir.path().join("stage.sqlite3");
    let first = wav_samples(&vec![3; 8000], 8000, 1);
    let second = wav_samples(&vec![9; 8000], 8000, 1);
    let entries = [
        source(first.path().into(), "First", 0),
        source(second.path().into(), "Second", 0),
    ];
    let cancel = Cancellation::default();
    fixture(&sender, first.path());
    fixture(&sender, second.path());
    export_prepared(&entries, "Gig", &root, false, &sender, &cancel).unwrap();
    let copy = |path: &Path, name: &str| {
        let target = dir.path().join(name);
        fs::copy(path, &target).unwrap();
        target.canonicalize().unwrap()
    };
    let other = copy(second.path(), "renamed.wav");
    let selected = copy(first.path(), "selected.wav");
    let duplicate = copy(first.path(), "duplicate.wav");
    let open = || {
        let worker = Worker::start(db.clone()).unwrap();
        let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
            panic!("catalog open failed")
        };
        (worker, loaded.library)
    };
    // A real SQLITE_FULL during publication must not survive process restart
    // as a set, a derived index or a visible cache entry.
    let full = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","portable_set::acceptance::m06_stem_import_offline_rolls_back_then_reopens_by_target_identity"])
        .env(CHILD,"full").env("DRDJ_H108_TEMP",dir.path()).output().unwrap();
    let stdout = String::from_utf8_lossy(&full.stdout);
    assert!(
        full.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&full.stderr)
    );
    let (worker, _) = open();
    assert!(worker.portable_sets().names().unwrap().is_empty());
    worker.close(None).unwrap();
    let db_rows: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("SELECT count(*) FROM stem_page_indexes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(db_rows, 0);
    assert_eq!(cache_usage().unwrap(), (0, 0));
    for (path, entry) in [&selected, &other].into_iter().zip(&entries) {
        assert_eq!(fs::read(path).unwrap(), fs::read(&entry.path).unwrap());
        assert!(PreparedStems::cached_path(path, || false).is_err());
    }
    let crash = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","portable_set::acceptance::m06_stem_import_offline_rolls_back_then_reopens_by_target_identity"])
        .env(CHILD,"crash").env("DRDJ_H108_TEMP",dir.path()).status().unwrap();
    assert_eq!(crash.code(), Some(73));
    assert_eq!(cache_usage().unwrap(), (0, 0));
    assert!(PreparedStems::cached_path(&other, || false).is_err());
    let with_media = dir.path().join("packaged");
    export_prepared(&entries, "Gig", &with_media, true, &sender, &cancel).unwrap();
    let mut matched = inspect(&with_media, |_| Ok(vec![]), &cancel).unwrap();
    let original = matched.set.paths[0].clone().unwrap();
    resolve(&mut matched.set, 0, &selected, &cancel).unwrap();
    fs::write(original, b"corrupt packaged copy").unwrap();
    let error = matched
        .attachments
        .as_ref()
        .unwrap()
        .stage(&matched.set, &cancel)
        .err()
        .unwrap();
    assert!(error.contains("Packaged original changed"), "{error}");
    assert_eq!(cache_usage().unwrap(), (0, 0));
    let (worker, mut library) = open();
    assert_eq!(
        library.insert([other.clone(), duplicate.clone(), selected.clone()]),
        3
    );
    worker.save(library.catalog()).unwrap();
    assert!(matches!(
        worker.events.recv().unwrap(),
        Event::Saved(Ok(()))
    ));
    let sets = worker.portable_sets();
    let preview = || inspect(&root, |after| sets.files(after), &cancel);
    let mut p = preview().unwrap();
    assert_eq!(p.set.paths, vec![None, Some(other.clone())]);
    // Stable originals for the offline transfer matrix in MESSPROTOKOLL.md.
    assert_eq!(
        p.set.manifest.entries[0].sha256,
        "77de9ea9be7ff1c675ef66196748d845c74ea46f40e7e875ac60c0c383af59b5"
    );
    assert_eq!(
        p.set.manifest.entries[1].sha256,
        "a716ea11732b84171186988b8eeac2cee31ec423e67c91bfa73fd62e204dd7af"
    );
    let save = |p: &Preview| sets.save_preview("Gig".into(), p, &cancel);
    assert!(save(&p).is_err());
    resolve(&mut p.set, 0, &selected, &cancel).unwrap();
    let stale = p.matched.insert(other.clone(), 99999).unwrap();
    assert!(save(&p).is_err());
    p.matched.insert(other.clone(), stale);
    let attached = p.attachments.as_ref().unwrap();
    let staged = attached.stage(&p.set, &cancel).unwrap();
    let cached = fs::read_dir(cache_directory().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.path().is_dir())
        .unwrap()
        .path();
    fs::remove_file(cached.join("bass.f32le")).unwrap();
    assert!(staged
        .publish(&|| false, || panic!("damaged cache"))
        .is_err());
    let staged = attached.stage(&p.set, &cancel).unwrap();
    assert!(staged
        .publish(&|| false, || {
            assert!(PreparedStems::cached_path(&other, || false).is_err());
            assert_eq!(cache_usage().unwrap(), (0, 0));
            Err("Simulated commit failure".into())
        })
        .is_err());
    let payload = root
        .join("stems")
        .join(&p.set.manifest.entries[1].sha256)
        .join("other.f32le");
    let mut data = fs::read(&payload).unwrap();
    data[8] ^= 1;
    fs::write(&payload, &data).unwrap();
    assert!(preview().is_err());
    assert!(save(&p).is_err());
    data[8] ^= 1;
    fs::write(&payload, &data).unwrap();
    fs::copy(first.path(), &other).unwrap();
    assert!(save(&p).is_err());
    fs::copy(second.path(), &other).unwrap();
    assert_eq!(cache_usage().unwrap(), (0, 0));
    assert!(sets.names().unwrap().is_empty());
    assert!(fs::read_dir(cache_directory().unwrap())
        .unwrap()
        .all(|e| !e.unwrap().path().is_dir()));
    sets.save("Existing".into(), &p.set).unwrap();
    assert!(sets.save_preview("Existing".into(), &p, &cancel).is_err());
    assert_eq!(cache_usage().unwrap(), (0, 0));
    save(&p).unwrap();
    assert_eq!(cache_usage().unwrap().0, 2);
    assert!(save(&p).is_err());
    assert_eq!(cache_usage().unwrap().0, 2);
    worker.close(None).unwrap();
    fs::rename(&root, dir.path().join("disconnected")).unwrap();
    let (worker, library) = open();
    assert_eq!(
        worker.portable_sets().read("Gig".into()).unwrap().paths,
        p.set.paths
    );
    let catalog = library.stem_catalog.as_ref().unwrap();
    assert_eq!(
        catalog.find(&duplicate).unwrap().unwrap().last_verified,
        None
    );
    for path in [&selected, &other] {
        let cached = PreparedStems::cached_path(path, || false).unwrap();
        assert_eq!(cached.frame_count(), 44100);
        let media = cached.identity().media_sha256;
        let bytes =
            crate::library_store::stem_pages::read(&db.with_extension("json"), &media, None)
                .expect("local index");
        let indexed = drdjpro_ui_spike::prepared_stems::IndexedDeck::open(
            &cache_directory().unwrap(),
            media,
            &bytes,
            &|| false,
        )
        .unwrap();
        assert_eq!(indexed.snapshot, cached.snapshot());
        let fast = crate::stem_control::Audio::indexed(indexed, &|| false).unwrap();
        assert_eq!(fast.frames(), 44100);
        assert_eq!(
            catalog.find(path).unwrap().unwrap().last_verified,
            Some(cached.identity())
        );
    }
    worker.close(None).unwrap();

    // Schema 50 already knew the verified identities, but had no page table.
    // Keep the source and package inaccessible to inference during the upgrade.
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE stem_page_indexes; PRAGMA user_version=50;")
        .unwrap();
    let (worker, library) = open();
    let catalog = library.stem_catalog.as_ref().unwrap();
    let track = catalog.find(&selected).unwrap().unwrap();
    let saved = track.last_verified.unwrap();
    assert!(catalog.seek_index(track.id, &selected, saved).is_none());
    let cached = PreparedStems::cached_path(&selected, || false).unwrap();
    assert_eq!(cached.identity(), saved);
    catalog
        .bind(track.id, &selected, &cached, &Default::default())
        .unwrap();
    assert!(catalog.seek_index(track.id, &selected, saved).is_some());
    worker.close(None).unwrap();
    // A later original swap must not reuse the persisted identity or page index.
    let mut changed = fs::read(&selected).unwrap();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&selected, &changed).unwrap();
    let (worker, library) = open();
    let catalog = library.stem_catalog.as_ref().unwrap();
    assert!(catalog.seek_index(track.id, &selected, saved).is_some());
    assert!(saved.verify_path(&selected, &|| false).is_err());
    assert!(PreparedStems::cached_path(&selected, || false).is_err());
    assert!(catalog
        .bind(track.id, &selected, &cached, &Default::default())
        .is_err());
    assert_eq!(fs::read(&selected).unwrap(), changed);
    assert_eq!(
        PreparedStems::cached_path(&duplicate, || false)
            .unwrap()
            .identity(),
        saved
    );
    worker.close(None).unwrap();
}

#[test]
fn prepared_window_seek_prefetch_keeps_original_until_exact_frame_is_ready() {
    use crate::stem_control::{Audio, Control, Mix, Reader};
    use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile, PAGE_FRAMES};
    let temp = tempfile::tempdir().unwrap();
    // Final page 96 aliases slot zero. Once heard, it has necessarily
    // displaced the start regardless of worker scheduling.
    let n = PAGE_FRAMES * 96 + 101;
    let track = wav_samples(&vec![4; n], 44100, 1);
    let slot = fixture_frames(temp.path(), track.path(), n as u64);
    let file = PreparedStems::cached_for(
        &mut File::open(track.path()).unwrap(),
        temp.path(),
        &StemProfile::LOSSLESS,
        || false,
    )
    .unwrap();
    let ctl = Control::default();
    let audio = Audio::load(file, || false).unwrap();
    assert_eq!(audio.frames(), n);
    assert!(ctl.audio.set(std::sync::Arc::new(audio)).is_ok());
    let mut reader = Reader::new(44100);
    let mut mix = Mix {
        enabled: true,
        cue: 1,
        ..Default::default()
    };
    mix.strips[0].solo = true;
    ctl.set(mix);
    use crate::playback::{DeckId, DualDeckEngine};
    let route = || {
        let (mixer, output) = rodio::mixer::mixer(4, 44100);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 44100);
        engine.load_a(track.path()).unwrap();
        assert!(engine
            .stem_control(DeckId::A)
            .unwrap()
            .audio
            .set(ctl.audio.get().unwrap().clone())
            .is_ok());
        engine.set_stem_mix(DeckId::A, mix).unwrap();
        assert!(engine.set_output_pair(1).is_err());
        (engine, output)
    };
    let (a, _a) = route();
    let (b, _b) = route();
    let (eject, _eject) = route();
    b.set_headphone_cue(DeckId::B, true).unwrap();
    let allocations = crate::looping::counted_allocations(|| {
        for _ in 0..512 {
            reader.begin(&ctl, 100., true);
        }
        assert_eq!(reader.frame, [0.125, 0.]);
        assert_eq!(ctl.cue_frame(), [0.125, 0.]);
        for (pos, value) in [(101., 1.), (101.5, 0.), (102., -1.)] {
            reader.begin(&ctl, pos, true);
            assert_eq!(reader.frame, [value, 0.]);
            assert_eq!(ctl.cue_frame(), [value, 0.]);
        }
        reader.begin(&ctl, (n - 1) as f64, true);
        assert_eq!(reader.blend, 0.);
        assert_eq!(ctl.cue_frame(), [0.; 2]);
        assert_eq!(reader.outgoing(&ctl, (n - 1) as f64, 0, 0.75, 0.5), 0.75);
    });
    assert_eq!(allocations, 0);
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while reader.blend == 0. {
        assert!(std::time::Instant::now() < deadline, "no refill");
        std::thread::sleep(Duration::from_millis(2));
        reader.begin(&ctl, (n - 1) as f64, true);
    }
    assert_eq!(reader.frame, [0., 0.0000001]);
    // The start is outside this window. A late mutation must fail closed
    // when it is fetched again rather than playing a stale or partial lane.
    let mut file = OpenOptions::new()
        .write(true)
        .open(slot.join("bass.f32le"))
        .unwrap();
    file.write_all(&[1]).unwrap();
    file.sync_all().unwrap();
    drop(file);
    reader.begin(&ctl, 100., true);
    while !ctl.audio.get().unwrap().failed() {
        assert!(std::time::Instant::now() < deadline, "mutation undetected");
        std::thread::sleep(Duration::from_millis(2));
    }
    reader.begin(&ctl, 100., true);
    assert_eq!(reader.blend, 0.);
    assert_eq!(ctl.cue_frame(), [0.; 2]);

    assert!(eject.eject(DeckId::A));
    eject.set_output_pair(1).unwrap();
    a.release_failed_stems();
    a.set_output_pair(1).unwrap();
    assert!(!a.stem_control(DeckId::A).unwrap().active());
    b.release_failed_stems();
    assert!(b.headphone_cue(DeckId::B));
    assert!(b.set_output_pair(1).is_err());
    b.set_headphone_cue(DeckId::B, false).unwrap();
    b.set_output_pair(1).unwrap();
}

#[test]
#[ignore = "writes a 512 MiB synthetic four-stem fixture; run explicitly"]
fn long_prepared_track_exceeds_old_full_pcm_limit() {
    use crate::stem_control::{Audio, Control, Mix, Reader};
    use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile};
    use std::time::Instant;
    let temp = std::env::var_os("DRDJ_STEM_LONG_TEST_DIR")
        .map_or_else(tempfile::tempdir, tempfile::tempdir_in)
        .unwrap();
    let n = 16_777_217;
    let track = wav_samples(&vec![4; n], 44100, 1);
    fixture_frames(temp.path(), track.path(), n as u64);
    let start = Instant::now();
    let hit = PreparedStems::cached_for(
        &mut File::open(track.path()).unwrap(),
        temp.path(),
        &StemProfile::LOSSLESS,
        || false,
    )
    .unwrap();
    let validated = start.elapsed();
    let proof = hit.proof();
    let control = Control::default();
    let audio = Audio::load(hit, || false).unwrap();
    assert_eq!(audio.frames(), n);
    assert!(control.audio.set(std::sync::Arc::new(audio)).is_ok());
    let ready = start.elapsed();
    let mut mix = Mix {
        enabled: true,
        ..Default::default()
    };
    mix.strips[0].solo = true;
    control.set(mix);
    let mut reader = Reader::new(44100);
    let render = Instant::now();
    let allocations = crate::looping::counted_allocations(|| {
        for i in 0..100_000 {
            reader.begin(&control, (i % 8000) as f64, true);
        }
    });
    let render_time = render.elapsed();
    assert_eq!(allocations, 0);
    let seek = Instant::now();
    loop {
        reader.begin(&control, (n - 1) as f64, true);
        if reader.blend > 0. {
            break;
        }
        assert!(seek.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(reader.frame, [0., 0.0000001]);
    eprintln!("synthetic frames={n}, full verification={validated:?}, buffer ready including verification={ready:?}, 100k pulls={render_time:?}, seek to end={:?}, render allocations={allocations}",seek.elapsed());
    let build = Instant::now();
    let index = proof.catalog_index(&|| false).unwrap().unwrap();
    let indexing = build.elapsed();
    let mut warm = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        let prepared = drdjpro_ui_spike::prepared_stems::IndexedDeck::open(
            temp.path(),
            index.media,
            &index.bytes,
            &|| false,
        )
        .unwrap();
        let audio = Audio::indexed(prepared, &|| false).unwrap();
        proof
            .identity()
            .verify_path(track.path(), &|| false)
            .unwrap();
        warm.push(start.elapsed());
        let reference = control.audio.get().unwrap();
        assert_eq!(audio.snapshot, reference.snapshot);
        assert_eq!(audio.frames(), n);
        assert_eq!(audio.peaks, reference.peaks);
        assert_eq!(audio.db, reference.db);
        assert_eq!(audio.similar, reference.similar);
        assert_eq!(audio.clipped, reference.clipped);
    }
    warm.sort_unstable();
    eprintln!("index build={indexing:?}, bytes={}, 30 warm indexed opens including source verification (no SQL or UI) p50={:?} p95={:?} max={:?}",index.bytes.len(),warm[14],warm[28],warm[29]);
}

#[cfg(windows)]
#[test]
fn prepared_window_volume_file_identity_survives_reopen_but_rejects_replacement() {
    use drdjpro_ui_spike::prepared_stems::DecodeSource;
    let temp = std::env::var_os("DRDJ_STEM_LONG_TEST_DIR")
        .map_or_else(tempfile::tempdir, tempfile::tempdir_in)
        .unwrap();
    let original = temp.path().join("source");
    let other = temp.path().join("other");
    fs::write(&original, b"identical").unwrap();
    fs::write(&other, b"identical").unwrap();
    let source = || DecodeSource::capture(&original, &|| false).unwrap();
    source().finish(&original).unwrap();
    assert!(source().finish(&other).is_err());
    let captured = source();
    fs::rename(&original, temp.path().join("moved")).unwrap();
    fs::rename(&other, &original).unwrap();
    assert!(captured.finish(&original).is_err());
}
