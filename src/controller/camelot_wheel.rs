use super::*;
use crate::{CamelotWheelDialog, DialogPage, HarmonyViews, KeyBin, KeyRelationView, WheelKey};
use drdjpro_ui_spike::analysis::keys::{CamelotKey, KeyMode, MixTransition};

pub(super) fn key_at(index: i32) -> Option<CamelotKey> {
    let mode = match index {
        0..=11 => KeyMode::Minor,
        12..=23 => KeyMode::Major,
        _ => return None,
    };
    Some(CamelotKey {
        number: (index % 12 + 1) as u8,
        mode,
    })
}

fn wheel_keys() -> impl Iterator<Item = CamelotKey> {
    (0..24).filter_map(key_at)
}

pub(super) fn tint(key: CamelotKey) -> slint::Color {
    const COLORS: [u32; 24] = [
        0xd95168, 0xd97548, 0xb8893e, 0x9c9b36, 0x74a44a, 0x51a772, 0x3da293, 0x469fae, 0x618fc5,
        0x8284c8, 0xa773bb, 0xc26295, 0xfe7691, 0xffa07a, 0xf5bd74, 0xd9d777, 0xb5dc86, 0x88daa6,
        0x73d9c8, 0x78d5e5, 0x92beff, 0xb4aaff, 0xd99aed, 0xf38bc5,
    ];
    let rgb = COLORS[key.wheel_index().unwrap_or_default()];
    slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn balance(counts: &[usize; 24], known: usize) -> Option<u8> {
    if known == 0 {
        return None;
    }
    let entropy: f64 = counts
        .iter()
        .filter(|n| **n > 0)
        .map(|&n| {
            let p = n as f64 / known as f64;
            -p * p.log2()
        })
        .sum();
    Some((100.0 * entropy / 24_f64.log2()).round().clamp(0.0, 100.0) as u8)
}

fn select(ui: &AppWindow, reference: Option<CamelotKey>) {
    let dialog = ui.global::<CamelotWheelDialog>();
    let relations: Vec<_> = wheel_keys()
        .map(|key| KeyRelationView::between_keys(reference, Some(key)))
        .collect();
    dialog.set_relations(Rc::new(VecModel::from(relations)).into());
    let mut suggestions = Vec::new();
    if let Some(source) = reference {
        for key in wheel_keys() {
            let Some(relation) = source.relationship_to(key) else {
                continue;
            };
            let strategy = relation.mix_transition();
            let priority = match strategy {
                MixTransition::Perfect if source == key => 0,
                MixTransition::Perfect if source.mode == key.mode => 1,
                MixTransition::Perfect => 2,
                _ if source.mode != key.mode => continue,
                MixTransition::EnergyBoost => 3,
                MixTransition::EnergyDrop => 4,
                MixTransition::Dramatic if relation.semitones_up == 2 => 5,
                _ => continue,
            };
            suggestions.push((priority, key.wheel_index().unwrap_or_default() as i32));
        }
        suggestions.sort_unstable();
    }
    dialog.set_suggestions(
        Rc::new(VecModel::from(
            suggestions.into_iter().map(|(_, i)| i).collect::<Vec<_>>(),
        ))
        .into(),
    );
    dialog.set_selected(
        reference
            .and_then(CamelotKey::wheel_index)
            .map_or(-1, |i| i as i32),
    );
}

impl AudioController {
    pub(super) fn refresh_wheel(&self, ui: &AppWindow, keys: [Option<CamelotKey>; 2]) {
        let stack = ui.get_dialog_stack();
        if !stack
            .iter()
            .any(|page| matches!(page, DialogPage::CamelotWheel | DialogPage::HarmonicFinder))
        {
            return;
        }
        let overview = ui.global::<HarmonyViews>();
        let [a, b] = keys.map(|key| {
            key.and_then(CamelotKey::wheel_index)
                .map_or(-1, |i| i as i32)
        });
        if overview.get_key_a() != a || overview.get_key_b() != b {
            overview.set_key_a(a);
            overview.set_key_b(b);
            overview.set_pair(KeyRelationView::between_keys(keys[0], keys[1]));
        }
        overview.set_playing_a(ui.get_left_playing());
        overview.set_playing_b(ui.get_right_playing());
        overview.set_deck_a(ui.get_left_title());
        overview.set_deck_b(ui.get_right_title());
        overview.set_bpm_a(ui.get_left_bpm_caption());
        overview.set_bpm_b(ui.get_right_bpm_caption());
        if overview.get_mode() == 2 {
            self.publish_distribution(ui);
        }
    }

    fn publish_distribution(&self, ui: &AppWindow) {
        let snapshot = self.library.borrow().key_distribution();
        if self.wheel_distribution.replace(Some(snapshot)) == Some(snapshot) {
            return;
        }
        let (counts, total) = snapshot;
        let known: usize = counts.iter().sum();
        let bins: Vec<_> = wheel_keys()
            .enumerate()
            .map(|(i, key)| {
                let fraction = counts[i] as f64 / total.max(1) as f64;
                KeyBin {
                    index: i as i32,
                    code: format!(
                        "{} · {}{}",
                        key,
                        key.display_tonic(),
                        if key.mode == KeyMode::Minor { "m" } else { "" }
                    )
                    .into(),
                    count: counts[i].to_string().into(),
                    share: format!("{:.1}%", fraction * 100.0).into(),
                    fraction: fraction as f32,
                    tint: tint(key),
                }
            })
            .collect();
        let mut order: Vec<_> = (0..24).filter(|i| counts[*i] > 0).collect();
        order.sort_by_key(|i| (std::cmp::Reverse(counts[*i]), *i));
        let leaders = order
            .into_iter()
            .take(5)
            .map(|i| bins[i].clone())
            .collect::<Vec<_>>();
        let view = ui.global::<HarmonyViews>();
        view.set_bins(Rc::new(VecModel::from(bins)).into());
        view.set_leaders(Rc::new(VecModel::from(leaders)).into());
        view.set_coverage(format!("{known} / {total}").into());
        view.set_unknown(total.saturating_sub(known).to_string().into());
        let score = balance(&counts, known);
        view.set_balance_score(score.map_or(-1, i32::from));
        view.set_balance(score.map_or_else(|| "—".into(), |b| format!("{b} / 100").into()));
    }

    pub(super) fn wire_camelot_wheel(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.global::<HarmonyViews>().on_navigate(move |mode| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let view = ui.global::<HarmonyViews>();
            if !(0..=2).contains(&mode) {
                return;
            }
            if mode == 1 {
                if !c.storage_ready.get() {
                    return;
                }
                ui.close_dialog(DialogPage::CamelotWheel);
                ui.global::<crate::HarmonicFinderDialog>()
                    .invoke_open_finder();
            } else {
                let returning = ui
                    .get_dialog_stack()
                    .iter()
                    .any(|page| page == DialogPage::HarmonicFinder);
                c.close_harmonic_finder();
                if !ui
                    .get_dialog_stack()
                    .iter()
                    .any(|page| page == DialogPage::CamelotWheel)
                {
                    let wheel = ui.global::<CamelotWheelDialog>();
                    if returning && wheel.get_selected() >= 0 {
                        ui.open_dialog(DialogPage::CamelotWheel);
                    } else {
                        wheel.invoke_open_wheel(wheel.get_notation());
                    }
                }
                if mode == 2 {
                    c.publish_distribution(&ui);
                }
            }
            view.set_mode(mode);
        });
        let weak = Rc::downgrade(self);
        ui.global::<HarmonyViews>().on_find_key(move |index| {
            if let Some(c) = weak.upgrade() {
                if !c.storage_ready.get() {
                    return;
                }
                if let (Some(ui), Some(key)) = (c.ui.upgrade(), key_at(index)) {
                    select(&ui, Some(key));
                }
                c.find_wheel_key(index);
            }
        });
        let dialog = ui.global::<CamelotWheelDialog>();
        let keys: Vec<_> = wheel_keys()
            .map(|key| {
                let note = key.display_tonic();
                let major = key.mode == KeyMode::Major;
                WheelKey {
                    tint: tint(key),
                    number: i32::from(key.number),
                    major,
                    camelot: key.to_string().into(),
                    open_key: key.to_open_key().unwrap_or_default().into(),
                    note: note.into(),
                    short_note: if major {
                        note.into()
                    } else {
                        format!("{note}m").into()
                    },
                }
            })
            .collect();
        let labels: Vec<slint::SharedString> = std::iter::once("—".into())
            .chain(
                keys.iter()
                    .map(|key| format!("{} · {}", key.camelot, key.short_note).into()),
            )
            .collect();
        dialog.set_picker_labels(Rc::new(VecModel::from(labels)).into());
        dialog.set_keys(Rc::new(VecModel::from(keys)).into());
        let weak = Rc::downgrade(self);
        dialog.on_open_wheel(move |notation| {
            let Some(controller) = weak.upgrade() else {
                return;
            };
            let Some(ui) = controller.ui.upgrade() else {
                return;
            };
            if ui.get_dialog_stack().row_count() != 0 {
                return;
            }
            let dialog = ui.global::<CamelotWheelDialog>();
            let selected = controller
                .library
                .borrow()
                .track_by_id(ui.get_selected_track())
                .and_then(|track| track.effective_key());
            dialog.set_notation(notation.clamp(0, 2));
            select(&ui, selected);
            ui.global::<HarmonyViews>().set_mode(0);
            ui.open_dialog(DialogPage::CamelotWheel);
        });
        let view = ui.as_weak();
        let selection_timer = slint::Timer::default();
        dialog.on_select_key(move |index| {
            let view = view.clone();
            selection_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(12),
                move || {
                    if let (Some(ui), Some(key)) = (view.upgrade(), key_at(index)) {
                        if ui.global::<HarmonyViews>().get_mode() == 0
                            && ui
                                .get_dialog_stack()
                                .iter()
                                .any(|page| page == DialogPage::CamelotWheel)
                            && ui.global::<CamelotWheelDialog>().get_selected() != index
                        {
                            select(&ui, Some(key));
                        }
                    }
                },
            );
        });
        let view = ui.as_weak();
        dialog.on_move_selection(move |step, ring| {
            let Some(ui) = view.upgrade() else { return };
            let selected = ui.global::<CamelotWheelDialog>().get_selected();
            let index = if key_at(selected).is_some() {
                selected
            } else {
                11
            };
            let major = if ring == 0 { index >= 12 } else { ring > 0 };
            let position = (index % 12 + step.clamp(-1, 1)).rem_euclid(12);
            select(&ui, key_at(if major { position + 12 } else { position }));
        });
        let view = ui.as_weak();
        dialog.on_dismiss(move || {
            if let Some(ui) = view.upgrade() {
                ui.close_dialog(DialogPage::CamelotWheel);
            }
        });
    }
}
