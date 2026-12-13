//! Generated Protocol Buffers. Use [`ForwardMessage`] when relaying binary
//! messages: typed Prost decoding intentionally discards unknown fields.
//! These allocating APIs belong on workers, never in audio callbacks.

/// UTC protobuf timestamp with Protobuf JSON support.
pub use pbjson_types::Timestamp;
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage};
use std::sync::OnceLock;
use thiserror::Error;

mod protocol;
pub use protocol::{respond, SCHEMA_VERSION};
mod presence;
mod validation;
pub use validation::{
    decode_checked, encode_checked, from_json_checked, to_json_checked, Contract,
};

include!(concat!(env!("OUT_DIR"), "/drdj.v1.rs"));
include!(concat!(env!("OUT_DIR"), "/drdj.v1.serde.rs"));

/// Explicit application limit, checked before allocating an encoded message.
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// Limit for one hour at the supported maximum of 240 BPM, including a beat at time zero.
pub const MAX_DETECTED_BEATS: usize = 14_401;

/// Validate the ordered, source-relative signal peaks carried by an analysis result.
pub fn valid_detected_beats(raw: &[u8], duration_ms: u32) -> bool {
    if raw.len() < 3 * 3 || raw.len() > MAX_DETECTED_BEATS * 3 || !raw.len().is_multiple_of(3) {
        return false;
    }
    let mut previous = None;
    for event in raw.chunks(3) {
        let packed = u32::from_le_bytes([event[0], event[1], event[2], 0]);
        let time_ms = (packed >> 4) * 5;
        if packed & 15 == 0 || time_ms >= duration_ms || previous.is_some_and(|p| p >= time_ms) {
            return false;
        }
        previous = Some(time_ms);
    }
    true
}
/// Check the compact, chronologically ordered source-time phrase proposals
/// shared by native library analysis and snapshot import.
pub fn valid_phrase_boundaries(boundaries: &[u32], duration_ms: Option<u32>) -> bool {
    boundaries.len() <= 7
        && boundaries.windows(2).all(|w| w[0] < w[1])
        && boundaries
            .iter()
            .all(|&ms| ms > 0 && duration_ms.is_some_and(|d| ms < d))
}
/// Binary descriptors compiled from the checked-in schema.
pub const FILE_DESCRIPTOR_SET: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/descriptor.bin"));

/// Codec failures, with Prost's field context for malformed wire data.
#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("message size {actual} exceeds {MAX_MESSAGE_BYTES} bytes")]
    TooLarge { actual: usize },
    #[error("invalid protobuf: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid JSON field {field}: {source}")]
    JsonField {
        field: String,
        source: serde_json::Error,
    },
    #[error("unknown message type {0}")]
    UnknownMessage(String),
    #[error("invalid field {field}: {reason}")]
    Validation { field: String, reason: &'static str },
}

fn check_size(actual: usize) -> Result<(), ProtoError> {
    if actual > MAX_MESSAGE_BYTES {
        Err(ProtoError::TooLarge { actual })
    } else {
        Ok(())
    }
}

/// Encode to binary without rounding floating-point fields.
pub fn encode<T: Message>(message: &T) -> Result<Vec<u8>, ProtoError> {
    check_size(message.encoded_len()).inspect_err(diagnostic)?;
    Ok(message.encode_to_vec())
}

/// Decode a typed message. Use [`ForwardMessage`] to retain unknown fields.
pub fn decode<T: Message + Default>(bytes: &[u8]) -> Result<T, ProtoError> {
    check_size(bytes.len()).inspect_err(diagnostic)?;
    T::decode(bytes)
        .map_err(ProtoError::from)
        .inspect_err(diagnostic)
}

/// Encode Protobuf JSON (base64 bytes, decimal-string u64, UTC timestamps).
pub fn to_json<T: serde::Serialize>(message: &T) -> Result<String, ProtoError> {
    serde_json::to_string(message)
        .map_err(ProtoError::from)
        .inspect_err(diagnostic)
}

/// Decode debugging JSON with an explicit input size limit.
pub fn from_json<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, ProtoError> {
    check_size(json.len()).inspect_err(diagnostic)?;
    let mut deserializer = serde_json::Deserializer::from_str(json);
    let message = serde_path_to_error::deserialize(&mut deserializer)
        .map_err(|error| ProtoError::JsonField {
            field: error.path().to_string(),
            source: error.into_inner(),
        })
        .inspect_err(diagnostic)?;
    deserializer
        .end()
        .map_err(ProtoError::from)
        .inspect_err(diagnostic)?;
    Ok(message)
}

fn diagnostic(error: &ProtoError) {
    match error {
        ProtoError::JsonField { field, .. } => {
            log::warn!(target: "drdj_proto", "invalid JSON field {field}")
        }
        ProtoError::Json(_) => log::warn!(target: "drdj_proto", "invalid JSON encoding"),
        other => log::warn!(target: "drdj_proto", "{other}"),
    }
}

/// Immutable binary relay retaining unknown fields, including nested ones.
/// JSON is not an unknown-field archive.
#[derive(Clone, Debug)]
pub struct ForwardMessage(DynamicMessage);

impl ForwardMessage {
    /// Decode using a fully qualified name, e.g. `drdj.v1.TrackMessage`.
    pub fn decode(name: &str, bytes: &[u8]) -> Result<Self, ProtoError> {
        check_size(bytes.len())?;
        static POOL: OnceLock<DescriptorPool> = OnceLock::new();
        let pool = POOL.get_or_init(|| {
            DescriptorPool::decode(FILE_DESCRIPTOR_SET)
                .expect("build-generated descriptor must be valid")
        });
        let descriptor = pool
            .get_message_by_name(name)
            .ok_or_else(|| ProtoError::UnknownMessage(name.to_owned()))?;
        Ok(Self(DynamicMessage::decode(descriptor, bytes)?))
    }

    /// Encode without discarding fields introduced by newer producers.
    pub fn encode(&self) -> Result<Vec<u8>, ProtoError> {
        encode(&self.0)
    }
}
