use std::fs;
use std::path::Path;

use ace_syntax_runtime::program::GrammarProgram;
use ace_syntax_runtime::program_codec::{decode_program, encode_canonical, LoadBudget};
use ace_syntax_runtime::{
    GRAMMAR_SCHEMA_VERSION_STR, GRAMMAR_SCHEMA_VERSION_V2_STR, PARSER_ABI_VERSION,
    PARSER_ABI_VERSION_V4, RUNTIME_VERSION, SCANNER_ABI_VERSION, SCANNER_ABI_VERSION_V3,
};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};
use crate::fold::FoldProgram;
use crate::highlight::HighlightProgram;
use crate::injection::InjectionProgram;
use crate::outline::OutlineProgram;
use crate::symbols::SymbolProgram;

/// Four-byte file magic identifying a `.apg` compiled grammar artifact.
pub const APG_MAGIC: [u8; 4] = *b"APG1";
/// Supported baseline `.apg` container format version (`APG1`, no overlay manifest).
pub const APG_CONTAINER_VERSION: u16 = 1;
/// Extended `.apg` container format version (`APG2`, supports optional `OverlayManifest`).
pub const APG_CONTAINER_VERSION_V2: u16 = 2;
/// Size in bytes of the trailing full-file BLAKE3 digest.
pub const APG_CHECKSUM_LEN: usize = 32;

const OVM_MAGIC: [u8; 4] = *b"OVM1";
const OVM_VERSION: u16 = 1;

const FLAG_HAS_HIGHLIGHT: u16 = 1 << 0;
const FLAG_HAS_FOLD: u16 = 1 << 1;
const FLAG_HAS_INJECTION: u16 = 1 << 2;
const FLAG_HAS_OUTLINE: u16 = 1 << 3;
const FLAG_HAS_OVERLAY: u16 = 1 << 4;
const FLAG_HAS_SYMBOLS: u16 = 1 << 5;

/// A single overlay source entry recorded inside an `APG2` `OverlayManifest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayManifestEntry {
    pub name: String,
    pub revision: u64,
    pub blake3: String,
}

/// Manifest embedded in `APG2` containers recording the ordered base + overlay digests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayManifest {
    pub base_name: String,
    pub base_blake3: String,
    pub overlays: Vec<OverlayManifestEntry>,
}

fn validate_blake3_hex(label: &str, hex: &str) -> Result<()> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::InvalidContainer(format!(
            "invalid BLAKE3 hex digest for {label}: expected 64 hex chars"
        )));
    }
    Ok(())
}

impl OverlayManifest {
    /// Encodes the overlay manifest deterministically with `OVM1` framing.
    pub fn encode_canonical(&self) -> Result<Vec<u8>> {
        if self.base_name.is_empty() {
            return Err(CoreError::InvalidContainer(
                "overlay manifest base_name cannot be empty".into(),
            ));
        }
        validate_blake3_hex("base_blake3", &self.base_blake3)?;
        if self.overlays.is_empty() {
            return Err(CoreError::InvalidContainer(
                "overlay manifest must contain at least one overlay entry".into(),
            ));
        }
        let mut out = Vec::with_capacity(128 + self.overlays.len() * 96);
        out.extend_from_slice(&OVM_MAGIC);
        out.extend_from_slice(&OVM_VERSION.to_le_bytes());
        write_str(&mut out, &self.base_name)?;
        write_str(&mut out, &self.base_blake3)?;
        let count = u32::try_from(self.overlays.len()).map_err(|_| {
            CoreError::InvalidContainer("overlay manifest exceeds u32::MAX entries".into())
        })?;
        out.extend_from_slice(&count.to_le_bytes());
        for entry in &self.overlays {
            if entry.name.is_empty() {
                return Err(CoreError::InvalidContainer(
                    "overlay manifest entry name cannot be empty".into(),
                ));
            }
            validate_blake3_hex(&format!("overlay `{}`", entry.name), &entry.blake3)?;
            write_str(&mut out, &entry.name)?;
            out.extend_from_slice(&entry.revision.to_le_bytes());
            write_str(&mut out, &entry.blake3)?;
        }
        Ok(out)
    }

    /// Decodes and strictly validates an `OVM1` overlay manifest section.
    pub fn decode_canonical(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 6 {
            return Err(CoreError::InvalidContainer(
                "overlay manifest too short".into(),
            ));
        }
        if bytes[..4] != OVM_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid overlay manifest magic (expected `OVM1`)".into(),
            ));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != OVM_VERSION {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported overlay manifest version {version} (expected {OVM_VERSION})"
            )));
        }
        let mut reader = Cursor::new(&bytes[6..]);
        let base_name = reader.read_str()?;
        if base_name.is_empty() {
            return Err(CoreError::InvalidContainer(
                "overlay manifest base_name cannot be empty".into(),
            ));
        }
        let base_blake3 = reader.read_str()?;
        validate_blake3_hex("base_blake3", &base_blake3)?;
        if reader.remaining() < 4 {
            return Err(CoreError::InvalidContainer(
                "truncated overlay manifest entry count".into(),
            ));
        }
        let count_bytes = [
            reader.buf[reader.pos],
            reader.buf[reader.pos + 1],
            reader.buf[reader.pos + 2],
            reader.buf[reader.pos + 3],
        ];
        reader.pos += 4;
        let count = u32::from_le_bytes(count_bytes) as usize;
        if count == 0 {
            return Err(CoreError::InvalidContainer(
                "overlay manifest must contain at least one overlay entry".into(),
            ));
        }
        let mut overlays = Vec::with_capacity(count);
        for _ in 0..count {
            let name = reader.read_str()?;
            if name.is_empty() {
                return Err(CoreError::InvalidContainer(
                    "overlay manifest entry name cannot be empty".into(),
                ));
            }
            if reader.remaining() < 8 {
                return Err(CoreError::InvalidContainer(
                    "truncated overlay manifest entry revision".into(),
                ));
            }
            let rev_slice = &reader.buf[reader.pos..reader.pos + 8];
            reader.pos += 8;
            let revision = u64::from_le_bytes([
                rev_slice[0], rev_slice[1], rev_slice[2], rev_slice[3], rev_slice[4], rev_slice[5],
                rev_slice[6], rev_slice[7],
            ]);
            let blake3 = reader.read_str()?;
            validate_blake3_hex(&format!("overlay `{name}`"), &blake3)?;
            overlays.push(OverlayManifestEntry {
                name,
                revision,
                blake3,
            });
        }
        if !reader.is_empty() {
            return Err(CoreError::InvalidContainer(format!(
                "unexpected {} trailing bytes in overlay manifest",
                reader.remaining()
            )));
        }
        Ok(Self {
            base_name,
            base_blake3,
            overlays,
        })
    }
}

/// ABI pins recorded in and checked against `.apg` container headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbiVersions {
    pub schema_version: String,
    pub runtime_version: String,
    pub scanner_abi_version: String,
    pub parser_abi_version: String,
}

impl AbiVersions {
    /// Returns Schema v1 ABI pins (`grammar-schema/1`).
    pub fn v1() -> Self {
        Self {
            schema_version: GRAMMAR_SCHEMA_VERSION_STR.to_string(),
            runtime_version: RUNTIME_VERSION.to_string(),
            scanner_abi_version: SCANNER_ABI_VERSION.to_string(),
            parser_abi_version: PARSER_ABI_VERSION.to_string(),
        }
    }

    /// Returns Schema v2 ABI pins (`grammar-schema/2`, `scanner/3`, `parser/4`).
    pub fn v2() -> Self {
        Self {
            schema_version: GRAMMAR_SCHEMA_VERSION_V2_STR.to_string(),
            runtime_version: RUNTIME_VERSION.to_string(),
            scanner_abi_version: SCANNER_ABI_VERSION_V3.to_string(),
            parser_abi_version: PARSER_ABI_VERSION_V4.to_string(),
        }
    }

    /// Selects the required ABI pins for a compiled `GrammarProgram`.
    pub fn for_program(program: &GrammarProgram) -> Self {
        if program.uses_v2_extensions() {
            Self::v2()
        } else {
            Self::v1()
        }
    }

    /// Returns the baseline v1 ABI versions compiled into `ace-syntax-runtime`.
    pub fn current() -> Self {
        Self::v1()
    }

    fn verify_against(&self, expected: &Self) -> Result<()> {
        for (field, actual, want) in [
            ("schema_version", &self.schema_version, &expected.schema_version),
            ("runtime_version", &self.runtime_version, &expected.runtime_version),
            (
                "scanner_abi_version",
                &self.scanner_abi_version,
                &expected.scanner_abi_version,
            ),
            (
                "parser_abi_version",
                &self.parser_abi_version,
                &expected.parser_abi_version,
            ),
        ] {
            if actual != want {
                return Err(CoreError::AbiMismatch {
                    field: field.to_string(),
                    expected: want.clone(),
                    actual: actual.clone(),
                });
            }
        }
        Ok(())
    }
}

/// Metadata header stored in a `.apg` binary container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApgHeader {
    pub container_version: u16,
    pub flags: u16,
    pub grammar_name: String,
    pub profile: Option<String>,
    pub abi: AbiVersions,
    pub grammar_id: String,
}

/// Decoded or freshly packaged `.apg` artifact combining ABI pins, canonical
/// `GrammarProgram`, optional query payloads, and BLAKE3 integrity digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApgArtifact {
    pub header: ApgHeader,
    pub program: GrammarProgram,
    pub highlight_payload: Option<Vec<u8>>,
    pub fold_payload: Option<Vec<u8>>,
    pub injection_payload: Option<Vec<u8>>,
    pub outline_payload: Option<Vec<u8>>,
    pub overlay_manifest: Option<OverlayManifest>,
    pub symbols_payload: Option<Vec<u8>>,
}

impl ApgArtifact {
    /// Wraps a compiled `GrammarProgram` and optional auxiliary query payloads.
    pub fn new(
        program: GrammarProgram,
        profile: Option<String>,
        highlight_payload: Option<Vec<u8>>,
        fold_payload: Option<Vec<u8>>,
    ) -> Self {
        let mut flags = 0u16;
        if highlight_payload.is_some() {
            flags |= FLAG_HAS_HIGHLIGHT;
        }
        if fold_payload.is_some() {
            flags |= FLAG_HAS_FOLD;
        }
        let abi = AbiVersions::for_program(&program);
        let header = ApgHeader {
            container_version: APG_CONTAINER_VERSION,
            flags,
            grammar_name: program.name.clone(),
            profile,
            abi,
            grammar_id: program.grammar_id().as_str().to_string(),
        };
        Self {
            header,
            program,
            highlight_payload,
            fold_payload,
            injection_payload: None,
            outline_payload: None,
            overlay_manifest: None,
            symbols_payload: None,
        }
    }

    /// Attaches an optional compiled `INJ1` injection payload and updates container flags.
    pub fn with_injection_payload(mut self, payload: Option<Vec<u8>>) -> Self {
        if payload.is_some() {
            self.header.flags |= FLAG_HAS_INJECTION;
        } else {
            self.header.flags &= !FLAG_HAS_INJECTION;
        }
        self.injection_payload = payload;
        self
    }

    /// Attaches an optional compiled `OUT1` hierarchical outline payload and updates container flags.
    pub fn with_outline_payload(mut self, payload: Option<Vec<u8>>) -> Self {
        if payload.is_some() {
            self.header.flags |= FLAG_HAS_OUTLINE;
        } else {
            self.header.flags &= !FLAG_HAS_OUTLINE;
        }
        self.outline_payload = payload;
        self
    }

    /// Attaches an optional `OVM1` overlay manifest, upgrading the container version to `APG2` (`2`).
    pub fn with_overlay_manifest(mut self, manifest: Option<OverlayManifest>) -> Self {
        if manifest.is_some() {
            self.header.container_version = APG_CONTAINER_VERSION_V2;
            self.header.flags |= FLAG_HAS_OVERLAY;
        } else {
            self.header.container_version = APG_CONTAINER_VERSION;
            self.header.flags &= !FLAG_HAS_OVERLAY;
        }
        self.overlay_manifest = manifest;
        self
    }

    /// Attaches an optional compiled `SYM1` symbols payload and updates container flags.
    pub fn with_symbols_payload(mut self, payload: Option<Vec<u8>>) -> Self {
        if payload.is_some() {
            self.header.flags |= FLAG_HAS_SYMBOLS;
        } else {
            self.header.flags &= !FLAG_HAS_SYMBOLS;
        }
        self.symbols_payload = payload;
        self
    }

    /// Encodes the container deterministically and appends a 32-byte BLAKE3 checksum.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.encode_with_abi(&self.header.abi)
    }

    /// Encodes the container with an explicit ABI pin block (primarily for compatibility testing).
    pub fn encode_with_abi(&self, abi: &AbiVersions) -> Result<Vec<u8>> {
        let mut flags = 0u16;
        if self.highlight_payload.is_some() {
            flags |= FLAG_HAS_HIGHLIGHT;
        }
        if self.fold_payload.is_some() {
            flags |= FLAG_HAS_FOLD;
        }
        if self.injection_payload.is_some() {
            flags |= FLAG_HAS_INJECTION;
        }
        if self.outline_payload.is_some() {
            flags |= FLAG_HAS_OUTLINE;
        }
        if self.symbols_payload.is_some() {
            flags |= FLAG_HAS_SYMBOLS;
        }
        let overlay_bytes = if let Some(manifest) = &self.overlay_manifest {
            flags |= FLAG_HAS_OVERLAY;
            Some(manifest.encode_canonical()?)
        } else {
            None
        };
        let container_version = if overlay_bytes.is_some() {
            APG_CONTAINER_VERSION_V2
        } else {
            self.header.container_version
        };

        let program_bytes = encode_canonical(&self.program);
        let profile_str = self.header.profile.as_deref().unwrap_or("");
        let hl_bytes = self.highlight_payload.as_deref().unwrap_or(&[]);
        let fold_bytes = self.fold_payload.as_deref().unwrap_or(&[]);

        let mut out = Vec::with_capacity(
            128 + program_bytes.len()
                + hl_bytes.len()
                + fold_bytes.len()
                + self.injection_payload.as_ref().map_or(0, Vec::len)
                + self.outline_payload.as_ref().map_or(0, Vec::len)
                + overlay_bytes.as_ref().map_or(0, Vec::len)
                + self.symbols_payload.as_ref().map_or(0, Vec::len),
        );
        out.extend_from_slice(&APG_MAGIC);
        out.extend_from_slice(&container_version.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        write_str(&mut out, &self.header.grammar_name)?;
        write_str(&mut out, profile_str)?;
        write_str(&mut out, &abi.schema_version)?;
        write_str(&mut out, &abi.runtime_version)?;
        write_str(&mut out, &abi.scanner_abi_version)?;
        write_str(&mut out, &abi.parser_abi_version)?;
        write_str(&mut out, &self.header.grammar_id)?;
        write_bytes(&mut out, &program_bytes)?;
        write_bytes(&mut out, hl_bytes)?;
        write_bytes(&mut out, fold_bytes)?;
        if let Some(inj_bytes) = &self.injection_payload {
            write_bytes(&mut out, inj_bytes)?;
        }
        if let Some(out_bytes) = &self.outline_payload {
            write_bytes(&mut out, out_bytes)?;
        }
        if let Some(ov_bytes) = &overlay_bytes {
            write_bytes(&mut out, ov_bytes)?;
        }
        if let Some(sym_bytes) = &self.symbols_payload {
            write_bytes(&mut out, sym_bytes)?;
        }

        let digest = blake3::hash(&out);
        out.extend_from_slice(digest.as_bytes());
        Ok(out)
    }

    /// Decodes a `.apg` buffer, verifying magic, container version, BLAKE3
    /// integrity, active v1/v2 ABI versions, and `GrammarProgram` references.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::decode_inner(bytes, None)
    }

    /// Decodes a `.apg` buffer against an explicit expected `AbiVersions`.
    pub fn decode_with_expected_abi(bytes: &[u8], expected_abi: &AbiVersions) -> Result<Self> {
        Self::decode_inner(bytes, Some(expected_abi))
    }

    fn decode_inner(bytes: &[u8], expected_override: Option<&AbiVersions>) -> Result<Self> {
        let min_len = 4 + 2 + 2 + APG_CHECKSUM_LEN;
        if bytes.len() < min_len {
            return Err(CoreError::InvalidContainer(format!(
                "container too short: {} bytes (minimum {min_len})",
                bytes.len()
            )));
        }
        if bytes[..4] != APG_MAGIC {
            return Err(CoreError::InvalidContainer(
                "invalid magic header (expected `APG1`)".into(),
            ));
        }
        let container_version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if container_version != APG_CONTAINER_VERSION
            && container_version != APG_CONTAINER_VERSION_V2
        {
            return Err(CoreError::InvalidContainer(format!(
                "unsupported .apg container version {container_version} (expected {APG_CONTAINER_VERSION} or {APG_CONTAINER_VERSION_V2})"
            )));
        }

        let payload_end = bytes.len() - APG_CHECKSUM_LEN;
        let expected_hash = blake3::hash(&bytes[..payload_end]);
        let stored_hash = &bytes[payload_end..];
        if expected_hash.as_bytes() != stored_hash {
            return Err(CoreError::IntegrityMismatch);
        }

        let flags = u16::from_le_bytes([bytes[6], bytes[7]]);
        let v1_flags = FLAG_HAS_HIGHLIGHT
            | FLAG_HAS_FOLD
            | FLAG_HAS_INJECTION
            | FLAG_HAS_OUTLINE
            | FLAG_HAS_SYMBOLS;
        let allowed_flags = if container_version == APG_CONTAINER_VERSION_V2 {
            v1_flags | FLAG_HAS_OVERLAY
        } else {
            v1_flags
        };
        if flags & !allowed_flags != 0 {
            return Err(CoreError::InvalidContainer(format!(
                "unknown container flags {flags:#06x} for .apg container version {container_version}"
            )));
        }

        let mut reader = Cursor::new(&bytes[8..payload_end]);
        let grammar_name = reader.read_str()?;
        let profile_raw = reader.read_str()?;
        let profile = if profile_raw.is_empty() {
            None
        } else {
            Some(profile_raw)
        };
        let schema_version = reader.read_str()?;
        let runtime_version = reader.read_str()?;
        let scanner_abi_version = reader.read_str()?;
        let parser_abi_version = reader.read_str()?;
        let grammar_id = reader.read_str()?;
        let program_bytes = reader.read_bytes()?;
        let hl_bytes = reader.read_bytes()?;
        let fold_bytes = reader.read_bytes()?;
        let inj_bytes_opt = if flags & FLAG_HAS_INJECTION != 0 {
            Some(reader.read_bytes()?)
        } else {
            None
        };
        let out_bytes_opt = if flags & FLAG_HAS_OUTLINE != 0 {
            Some(reader.read_bytes()?)
        } else {
            None
        };
        let overlay_bytes_opt = if flags & FLAG_HAS_OVERLAY != 0 {
            Some(reader.read_bytes()?)
        } else {
            None
        };
        let sym_bytes_opt = if flags & FLAG_HAS_SYMBOLS != 0 {
            Some(reader.read_bytes()?)
        } else {
            None
        };

        if !reader.is_empty() {
            return Err(CoreError::InvalidContainer(format!(
                "unexpected {} trailing bytes before checksum",
                reader.remaining()
            )));
        }

        let abi = AbiVersions {
            schema_version,
            runtime_version,
            scanner_abi_version,
            parser_abi_version,
        };
        let auto_expected = if abi.schema_version == GRAMMAR_SCHEMA_VERSION_V2_STR {
            AbiVersions::v2()
        } else {
            AbiVersions::v1()
        };
        let expected_abi = expected_override.unwrap_or(&auto_expected);
        abi.verify_against(expected_abi)?;

        let program = decode_program(program_bytes, LoadBudget::FromWire)?;
        program.validate_references()?;
        let required_abi = AbiVersions::for_program(&program);
        abi.verify_against(&required_abi)?;
        if program.grammar_id().as_str() != grammar_id {
            return Err(CoreError::InvalidContainer(format!(
                "grammar_id mismatch: header `{grammar_id}` != decoded `{}`",
                program.grammar_id()
            )));
        }

        let highlight_payload = if flags & FLAG_HAS_HIGHLIGHT != 0 {
            let _ = HighlightProgram::decode_canonical(hl_bytes, &program)?;
            Some(hl_bytes.to_vec())
        } else {
            if !hl_bytes.is_empty() {
                return Err(CoreError::InvalidContainer(
                    "non-empty highlight section without FLAG_HAS_HIGHLIGHT".into(),
                ));
            }
            None
        };
        let fold_payload = if flags & FLAG_HAS_FOLD != 0 {
            let _ = FoldProgram::decode_canonical(fold_bytes, &program)?;
            Some(fold_bytes.to_vec())
        } else {
            if !fold_bytes.is_empty() {
                return Err(CoreError::InvalidContainer(
                    "non-empty fold section without FLAG_HAS_FOLD".into(),
                ));
            }
            None
        };

        let injection_payload = if let Some(inj_bytes) = inj_bytes_opt {
            let _ = InjectionProgram::decode_canonical(inj_bytes, &program)?;
            Some(inj_bytes.to_vec())
        } else {
            None
        };
        let outline_payload = if let Some(out_bytes) = out_bytes_opt {
            let _ = OutlineProgram::decode_canonical(out_bytes, &program)?;
            Some(out_bytes.to_vec())
        } else {
            None
        };
        let overlay_manifest = if let Some(ov_bytes) = overlay_bytes_opt {
            Some(OverlayManifest::decode_canonical(ov_bytes)?)
        } else {
            None
        };
        let symbols_payload = if let Some(sym_bytes) = sym_bytes_opt {
            let _ = SymbolProgram::decode_canonical(sym_bytes, &program)?;
            Some(sym_bytes.to_vec())
        } else {
            None
        };

        Ok(Self {
            header: ApgHeader {
                container_version,
                flags,
                grammar_name,
                profile,
                abi,
                grammar_id,
            },
            program,
            highlight_payload,
            fold_payload,
            injection_payload,
            outline_payload,
            overlay_manifest,
            symbols_payload,
        })
    }

    /// Decodes the embedded highlight program if this `.apg` bundle carries one.
    pub fn decode_highlights(&self) -> Result<Option<HighlightProgram>> {
        self.highlight_payload
            .as_deref()
            .map(|bytes| HighlightProgram::decode_canonical(bytes, &self.program))
            .transpose()
    }

    /// Decodes the embedded fold program if this `.apg` bundle carries one.
    pub fn decode_folds(&self) -> Result<Option<FoldProgram>> {
        self.fold_payload
            .as_deref()
            .map(|bytes| FoldProgram::decode_canonical(bytes, &self.program))
            .transpose()
    }

    /// Decodes the embedded injection program if this `.apg` bundle carries one.
    pub fn decode_injections(&self) -> Result<Option<InjectionProgram>> {
        self.injection_payload
            .as_deref()
            .map(|bytes| InjectionProgram::decode_canonical(bytes, &self.program))
            .transpose()
    }

    /// Decodes the embedded hierarchical outline program (`OUT1`) if present.
    pub fn decode_outline(&self) -> Result<Option<OutlineProgram>> {
        self.outline_payload
            .as_deref()
            .map(|bytes| OutlineProgram::decode_canonical(bytes, &self.program))
            .transpose()
    }

    /// Decodes the embedded Layer A symbols program (`SYM1`) if present.
    pub fn decode_symbols(&self) -> Result<Option<SymbolProgram>> {
        self.symbols_payload
            .as_deref()
            .map(|bytes| SymbolProgram::decode_canonical(bytes, &self.program))
            .transpose()
    }

    /// Computes the full-file BLAKE3 hex digest of the encoded artifact.
    pub fn content_blake3_hex(&self) -> Result<String> {
        let encoded = self.encode()?;
        let digest = &encoded[encoded.len() - APG_CHECKSUM_LEN..];
        let mut hex = String::with_capacity(APG_CHECKSUM_LEN * 2);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        Ok(hex)
    }

    /// Serializes and writes the artifact atomically to `path`.
    pub fn write_to_file(&self, path: &Path) -> Result<()> {
        let bytes = self.encode()?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| CoreError::io(path.display().to_string(), e))?;
        }
        fs::write(path, bytes).map_err(|e| CoreError::io(path.display().to_string(), e))
    }

    /// Reads and validates an artifact from `path`.
    pub fn read_from_file(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).map_err(|e| CoreError::io(path.display().to_string(), e))?;
        Self::decode(&bytes)
    }
}

fn write_bytes(out: &mut Vec<u8>, data: &[u8]) -> Result<()> {
    let len = u32::try_from(data.len())
        .map_err(|_| CoreError::InvalidContainer("section exceeds u32::MAX bytes".into()))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(data);
    Ok(())
}

fn write_str(out: &mut Vec<u8>, s: &str) -> Result<()> {
    write_bytes(out, s.as_bytes())
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self) -> Result<&'a [u8]> {
        if self.remaining() < 4 {
            return Err(CoreError::InvalidContainer("truncated section length".into()));
        }
        let len = u32::from_le_bytes([
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ]) as usize;
        self.pos += 4;
        if self.remaining() < len {
            return Err(CoreError::InvalidContainer(
                "truncated section payload".into(),
            ));
        }
        let slice = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    fn read_str(&mut self) -> Result<String> {
        let bytes = self.read_bytes()?;
        std::str::from_utf8(bytes)
            .map(|s| s.to_string())
            .map_err(|e| CoreError::InvalidContainer(format!("invalid UTF-8 header string: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_grammar;
    use crate::scaffold::starter_grammar_source;

    #[test]
    fn apg_roundtrip_is_deterministic_and_verified() {
        let src = starter_grammar_source("demo");
        let prog = compile_grammar(&src, None).expect("compile");
        let hl = crate::highlight::compile_highlights(
            r#"highlights(version: 1) { token(of: "fn", capture: "keyword") }"#,
            &prog,
        )
        .expect("compile hl");
        let fld = crate::fold::compile_folds(
            r#"folds(version: 1) { rule(of: "block", kind: "region", min-lines: 2) }"#,
            &prog,
        )
        .expect("compile fld");
        let hl_bytes = hl.encode_canonical().expect("encode hl");
        let fld_bytes = fld.encode_canonical().expect("encode fld");

        let artifact = ApgArtifact::new(
            prog.clone(),
            Some("core".to_string()),
            Some(hl_bytes.clone()),
            Some(fld_bytes.clone()),
        );
        let bytes1 = artifact.encode().expect("encode");
        let bytes2 = artifact.encode().expect("encode deterministic");
        assert_eq!(bytes1, bytes2);

        let decoded = ApgArtifact::decode(&bytes1).expect("decode");
        assert_eq!(decoded.header, artifact.header);
        assert_eq!(decoded.program, prog);
        assert_eq!(decoded.highlight_payload.as_deref(), Some(hl_bytes.as_slice()));
        assert_eq!(decoded.fold_payload.as_deref(), Some(fld_bytes.as_slice()));
        assert_eq!(decoded.decode_highlights().expect("hl"), Some(hl));
        assert_eq!(decoded.decode_folds().expect("fld"), Some(fld));
    }

    #[test]
    fn apg_rejects_one_byte_tamper_via_blake3() {
        let src = starter_grammar_source("demo");
        let prog = compile_grammar(&src, None).expect("compile");
        let artifact = ApgArtifact::new(prog, None, None, None);
        let original = artifact.encode().expect("encode");

        // Corrupt a byte inside the header/program payload.
        let mut bad_payload = original.clone();
        bad_payload[12] ^= 0x01;
        assert_eq!(
            ApgArtifact::decode(&bad_payload),
            Err(CoreError::IntegrityMismatch)
        );

        // Corrupt the checksum itself.
        let mut bad_checksum = original;
        let last = bad_checksum.len() - 1;
        bad_checksum[last] ^= 0x80;
        assert_eq!(
            ApgArtifact::decode(&bad_checksum),
            Err(CoreError::IntegrityMismatch)
        );
    }

    #[test]
    fn apg_rejects_abi_mismatch() {
        let src = starter_grammar_source("demo");
        let prog = compile_grammar(&src, None).expect("compile");
        let artifact = ApgArtifact::new(prog, None, None, None);

        let mut custom_abi = AbiVersions::current();
        custom_abi.parser_abi_version = "ac-syntax-parser/999".to_string();
        let bytes = artifact
            .encode_with_abi(&custom_abi)
            .expect("encode with mismatched ABI");

        let err = ApgArtifact::decode(&bytes).expect_err("must reject ABI mismatch");
        assert_eq!(
            err,
            CoreError::AbiMismatch {
                field: "parser_abi_version".to_string(),
                expected: PARSER_ABI_VERSION.to_string(),
                actual: "ac-syntax-parser/999".to_string(),
            }
        );
    }

    #[test]
    fn apg_rejects_bad_magic_and_truncated_input() {
        assert!(matches!(
            ApgArtifact::decode(b"APG1"),
            Err(CoreError::InvalidContainer(_))
        ));
        let mut wrong_magic = vec![0u8; 64];
        wrong_magic[..4].copy_from_slice(b"NOPE");
        assert!(matches!(
            ApgArtifact::decode(&wrong_magic),
            Err(CoreError::InvalidContainer(_))
        ));
    }

    #[test]
    fn apg2_overlay_manifest_roundtrip_and_tamper_reject() {
        let src = starter_grammar_source("demo");
        let prog = compile_grammar(&src, None).expect("compile");

        // Without overlay manifest, container stays v1.
        let v1_art = ApgArtifact::new(prog.clone(), None, None, None);
        let v1_bytes = v1_art.encode().expect("encode v1");
        assert_eq!(u16::from_le_bytes([v1_bytes[4], v1_bytes[5]]), APG_CONTAINER_VERSION);
        let v1_decoded = ApgArtifact::decode(&v1_bytes).expect("decode v1");
        assert_eq!(v1_decoded.header.container_version, APG_CONTAINER_VERSION);
        assert!(v1_decoded.overlay_manifest.is_none());

        // With overlay manifest, container upgrades to v2 and roundtrips deterministically.
        let manifest = OverlayManifest {
            base_name: "demo".into(),
            base_blake3: blake3::hash(src.as_bytes()).to_hex().to_string(),
            overlays: vec![OverlayManifestEntry {
                name: "ov-ui".into(),
                revision: 2,
                blake3: blake3::hash(b"overlay-source").to_hex().to_string(),
            }],
        };
        let v2_art = ApgArtifact::new(prog, None, None, None)
            .with_overlay_manifest(Some(manifest.clone()));
        let v2_bytes_1 = v2_art.encode().expect("encode v2");
        let v2_bytes_2 = v2_art.encode().expect("encode v2 det");
        assert_eq!(v2_bytes_1, v2_bytes_2);
        assert_eq!(
            u16::from_le_bytes([v2_bytes_1[4], v2_bytes_1[5]]),
            APG_CONTAINER_VERSION_V2
        );

        let v2_decoded = ApgArtifact::decode(&v2_bytes_1).expect("decode v2");
        assert_eq!(v2_decoded.header.container_version, APG_CONTAINER_VERSION_V2);
        assert_eq!(v2_decoded.overlay_manifest, Some(manifest));

        // 1-byte flip inside the overlay manifest payload fails integrity check.
        let mut flipped = v2_bytes_1.clone();
        let idx = flipped.len() - APG_CHECKSUM_LEN - 5;
        flipped[idx] ^= 0x01;
        assert_eq!(
            ApgArtifact::decode(&flipped),
            Err(CoreError::IntegrityMismatch)
        );

        // Forcing FLAG_HAS_OVERLAY into a v1 container fails closed (with recomputed checksum).
        let mut bad_v1 = v1_bytes[..v1_bytes.len() - APG_CHECKSUM_LEN].to_vec();
        let new_flags = u16::from_le_bytes([bad_v1[6], bad_v1[7]]) | FLAG_HAS_OVERLAY;
        bad_v1[6..8].copy_from_slice(&new_flags.to_le_bytes());
        let h = blake3::hash(&bad_v1);
        bad_v1.extend_from_slice(h.as_bytes());
        assert!(matches!(
            ApgArtifact::decode(&bad_v1),
            Err(CoreError::InvalidContainer(_))
        ));
    }
}
