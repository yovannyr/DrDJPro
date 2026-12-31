use super::*;

const BUDGET: u64 = 2 << 20;
const INPUT: &[u8] = b"source";

fn stage(cache: &Path, samples: &[[f32; 8]]) -> Result<Writer> {
    let mut writer = Writer::new(cache, BUDGET)?;
    for chunk in samples.chunks(BLOCK + 1) {
        writer.push(chunk, &|| false)?;
    }
    Ok(writer)
}

fn publish(cache: &Path, samples: &[[f32; 8]]) -> Result<PreparedStems> {
    let source = cache.join("source");
    fs::write(&source, INPUT)?;
    stage(cache, samples)?.publish(&source, Sha256::digest(INPUT).into(), &|| false)
}

fn reopen(cache: &Path) -> Result<PreparedStems> {
    PreparedStems::cached_for(
        &mut File::open(cache.join("source"))?,
        cache,
        &PROFILE,
        || false,
    )
}

#[test]
fn lossless_stereo_impulses_reopen_at_exact_sample_across_blocks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let mut frames = vec![[0.; 8]; BLOCK * 2 + 9];
    for (i, sample) in [
        1.25, -0.75, 0.0000001, -0.0000001, 0.51, 0.33333, -0.2, -1.02,
    ]
    .into_iter()
    .enumerate()
    {
        frames[BLOCK - 3 + i][i] = sample;
        frames[BLOCK * 2 + 8][i] = sample;
    }
    let prepared = publish(cache, &frames)?;
    let proof = prepared.proof();
    let root = prepared.path.clone();
    drop(prepared);
    proof.verify(&|| false)?;
    for i in 0..4 {
        let expected: Vec<u8> = frames
            .iter()
            .flat_map(|frame| frame[2 * i..2 * i + 2].iter().flat_map(|x| x.to_le_bytes()))
            .collect();
        assert_eq!(fs::read(root.join(filename(i)))?, expected);
    }
    let hit = reopen(cache)?;
    assert_eq!(hit.frame_count(), frames.len() as u64);
    let mut actual = Vec::new();
    hit.visit_f32(
        || false,
        |block| {
            actual.extend_from_slice(block);
            Ok(())
        },
    )?;
    assert_eq!(actual, frames);
    let mut window = Vec::new();
    reopen(cache)?.visit_window(
        crate::media::stems::VoiceCategory::Drums,
        90,
        5,
        || false,
        |block| {
            window.extend_from_slice(block);
            Ok(())
        },
    )?;
    assert_eq!(
        window,
        frames[3969..4189]
            .iter()
            .flat_map(|f| [f[2], f[3]])
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn lossless_rejects_bad_manifest_and_incompatible_identity() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let manifest = publish(cache, &[[0.; 8]; 3])?.path.join(MANIFEST);
    let good = fs::read(&manifest)?;
    for field in 0..10 {
        let mut m: Manifest = serde_json::from_slice(&good)?;
        match field {
            0 => m.payloads[1].role = "vocals".into(),
            1 => m.payloads[2].file = "../bass.f32le".into(),
            2 => m.frames += 1,
            3 => m.offset_frames = 1,
            4 => m.channels_per_stem = 1,
            5 => m.sample_rate = 48000,
            6 => m.weights_sha256[3].clear(),
            7 => m.media_sha256[0] ^= 1,
            8 => m.duration_us += 1,
            _ => m.quality_status = "approved".into(),
        }
        fs::write(&manifest, serde_json::to_vec(&m)?)?;
        assert!(reopen(cache).is_err(), "field {field}");
    }
    fs::write(&manifest, good)?;
    fs::write(cache.join("source"), b"change")?;
    assert!(reopen(cache).is_err());
    Ok(())
}

#[test]
fn lossless_rejects_tampering_nan_short_and_absent_payload() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let prepared = publish(cache, &[[0.; 8]; 5])?;
    let root = prepared.path.clone();
    let file = root.join(filename(2));
    let proof = prepared.proof();
    let mut bytes = fs::read(&file)?;
    bytes[1] ^= 1;
    fs::write(&file, &bytes)?;
    assert!(prepared.visit_f32(|| false, |_| Ok(())).is_err());
    assert!(proof.verify(&|| false).is_err());
    assert!(reopen(cache).is_err());
    let manifest = root.join(MANIFEST);
    let mut m: Manifest = serde_json::from_slice(&fs::read(&manifest)?)?;
    bytes[..4].copy_from_slice(&f32::NAN.to_le_bytes());
    m.payloads[2].sha256 = Sha256::digest(&bytes).into();
    fs::write(&file, &bytes)?;
    fs::write(&manifest, serde_json::to_vec(&m)?)?;
    assert!(Bundle::open(&root, proof.identity(), &|| false)
        .err()
        .unwrap()
        .to_string()
        .contains("Non-finite"));
    fs::write(&file, [0; 32])?;
    assert!(reopen(cache).is_err());
    fs::remove_file(file)?;
    assert!(reopen(cache).is_err());
    Ok(())
}

#[test]
fn lossless_never_publishes_invalid_or_cancelled_output() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let source = cache.join("source");
    fs::write(&source, INPUT)?;
    let media = Sha256::digest(INPUT).into();
    assert!(stage(cache, &[[f32::INFINITY; 8]]).is_err());
    assert!(stage(cache, &[[0.; 8]])?
        .publish(&source, media, &|| true)
        .is_err());
    assert!(stage(cache, &[])?
        .publish(&source, media, &|| false)
        .is_err());
    fs::write(&source, b"change")?;
    assert!(stage(cache, &[[0.; 8]])?
        .publish(&source, media, &|| false)
        .is_err());
    assert_eq!(fs::read_dir(cache)?.count(), 1);
    Ok(())
}

#[test]
fn lossless_rejects_replaced_manifest_during_catalog_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let prepared = publish(dir.path(), &[[0.; 8]; 5])?;
    let proof = prepared.proof();
    let manifest = prepared.path.join(MANIFEST);
    drop(prepared);
    let polls = std::cell::Cell::new(0);
    let result = proof.verify(&|| {
        polls.set(polls.get() + 1);
        // PackageProof, Bundle::open, then first block in Bundle::read.
        if polls.get() == 3 {
            fs::write(&manifest, b"{}").unwrap();
        }
        false
    });
    assert!(result.unwrap_err().to_string().contains("manifest changed"));
    Ok(())
}

#[test]
fn lossless_rechecks_source_after_publication_scan() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let source = cache.join("source");
    fs::write(&source, INPUT)?;
    let media = Sha256::digest(INPUT).into();
    let target = path(cache, &media);
    let changed = std::cell::Cell::new(false);
    let result = stage(cache, &[[0.; 8]])?.publish(&source, media, &|| {
        if target.exists() && !changed.replace(true) {
            fs::write(&source, b"change").unwrap();
        }
        false
    });
    assert!(changed.get());
    assert!(result.err().unwrap().to_string().contains("source changed"));
    assert!(reopen(cache).is_err());
    Ok(())
}

#[test]
fn lossless_recovers_even_if_cleanup_itself_is_interrupted() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let partial = cache.join(PARTIAL);
    let slot = path(cache, &[2; 32]);
    for root in [&partial, &slot] {
        fs::create_dir(root)?;
        File::create_new(root.join(PENDING))?;
    }
    recover(cache)?;
    assert!(!slot.exists() && !partial.exists());
    let published = publish(cache, &[[0.25; 8]])?.path;
    File::create_new(published.join(PENDING))?;
    assert!(reopen(cache).is_err());
    recover(cache)?;
    assert!(!published.exists());
    Ok(())
}

#[test]
fn deck_pages_keep_exact_signal_and_reject_late_damage_at_random_offsets() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let frames: Vec<[f32; 8]> = (0..BLOCK * 6 + 19)
        .map(|i| std::array::from_fn(|ch| (i * 8 + ch) as f32 * 0.0000071 - 0.7))
        .collect();
    let hit = publish(dir.path(), &frames)?;
    let root = hit.path.clone();
    let mut analyzed = 0;
    let mut pages = hit.deck_pages(&|| false, |block| analyzed += block.len())?;
    assert_eq!(analyzed, frames.len());
    assert_eq!(pages.count(), 7);
    for page in [6, 0, 1, 5, 4, 0] {
        let start = BLOCK * page;
        assert_eq!(
            pages.load(page)?,
            &frames[start..frames.len().min(start + BLOCK)]
        );
    }
    assert!(pages.load(7).is_err());
    assert!(pages.load(usize::MAX).is_err());
    assert!(reopen(dir.path())?
        .deck_pages(&|| true, |_| panic!("cancelled"))
        .is_err());
    let file = root.join(filename(3));
    let mut bytes = fs::read(&file)?;
    bytes[BLOCK * 8 * 3 + 2] ^= 1;
    fs::write(&file, bytes)?;
    assert!(pages.load(3).is_err());
    assert_eq!(pages.load(0)?, &frames[..BLOCK]);
    Ok(())
}

#[test]
fn indexed_deck_requires_exact_snapshot_and_checks_pages_after_open() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let frames = vec![[0.25; 8]; BLOCK * 2 + 1];
    let prepared = publish(dir.path(), &frames)?;
    let proof = prepared.proof();
    assert!(proof.catalog_index(&|| true).is_err());
    let index = proof.catalog_index(&|| false)?.unwrap();
    let open = |bytes: &[u8]| IndexedDeck::open(dir.path(), index.media, bytes, &|| false);
    assert!(open(&[]).is_err());
    assert!(open(&index.bytes[1..]).is_err());
    let mut broken = index.bytes.clone();
    broken[300] ^= 1;
    assert!(open(&broken).is_err());
    assert!(IndexedDeck::open(dir.path(), [1; 32], &index.bytes, &|| false).is_err());
    assert!(IndexedDeck::open(dir.path(), index.media, &index.bytes, &|| true).is_err());
    let mut deck = open(&index.bytes)?;
    assert_eq!(deck.frames, frames.len() as u64);
    assert_eq!(deck.levels.peaks[0], [0.25; 192]);
    assert_eq!(deck.snapshot, prepared.snapshot());
    assert_eq!(deck.pages.load(2)?, &frames[BLOCK * 2..]);
    let file = prepared.path.join(filename(3));
    let mut payload = fs::read(&file)?;
    payload[BLOCK * 8] ^= 1;
    fs::write(&file, payload)?;
    assert_eq!(deck.pages.load(0)?, &frames[..BLOCK]);
    assert!(deck.pages.load(1).is_err());
    assert!(proof.catalog_index(&|| false).is_err());
    fs::write(&file, [0; 8])?;
    assert!(open(&index.bytes).is_err());
    Ok(())
}
