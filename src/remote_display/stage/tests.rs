use super::*;
use slint::Model;

fn setup() -> (AppWindow, Manager, Stage, tempfile::TempDir) {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let v = ui.global::<VisualManager>();
    v.set_opened(true);
    let c = ui.global::<RemoteControls>();
    c.set_supported(true);
    let tmp = super::super::visualizer::preset_directory();
    let mut m = Manager::default();
    for name in ["show", "private"] {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("same.milk"), "bad").unwrap();
        m.p.add(dir).unwrap();
    }
    m.p.source = Source::Folder(m.p.roots[0].id);
    let scan = Scan::start(m.p.roots.clone()).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(Some(c)) = scan.poll() {
            m.catalog = c;
            break;
        }
        assert!(Instant::now() < until);
        std::thread::yield_now()
    }
    m.refresh(&ui, true);
    (ui, m, Stage::default(), tmp)
}
#[test]
fn preview_and_pending_never_publish_and_failed_take_is_retryable() {
    let (ui, mut m, mut stage, _tmp) = setup();
    let v = ui.global::<VisualManager>();
    assert_eq!(v.get_rows().row_count(), 2);
    m.select(&ui, 1);
    assert!(!v.get_overlap());
    m.act(&ui, "preview");
    let private = m.preview.clone().unwrap();
    assert!(!m.order.pool().contains(&private));
    stage.preview = Some(private.clone());
    stage.other.set(private.path(&m.p.roots));
    stage.other.rgb = vec![77; 3];
    stage.live.set(None);
    stage.live.rgb = vec![33; 3];
    stage.start(
        &mut m,
        &ui,
        Wish::Take(Some(private)),
        false,
        Instant::now(),
    );
    assert!(stage.other.rgb.is_empty());
    assert_eq!(stage.live.rgb, [33; 3]);
    assert!(m.order.current().is_none());
    stage.failed(&mut m, &ui, "rejected".into());
    assert!(v.get_retry());
    assert_eq!(stage.live.rgb, [33; 3]);
    assert!(m.order.current().is_none());
    stage.retry();
    assert!(stage.queued.is_some());
    stage.stop();
    assert!(stage.queued.is_none());
}
#[test]
fn manual_preempts_and_offline_take_cannot_fall_back() {
    let (ui, mut m, mut stage, _tmp) = setup();
    let id = m.selected.clone().unwrap();
    stage.start(&mut m, &ui, Wish::Step(Step::Next), true, Instant::now());
    assert!(stage.pending.as_ref().unwrap().auto);
    stage.request(Wish::Take(None));
    assert!(stage.pending.is_none());
    stage.stop();
    m.catalog = Catalog::default();
    stage.start(&mut m, &ui, Wish::Take(Some(id)), false, Instant::now());
    assert!(stage.pending.is_none());
    assert!(!stage.live.active);
    assert!(!ui.global::<VisualManager>().get_error().is_empty());
}
#[test]
fn stale_pcm_is_never_replayed() {
    let mut s = Slot::default();
    s.set(None);
    s.feed(&[1., 2.]);
    s.oldest = Some(Instant::now() - Duration::from_millis(111));
    s.feed(&[3., 4.]);
    assert_eq!(s.pcm, [3., 4.]);
}
