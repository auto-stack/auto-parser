use crate::error::{CoreError, Result};

/// Binary container magic for compiled dialect payloads (`APD1`).
pub const APD_MAGIC: &[u8; 4] = b"APD1";

/// Flag indicating this dialect package expects a companion pure-compute `lower.abc`.
pub const APD_FLAG_HAS_LOWER_ABC: u16 = 0x0001;

const APD_KNOWN_FLAGS: u16 = APD_FLAG_HAS_LOWER_ABC;

/// Hard upper bound on serialized `APD1` container bytes (aligned with `auto-ape`).
pub const MAX_APD_PAYLOAD_BYTES: usize = 256 * 1024;

const MAX_HEADER_STR_BYTES: usize = 256;
const BLAKE3_LEN: usize = 32;

/// Layer-A container binding a validated `dialect.at` source to an exact `GrammarId`.
///
/// Semantic compilation and validation (`dialect.at` -> `DialectProgram`) live in
/// `auto-parser-dialect`; `auto-parser-core` only enforces framing, checksums, and
/// `grammar_id` binding consistency with zero semantic/HIR dependencies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApdArtifact {
    pub schema_version: u16,
    pub flags: u16,
    pub grammar_id: String,
    pub dialect_id: String,
    pub profile: String,
    pub source_blake3: [u8; BLAKE3_LEN],
    pub dialect_source: String,
}

impl ApdArtifact {
    /// Constructs a new `ApdArtifact` and computes `source_blake3`.
    pub fn new(
        schema_version: u16,
        grammar_id: impl Into<String>,
        dialect_id: impl Into<String>,
        profile: impl Into<String>,
        dialect_source: impl Into<String>,
        has_lower_abc: bool,
    ) -> Result<Self> {
        if schema_version != 1 && schema_version != 2 {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported APD1 schema version `{schema_version}` (expected 1 or 2)"
            )));
        }
        let grammar_id = grammar_id.into();
        let dialect_id = dialect_id.into();
        let profile = profile.into();
        let dialect_source = dialect_source.into();
        validate_header_str("grammar_id", &grammar_id)?;
        validate_header_str("dialect_id", &dialect_id)?;
        validate_header_str("profile", &profile)?;
        if dialect_source.is_empty() {
            return Err(CoreError::InvalidContainer(
                "APD1 dialect_source must not be empty".into(),
            ));
        }
        let source_blake3 = *blake3::hash(dialect_source.as_bytes()).as_bytes();
        let flags = if has_lower_abc {
            APD_FLAG_HAS_LOWER_ABC
        } else {
            0
        };
        Ok(Self {
            schema_version,
            flags,
            grammar_id,
            dialect_id,
            profile,
            source_blake3,
            dialect_source,
        })
    }

    pub fn has_lower_abc(&self) -> bool {
        self.flags & APD_FLAG_HAS_LOWER_ABC != 0
    }

    /// Encodes the container deterministically in little-endian framing with a trailing
    /// 32-byte BLAKE3 integrity digest over all preceding bytes.
    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.schema_version != 1 && self.schema_version != 2 {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported APD1 schema version `{}`",
                self.schema_version
            )));
        }
        if self.flags & !APD_KNOWN_FLAGS != 0 {
            return Err(CoreError::InvalidContainer(format!(
                "unknown APD1 flag bits `0x{:04x}`",
                self.flags
            )));
        }
        validate_header_str("grammar_id", &self.grammar_id)?;
        validate_header_str("dialect_id", &self.dialect_id)?;
        validate_header_str("profile", &self.profile)?;

        let mut buf = Vec::with_capacity(
            4 + 2 + 2 + 2 + 2 + 2 + 4 + 32
                + self.grammar_id.len()
                + self.dialect_id.len()
                + self.profile.len()
                + self.dialect_source.len()
                + BLAKE3_LEN,
        );
        buf.extend_from_slice(APD_MAGIC);
        buf.extend_from_slice(&self.schema_version.to_le_bytes());
        buf.extend_from_slice(&self.flags.to_le_bytes());
        buf.extend_from_slice(&(self.grammar_id.len() as u16).to_le_bytes());
        buf.extend_from_slice(&(self.dialect_id.len() as u16).to_le_bytes());
        buf.extend_from_slice(&(self.profile.len() as u16).to_le_bytes());
        buf.extend_from_slice(&(self.dialect_source.len() as u32).to_le_bytes());
        buf.extend_from_slice(&self.source_blake3);
        buf.extend_from_slice(self.grammar_id.as_bytes());
        buf.extend_from_slice(self.dialect_id.as_bytes());
        buf.extend_from_slice(self.profile.as_bytes());
        buf.extend_from_slice(self.dialect_source.as_bytes());

        let container_hash = blake3::hash(&buf);
        buf.extend_from_slice(container_hash.as_bytes());
        if buf.len() > MAX_APD_PAYLOAD_BYTES {
            return Err(CoreError::InvalidContainer(format!(
                "APD1 container size {} exceeds limit {}",
                buf.len(),
                MAX_APD_PAYLOAD_BYTES
            )));
        }
        Ok(buf)
    }

    /// Strictly decodes and verifies an `APD1` container (magic, flags, bounds, UTF-8,
    /// trailing container BLAKE3, inner source BLAKE3, zero trailing bytes).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        const FIXED_HEADER_LEN: usize = 4 + 2 + 2 + 2 + 2 + 2 + 4 + BLAKE3_LEN;
        if bytes.len() > MAX_APD_PAYLOAD_BYTES {
            return Err(CoreError::InvalidContainer(format!(
                "APD1 container size {} exceeds limit {}",
                bytes.len(),
                MAX_APD_PAYLOAD_BYTES
            )));
        }
        if bytes.len() < FIXED_HEADER_LEN + BLAKE3_LEN {
            return Err(CoreError::InvalidContainer(
                "truncated APD1 container".into(),
            ));
        }
        if &bytes[0..4] != APD_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid APD1 magic header".into(),
            ));
        }

        let body_len = bytes.len() - BLAKE3_LEN;
        let expected_container_hash = &bytes[body_len..];
        let actual_container_hash = blake3::hash(&bytes[..body_len]);
        if actual_container_hash.as_bytes() != expected_container_hash {
            return Err(CoreError::InvalidContainer(
                "APD1 container BLAKE3 checksum mismatch".into(),
            ));
        }

        let schema_version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if schema_version != 1 && schema_version != 2 {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported APD1 schema version `{schema_version}`"
            )));
        }
        let flags = u16::from_le_bytes([bytes[6], bytes[7]]);
        if flags & !APD_KNOWN_FLAGS != 0 {
            return Err(CoreError::InvalidContainer(format!(
                "unknown reserved APD1 flags `0x{flags:04x}`"
            )));
        }
        let gid_len = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
        let did_len = u16::from_le_bytes([bytes[10], bytes[11]]) as usize;
        let prof_len = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
        let src_len = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]) as usize;

        let mut source_blake3 = [0u8; BLAKE3_LEN];
        source_blake3.copy_from_slice(&bytes[18..50]);

        let expected_body_len = FIXED_HEADER_LEN
            .checked_add(gid_len)
            .and_then(|v| v.checked_add(did_len))
            .and_then(|v| v.checked_add(prof_len))
            .and_then(|v| v.checked_add(src_len))
            .ok_or_else(|| CoreError::InvalidContainer("APD1 length overflow".into()))?;
        if expected_body_len != body_len {
            return Err(CoreError::InvalidContainer(format!(
                "APD1 length mismatch: header declares {expected_body_len} body bytes, found {body_len}"
            )));
        }

        let mut off = FIXED_HEADER_LEN;
        let grammar_id = read_utf8(&bytes[off..off + gid_len], "grammar_id")?;
        off += gid_len;
        let dialect_id = read_utf8(&bytes[off..off + did_len], "dialect_id")?;
        off += did_len;
        let profile = read_utf8(&bytes[off..off + prof_len], "profile")?;
        off += prof_len;
        let dialect_source = read_utf8(&bytes[off..off + src_len], "dialect_source")?;

        validate_header_str("grammar_id", &grammar_id)?;
        validate_header_str("dialect_id", &dialect_id)?;
        validate_header_str("profile", &profile)?;
        if dialect_source.is_empty() {
            return Err(CoreError::InvalidContainer(
                "APD1 dialect_source must not be empty".into(),
            ));
        }

        let actual_src_hash = blake3::hash(dialect_source.as_bytes());
        if actual_src_hash.as_bytes() != &source_blake3 {
            return Err(CoreError::InvalidContainer(
                "APD1 inner source BLAKE3 mismatch".into(),
            ));
        }

        Ok(Self {
            schema_version,
            flags,
            grammar_id,
            dialect_id,
            profile,
            source_blake3,
            dialect_source,
        })
    }

    /// Asserts that this dialect container binds to `expected_grammar_id`.
    pub fn verify_against_grammar_id(&self, expected_grammar_id: &str) -> Result<()> {
        if self.grammar_id != expected_grammar_id {
            return Err(CoreError::InvalidContainer(format!(
                "APD1 grammar_id mismatch: dialect expects `{}`, grammar is `{expected_grammar_id}`",
                self.grammar_id
            )));
        }
        Ok(())
    }
}

fn validate_header_str(label: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_HEADER_STR_BYTES {
        return Err(CoreError::InvalidContainer(format!(
            "APD1 `{label}` length must be in 1..={MAX_HEADER_STR_BYTES}"
        )));
    }
    if !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(CoreError::InvalidContainer(format!(
            "APD1 `{label}` must contain only printable ASCII without whitespace"
        )));
    }
    Ok(())
}

fn read_utf8(slice: &[u8], label: &str) -> Result<String> {
    std::str::from_utf8(slice)
        .map(str::to_string)
        .map_err(|e| CoreError::InvalidContainer(format!("invalid UTF-8 in APD1 `{label}`: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apd1_roundtrip_and_negative_controls() {
        let art = ApdArtifact::new(
            2,
            "gid-demo-1234",
            "demo-dialect",
            "auto",
            "dialect(version: 2, grammar: \"demo\", profile: \"auto\") {}",
            true,
        )
        .unwrap();
        let bytes = art.encode().unwrap();
        let decoded = ApdArtifact::decode(&bytes).unwrap();
        assert_eq!(decoded, art);
        assert!(decoded.has_lower_abc());
        decoded.verify_against_grammar_id("gid-demo-1234").unwrap();
        assert!(decoded.verify_against_grammar_id("gid-other").is_err());

        // Bad magic
        let mut bad_magic = bytes.clone();
        bad_magic[0] = b'X';
        assert!(ApdArtifact::decode(&bad_magic).is_err());

        // Truncated
        assert!(ApdArtifact::decode(&bytes[..bytes.len() - 1]).is_err());

        // Trailing garbage
        let mut trailing = bytes.clone();
        trailing.push(0xaa);
        assert!(ApdArtifact::decode(&trailing).is_err());

        // 1-byte flip tamper
        let mut flipped = bytes.clone();
        let mid = bytes.len() / 2;
        flipped[mid] ^= 0x01;
        assert!(ApdArtifact::decode(&flipped).is_err());

        // Reserved flags
        let mut bad_flag = bytes.clone();
        bad_flag[6] = 0x02;
        let body_len = bad_flag.len() - 32;
        let h = blake3::hash(&bad_flag[..body_len]);
        bad_flag[body_len..].copy_from_slice(h.as_bytes());
        assert!(ApdArtifact::decode(&bad_flag).is_err());
    }
}
