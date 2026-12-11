//! Spec 6 FR-009 / SC-005 measurement. Run with --pairs to print each observation.
use drdjpro_ui_spike::{
    analysis::{
        keys::{CamelotKey, HarmonieWheel},
        wheel::MusicalKey,
    },
    compare_catalog_pair, KeyRating, KeyRelationView, PairFeatures,
};
use std::collections::BTreeMap;

// Explicit reference transcribed in chromatic tonic order (C = 0), independent
// of production key conversion. Enharmonic spellings denote the same tonic.
const KEYS: [[&str; 12]; 2] = [
    [
        "5A", "12A", "7A", "2A", "9A", "4A", "11A", "6A", "1A", "8A", "3A", "10A",
    ],
    [
        "8B", "3B", "10B", "5B", "12B", "7B", "2B", "9B", "4B", "11B", "6B", "1B",
    ],
];
const NOTES: [&str; 12] = [
    "C", "C#/Db", "D", "D#/Eb", "E", "F", "F#/Gb", "G", "G#/Ab", "A", "A#/Bb", "B",
];

struct Reference {
    code: &'static str,
    pitch: usize,
    number: u8,
    minor: bool,
}

impl Reference {
    fn accepts_notation(&self, notation: &str) -> bool {
        let suffix = if self.minor { " Minor" } else { " Major" };
        notation.strip_suffix(suffix).is_some_and(|notes| {
            notes
                .split('/')
                .all(|n| NOTES[self.pitch].split('/').any(|allowed| n == allowed))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rating {
    Perfect,
    Good,
    Fair,
    Poor,
}

fn reference(a: &Reference, b: &Reference, same_mode_steps: bool, tritone_poor: bool) -> Rating {
    let difference = a.number.abs_diff(b.number);
    let steps = difference.min(12 - difference);
    let comparable = !same_mode_steps || a.minor == b.minor;
    let tritone = a.pitch.abs_diff(b.pitch) == 6;
    if a.number == b.number || (comparable && steps == 1) {
        Rating::Perfect
    } else if tritone && tritone_poor {
        Rating::Poor
    } else if comparable && steps == 2 {
        Rating::Good
    } else if (comparable && steps == 3) || tritone {
        Rating::Fair
    } else {
        Rating::Poor
    }
}

type Groups = BTreeMap<String, [usize; 4]>;

fn observe(groups: &mut Groups, value: &str, rating: Rating) {
    groups.entry(value.to_owned()).or_default()[rating as usize] += 1;
}

// Even a label assignment chosen AFTER seeing the reference cannot outperform
// the most frequent label in each observable bucket. This is not an accuracy score.
fn upper_bound(groups: &Groups) -> usize {
    groups
        .values()
        .map(|counts| counts.iter().max().unwrap())
        .sum()
}

fn main() -> std::process::ExitCode {
    let print_pairs = std::env::args().skip(1).any(|s| s == "--pairs");
    let keys: Vec<_> = KEYS
        .iter()
        .enumerate()
        .flat_map(|(mode, codes)| {
            codes
                .iter()
                .enumerate()
                .map(move |(pitch, &code)| Reference {
                    code,
                    pitch,
                    minor: mode == 0,
                    number: code[..code.len() - 1].parse().unwrap(),
                })
        })
        .collect();
    let mut notation = 0;
    for key in &keys {
        let parsed = CamelotKey::parse(key.code).unwrap();
        let readable = parsed.to_standard();
        let optional = MusicalKey::from_camelot(key.code).unwrap();
        if parsed.to_string() == key.code
            && key.accepts_notation(&readable)
            && key.accepts_notation(optional.to_standard())
        {
            notation += 1;
        } else {
            println!(
                "notation mismatch {}: {} / {}",
                key.code,
                readable,
                optional.to_standard()
            );
        }
    }
    let qualify = |same_mode_steps: bool, tritone_poor: bool| {
        let mut desktop = Groups::new();
        let mut exact = 0;
        let mut intervals = 0;
        let mut wheel_model = Groups::new();
        let mut wheel_view = Groups::new();
        let wheel = HarmonieWheel::new();
        for a in &keys {
            for b in &keys {
                let expected = reference(a, b, same_mode_steps, tritone_poor);
                let visible = KeyRelationView::between_keys(
                    CamelotKey::parse(a.code),
                    CamelotKey::parse(b.code),
                );
                let actual = match visible.rating {
                    KeyRating::Perfect => Rating::Perfect,
                    KeyRating::Good => Rating::Good,
                    KeyRating::Fair => Rating::Fair,
                    KeyRating::Poor => Rating::Poor,
                    _ => panic!("missing visible class for {} to {}", a.code, b.code),
                };
                exact += usize::from(actual == expected);
                intervals += usize::from(
                    visible.up == ((12 + b.pitch - a.pitch) % 12) as i32
                        && visible.down == ((12 + a.pitch - b.pitch) % 12) as i32,
                );
                let features = |code: &str| PairFeatures {
                    key: Some(code.to_owned()),
                    ..Default::default()
                };
                let pair = compare_catalog_pair(&features(a.code), &features(b.code));
                let desktop_pct = format!("{:.0}", pair.key.expect("valid catalog keys") * 100.);
                let raw = wheel
                    .get_compatibility(
                        CamelotKey::parse(a.code).unwrap(),
                        CamelotKey::parse(b.code).unwrap(),
                    )
                    .compatibility
                    .to_string();
                let optional_score = MusicalKey::from_camelot(a.code)
                    .unwrap()
                    .compatibility_score(&MusicalKey::from_camelot(b.code).unwrap());
                let optional_pct = format!("{:.0}", optional_score * 100.);
                observe(&mut desktop, &desktop_pct, expected);
                observe(&mut wheel_model, &raw, expected);
                observe(&mut wheel_view, &optional_pct, expected);
                if print_pairs {
                    println!("pair\t{same_mode_steps}\t{tritone_poor}\t{}\t{}\t{expected:?}\t{actual:?}\t{desktop_pct}\t{raw}\t{optional_pct}", a.code,b.code);
                }
            }
        }
        let total = keys.len() * keys.len();
        println!("same_mode_steps={same_mode_steps} tritone_poor={tritone_poor}; columns Perfect,Good,Fair,Poor");
        for (name, groups) in [
            ("automix_numeric_pct", &desktop),
            ("wheel_domain", &wheel_model),
            ("optional_wheel_pct", &wheel_view),
        ] {
            let count: usize = groups.values().flatten().sum();
            assert_eq!(count, total);
            println!(
                "{name}: upper_bound={}/{total}; {groups:?}",
                upper_bound(groups)
            );
        }
        println!(
            "displayed class matches={exact}/{total}; directed intervals match={intervals}/{total}"
        );
        exact == total && intervals == total
    };
    println!("correct notation={notation}/24");
    let mut primary = false;
    for same_mode_steps in [true, false] {
        for tritone_poor in [false, true] {
            let sufficient = qualify(same_mode_steps, tritone_poor);
            if same_mode_steps && !tritone_poor {
                primary = sufficient;
            }
        }
    }
    if primary && notation == 24 {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
