//! Explicit local installation checks. Run before opening a library, device or UI.
use drdjpro_ui_spike::prepared_stems::PreparedStems;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

type Report = Result<Value, Box<dyn std::error::Error>>;

pub(super) fn dispatch() -> Option<Report> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next()?;
    match command.to_str()? {
        "--stem-build-info" if args.next().is_none() => Some(Ok(json!({
            "schema": 1,
            "mlImport": cfg!(feature = "ml-import"),
            "manifestPin": option_env!("DRDJ_STEM_MANIFEST_SHA256").is_some(),
            "onLoadRecord": option_env!("DRDJ_ON_LOAD_APPROVAL").is_some(),
            "onDemandRecord": option_env!("DRDJ_ON_DEMAND_APPROVAL").is_some(),
        }))),
        "--verify-stem-cache" => Some(match (args.next(), args.next()) {
            (Some(source), None) => verify(Path::new(&source)),
            _ => Err("Expected one original for v4 cache validation".into()),
        }),
        "--stem-build-info" => Some(Err("Unexpected build info arguments".into())),
        _ => None,
    }
}

// Read the entire verified snapshot on the command thread. No inference,
// decoder, catalog writes, export or access to the user's playback settings.
fn verify(source: &Path) -> Report {
    let cached = PreparedStems::cached_path(source, || false)?;
    if !cached.proof().is_lossless() {
        return Err("Expected a v4 prepared stem package".into());
    }
    let identity = cached.identity();
    let expected = cached.frame_count();
    let mut frames = 0u64;
    let mut pcm = Sha256::new();
    cached.visit_f32(
        || false,
        |block| {
            frames += block.len() as u64;
            for frame in block {
                for sample in frame {
                    pcm.update(sample.to_le_bytes());
                }
            }
            Ok(())
        },
    )?;
    if frames != expected {
        return Err("Stem frame count mismatch".into());
    }
    identity.verify_path(source, &|| false)?;
    Ok(json!({
        "schema": 4,
        "frames": frames,
        "pcmSha256": format!("{:x}", pcm.finalize()),
    }))
}
