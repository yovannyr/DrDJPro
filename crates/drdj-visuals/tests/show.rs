use drdj_visuals::*;
use std::{
    collections::HashSet,
    fs,
    time::{Duration, Instant},
};
fn scan(p: &Profile) -> Catalog {
    let s = Scan::start(p.roots.clone()).unwrap();
    let now = Instant::now();
    loop {
        match s.poll() {
            Ok(Some(c)) => return c,
            Err(std::sync::mpsc::TryRecvError::Empty) if now.elapsed().as_secs() < 90 => {
                std::thread::sleep(Duration::from_millis(5))
            }
            x => panic!("{x:?}"),
        }
    }
}

fn preset_directory() -> tempfile::TempDir {
    // macOS may expose TMPDIR through /var -> /private/var. Resolve only
    // the test fixture's parent. The scanner must still reject linked paths.
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

#[cfg(unix)]
#[test]
fn linked_ancestor_blocks_preset_scan() {
    let tmp = preset_directory();
    let real = tmp.path().join("real");
    let alias = tmp.path().join("alias");
    fs::create_dir_all(real.join("presets")).unwrap();
    fs::write(real.join("presets/test.milk"), []).unwrap();
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let mut profile = Profile::default();
    profile.add(alias.join("presets")).unwrap();
    let catalog = scan(&profile);
    assert!(catalog.entries.is_empty());
    assert!(
        catalog.errors.iter().any(|e| e.contains("Link:")),
        "{:?}",
        catalog.errors
    );
}

#[test]
fn nested_offline_and_profile() {
    let tmp = preset_directory();
    let dir = tmp.path();
    let sub = dir.join("sub");
    fs::create_dir(&sub).unwrap();
    for file in ["sub/test.MiLk", "test.MiLk", "sub/test.zip"] {
        fs::write(dir.join(file), "").unwrap()
    }
    let mut p = Profile::default();
    let a = p.add(dir.into()).unwrap();
    let b = p.add(sub.clone()).unwrap();
    let c = scan(&p);
    assert_eq!(c.entries.len(), 2, "{:?}", c.errors);
    p.source = Source::Folder(b);
    let ids = c.pool(&p);
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0].root, a);
    p.toggle(ids[0].clone());
    let mut preserved = scan(&p);
    let mut remaining = p.clone();
    remaining.remove(a, &preserved);
    preserved.retain_roots(&remaining.roots);
    assert_eq!(preserved.entries.len(), 1);
    assert_eq!(preserved.entries[0].id.root, b);
    let mut multi = p.clone();
    let top = dir.join("sub/deeper");
    fs::create_dir(&top).unwrap();
    fs::write(top.join("x.milk"), []).unwrap();
    let third = multi.add(top).unwrap();
    let catalog = scan(&multi);
    multi.source = Source::Folder(third);
    multi.toggle(catalog.pool(&multi)[0].clone());
    multi.remove(b, &catalog);
    multi.remove(a, &catalog);
    assert_eq!(multi.favorites.first().unwrap().root, third);
    fs::remove_file(dir.join("sub/deeper/x.milk")).unwrap();
    p.remove(a, &c);
    assert_eq!(p.favorites.first().unwrap().root, b);
    p.source = Source::Favorites;
    let path = dir.join("manager.json");
    p.save(&path).unwrap();
    let mut bad = p.clone();
    bad.seconds = 0;
    assert!(bad.save(&path).is_err());
    assert_eq!(Profile::load(&path).unwrap().0, p);
    let other = dir.join("other");
    fs::rename(&sub, &other).unwrap();
    let c = scan(&p);
    assert!(c.pool(&p).is_empty());
    assert!(!c.errors.is_empty());
    p.relocate(b, other).unwrap();
    assert_eq!(scan(&p).pool(&p).len(), 1);
    fs::write(&path, "broken").unwrap();
    let (p, backup) = Profile::load(&path).unwrap();
    assert_eq!(p, Profile::default());
    assert_eq!(fs::read(backup.unwrap()).unwrap(), b"broken");
}
#[test]
fn shuffle_rounds_and_navigation() {
    let ids: Vec<_> = (0..7)
        .map(|i| Id {
            root: 1,
            relative: format!("{i}.milk").into(),
        })
        .collect();
    let mut o = Order::seed(43);
    o.update(ids.clone(), true, true);
    assert!(o.candidates(Step::Previous).is_empty());
    for _ in 0..15 {
        let mut round = HashSet::new();
        for _ in &ids {
            let id = o.candidates(Step::Next)[0].clone();
            assert_ne!(Some(&id), o.current());
            assert!(round.insert(id.clone()));
            o.commit(Some(id), Step::Next)
        }
    }
    let last = o.current().cloned();
    let prev = o.candidates(Step::Previous)[0].clone();
    o.commit(Some(prev), Step::Previous);
    assert_eq!(o.candidates(Step::Next).first(), last.as_ref());
    o.update(ids.clone(), false, true);
    o.commit(Some(ids[0].clone()), Step::Direct);
    assert_eq!(o.candidates(Step::Previous).first(), ids.last());
    o.update(ids[..1].into(), true, true);
    assert!(o.candidates(Step::Next).is_empty());
}
#[test]
fn beat_and_blend() {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let b = Beat {
        at: now,
        period: Duration::from_millis(500),
        level: 1.,
        leader: false,
    };
    let r = reference(
        [
            Some(b),
            Some(Beat {
                level: 0.1,
                leader: true,
                ..b
            }),
        ],
        BeatSource::Auto,
        None,
    );
    assert_eq!(r.unwrap().0, 1);
    let mut g = Gate::default();
    assert!(!g.ready(at(29990), at(30000), r, Duration::ZERO));
    assert!(g.ready(at(30023), at(30000), r, Duration::ZERO));
    assert!(g.ready(
        at(30023),
        at(30000),
        Some((
            0,
            Beat {
                period: Duration::ZERO,
                ..b
            }
        )),
        Duration::ZERO
    ));
    for t in [30200, 30498, 30501] {
        assert_eq!(g.ready(at(t), at(30200), r, Duration::ZERO), t >= 30500)
    }
    assert!(Gate::default().ready(at(30001), at(30000), r, Duration::ZERO));
    assert!(Gate::default().ready(at(32200), at(30200), r, Duration::ZERO));
    let mut clock = Clock::default();
    clock.start(now, 30);
    assert_eq!(clock.remaining(at(90000)), Some(Duration::ZERO));
    clock.stop();
    assert_eq!(clock.due(), None);
    let mut out = vec![];
    for (t, v) in [(0, 0), (500, 128), (1000, 255)] {
        assert!(blend(&[0], &[255], at(t) - now, at(1000) - now, &mut out));
        assert_eq!(out, [v])
    }
}
#[test]
fn large_catalog() {
    let tmp = preset_directory();
    let mut p = Profile::default();
    p.add(tmp.path().into()).unwrap();
    for i in 0..10000 {
        fs::write(tmp.path().join(format!("{i}.milk")), []).unwrap()
    }
    drop(Scan::start(p.roots.clone()).unwrap());
    let catalog = scan(&p);
    assert_eq!(catalog.entries.len(), 10000, "{:?}", catalog.errors);
}
