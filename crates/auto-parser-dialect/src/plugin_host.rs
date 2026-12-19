use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ace_av_core::ExecLimits;
use ace_syntax_runtime::program::GrammarProgram;
use auto_ape::store::{Catalog, Command, Package, PackageStore};
use auto_ape::{sideload_apepkg as ape_sideload_apepkg, COMPILER_DIALECT_POINT};
use auto_parser_core::{
    compile_grammar, compile_grammar_with_overlays, ApdArtifact, ApgArtifact, CoreError,
    DialectPackInput,
};
use serde::Serialize;

use crate::domain::{
    compile_cte_plugin_abc, load_and_verify_cte_plugin, DialectDomainRow, PluginOverrides,
};
use crate::error::{DialectError, Result};
use crate::pipeline::{
    emit_target_with_options, lower_to_hir_with_options, run_av_with_options, EmitReport,
    EmitTarget,
};
use crate::schema::{compile_dialect, DialectProgram, DomainDesugarSpec};

/// Default pure-compute CTE sandbox budgets attached when packing a dialect plugin.
pub const DEFAULT_DIALECT_CTE_MAX_FUEL: u64 = 10_000_000;
pub const DEFAULT_DIALECT_CTE_MAX_MEM_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_DIALECT_CTE_MAX_OUTPUT_NODES: u64 = 16_384;

/// Cache key isolating compiled dialect outputs across plugin versions, generations,
/// grammar identities, `.apd` digests, and optional `.abc` digests.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct DialectCacheKey {
    pub plugin_id: String,
    pub version: String,
    pub generation: u64,
    pub grammar_id: String,
    pub apd_blake3: String,
    pub abc_blake3: Option<String>,
}

/// Execution report produced by [`DialectPluginHost::compile_and_run_av`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialectExecReport {
    pub key: DialectCacheKey,
    pub cache_hit: bool,
    pub av_return: i32,
    pub hir_atom_text: String,
    pub domain_rows: Vec<DialectDomainRow>,
}

/// Pinned loaded generation kept alive via `Arc` so in-flight requests finish safely
/// on their original generation even while updates, rollbacks, or uninstalls run.
pub struct LoadedDialectGeneration {
    pub package: Package,
    pub grammar: GrammarProgram,
    pub dialect: DialectProgram,
    pub plugin_overrides: Option<PluginOverrides>,
    pub exec_limits: ExecLimits,
    pub key: DialectCacheKey,
}

/// Reference-counted handle pinning one verified dialect generation.
#[derive(Clone)]
pub struct DialectGenerationHandle {
    inner: Arc<LoadedDialectGeneration>,
}

impl DialectGenerationHandle {
    pub fn key(&self) -> &DialectCacheKey {
        &self.inner.key
    }

    pub fn grammar(&self) -> &GrammarProgram {
        &self.inner.grammar
    }

    pub fn dialect(&self) -> &DialectProgram {
        &self.inner.dialect
    }

    pub fn package(&self) -> &Package {
        &self.inner.package
    }

    pub fn plugin_overrides(&self) -> Option<&PluginOverrides> {
        self.inner.plugin_overrides.as_ref()
    }

    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.inner)
    }
}

/// Compiles and validates `dialect.at` against `grammar`, returning an `APD1` container.
pub fn compile_dialect_to_apd(
    grammar: &GrammarProgram,
    dialect_src: &str,
    dialect_id: &str,
    has_lower_abc: bool,
) -> Result<ApdArtifact> {
    let dialect = compile_dialect(dialect_src, grammar)?;
    let art = ApdArtifact::new(
        dialect.version as u16,
        grammar.grammar_id().to_string(),
        dialect_id,
        dialect.profile_kind.as_str(),
        dialect_src,
        has_lower_abc,
    )?;
    Ok(art)
}

/// Inspects a grammar pack directory for `dialect.at` (plus optional `lower.abc` or
/// `plugin_src.at`) and prepares a validated [`DialectPackInput`] for composite `.apepkg` packing.
///
/// Returns `Ok(None)` when `dialect.at` is absent so standard editor packs stay untouched.
pub fn prepare_dialect_pack_input(
    grammar_dir: &Path,
    profile: Option<&str>,
    overlay_paths: &[PathBuf],
    dialect_id_override: Option<&str>,
) -> Result<Option<DialectPackInput>> {
    let dialect_path = grammar_dir.join("dialect.at");
    if !dialect_path.exists() {
        return Ok(None);
    }
    let grammar_path = grammar_dir.join("grammar.at");
    let grammar_src = fs::read_to_string(&grammar_path)
        .map_err(|e| DialectError::io(grammar_path.display().to_string(), e))?;
    let grammar = if overlay_paths.is_empty() {
        compile_grammar(&grammar_src, profile)?
    } else {
        let mut ov_srcs = Vec::with_capacity(overlay_paths.len());
        for op in overlay_paths {
            ov_srcs.push(
                fs::read_to_string(op).map_err(|e| DialectError::io(op.display().to_string(), e))?,
            );
        }
        let ov_refs: Vec<&str> = ov_srcs.iter().map(String::as_str).collect();
        let (prog, _) = compile_grammar_with_overlays(&grammar_src, profile, &ov_refs)?;
        prog
    };

    let dialect_src = fs::read_to_string(&dialect_path)
        .map_err(|e| DialectError::io(dialect_path.display().to_string(), e))?;
    let dialect = compile_dialect(&dialect_src, &grammar)?;

    // Optional Level 2 pure-compute CTE `.abc`: prefer prebuilt `lower.abc`, else compile
    // `plugin_src.at` if referenced by a `CteAbc` desugar entry.
    let lower_abc_path = grammar_dir.join("lower.abc");
    let plugin_src_path = grammar_dir.join("plugin_src.at");
    let cte_entry = dialect.domain.as_ref().and_then(|dom| {
        dom.desugars.iter().find_map(|d| match d {
            DomainDesugarSpec::CteAbc { entry, .. } => Some(entry.clone()),
            _ => None,
        })
    });

    let lower_abc_bytes = if lower_abc_path.exists() {
        let raw = fs::read(&lower_abc_path)
            .map_err(|e| DialectError::io(lower_abc_path.display().to_string(), e))?;
        load_and_verify_cte_plugin(&raw, None).map_err(|d| DialectError::Hir(vec![d]))?;
        Some(raw)
    } else if plugin_src_path.exists() {
        let entry = cte_entry.as_deref().unwrap_or("main");
        let src = fs::read_to_string(&plugin_src_path)
            .map_err(|e| DialectError::io(plugin_src_path.display().to_string(), e))?;
        let raw = compile_cte_plugin_abc(&src, entry)?;
        load_and_verify_cte_plugin(&raw, None).map_err(|d| DialectError::Hir(vec![d]))?;
        Some(raw)
    } else {
        None
    };

    let dialect_id = dialect_id_override
        .map(str::to_string)
        .or_else(|| dialect.domain.as_ref().map(|d| d.id.replace('/', "-")))
        .unwrap_or_else(|| grammar.name.clone());

    let apd = compile_dialect_to_apd(
        &grammar,
        &dialect_src,
        &dialect_id,
        lower_abc_bytes.is_some(),
    )?;
    let apd_bytes = apd.encode()?;

    let mut cte_budget = BTreeMap::new();
    if lower_abc_bytes.is_some() {
        cte_budget.insert("max_fuel".to_string(), DEFAULT_DIALECT_CTE_MAX_FUEL);
        cte_budget.insert("max_mem_bytes".to_string(), DEFAULT_DIALECT_CTE_MAX_MEM_BYTES);
        cte_budget.insert(
            "max_output_nodes".to_string(),
            DEFAULT_DIALECT_CTE_MAX_OUTPUT_NODES,
        );
    }

    Ok(Some(DialectPackInput {
        dialect_id,
        apd_bytes,
        lower_abc_bytes,
        cte_budget,
    }))
}

fn map_ape_err(err: auto_ape::Error) -> DialectError {
    DialectError::Core(CoreError::InvalidContainer(format!("auto-ape error: {err}")))
}

fn validate_dialect_bundle_semantics(
    apg_bytes: &[u8],
    apd_bytes: &[u8],
    lower_abc: Option<&[u8]>,
    expected_grammar_id: &str,
    cte_budget: &BTreeMap<String, u64>,
) -> Result<(GrammarProgram, DialectProgram, Option<PluginOverrides>, ExecLimits)> {
    let apg = ApgArtifact::decode(apg_bytes)?;
    let apd = ApdArtifact::decode(apd_bytes)?;
    let apg_gid = apg.program.grammar_id().to_string();
    apd.verify_against_grammar_id(expected_grammar_id)?;
    apd.verify_against_grammar_id(&apg_gid)?;
    if apd.has_lower_abc() != lower_abc.is_some() {
        return Err(DialectError::Core(CoreError::InvalidContainer(
            "APD1 has_lower_abc flag disagrees with bundled lower.abc presence".into(),
        )));
    }
    let dialect = compile_dialect(&apd.dialect_source, &apg.program)?;

    let mut overrides = PluginOverrides::new();
    if let Some(abc) = lower_abc {
        load_and_verify_cte_plugin(abc, None).map_err(|d| DialectError::Hir(vec![d]))?;
        if let Some(dom) = &dialect.domain {
            for spec in &dom.desugars {
                if let DomainDesugarSpec::CteAbc { plugin, .. } = spec {
                    overrides.insert(plugin.clone(), abc.to_vec());
                }
            }
        }
    }
    let plugin_overrides = (!overrides.is_empty()).then_some(overrides);

    let max_steps = cte_budget
        .get("max_fuel")
        .copied()
        .unwrap_or(DEFAULT_DIALECT_CTE_MAX_FUEL);
    let exec_limits = ExecLimits {
        max_steps,
        ..ExecLimits::default()
    };
    Ok((apg.program, dialect, plugin_overrides, exec_limits))
}

fn validate_candidate_apepkg_semantics(apkg_path: &Path) -> Result<()> {
    let entries = auto_ape::pkg::read_apepkg(apkg_path).map_err(map_ape_err)?;
    let pkg = auto_ape::store::inspect_apepkg(apkg_path).map_err(map_ape_err)?;
    for contrib in pkg.contributions() {
        if contrib.point != COMPILER_DIALECT_POINT {
            continue;
        }
        let man_bytes = entries.get(&contrib.file).ok_or_else(|| {
            DialectError::Core(CoreError::InvalidContainer(format!(
                "missing dialect manifest `{}`",
                contrib.file
            )))
        })?;
        let manifest =
            auto_ape::parse_compiler_dialect_manifest(man_bytes).map_err(map_ape_err)?;
        let apg_bytes = entries.get(&manifest.grammar_entry).ok_or_else(|| {
            DialectError::Core(CoreError::InvalidContainer(format!(
                "missing grammar entry `{}`",
                manifest.grammar_entry
            )))
        })?;
        let apd_bytes = entries.get(&manifest.apd_entry).ok_or_else(|| {
            DialectError::Core(CoreError::InvalidContainer(format!(
                "missing apd entry `{}`",
                manifest.apd_entry
            )))
        })?;
        let abc_bytes = manifest
            .lower_abc_entry
            .as_deref()
            .and_then(|k| entries.get(k))
            .map(Vec::as_slice);
        let _ = validate_dialect_bundle_semantics(
            apg_bytes,
            apd_bytes,
            abc_bytes,
            &manifest.grammar_id,
            &manifest.cte_budget,
        )?;
    }
    Ok(())
}

/// Host-side dynamic `compiler.dialect/v1` runtime backed by `auto_ape::PackageStore`.
///
/// Enforces:
/// - **Lazy activation**: installing a package never executes plugin code;
/// - **Pre-publish semantic validation**: updating an active plugin validates `.apg`/`.apd`/`.abc`
///   before flipping the catalog generation, keeping the previous valid generation intact on failure;
/// - **Generation-isolated caching**: cache keys bind `(plugin_id, version, generation, grammar_id, apd_blake3, abc_blake3, source_blake3)`;
/// - **In-flight pinning**: callers hold `Arc<LoadedDialectGeneration>` handles so active requests finish on their original generation.
pub struct DialectPluginHost {
    store: PackageStore,
    active_gens: BTreeMap<(String, u64), Arc<LoadedDialectGeneration>>,
    exec_cache: BTreeMap<(DialectCacheKey, String), DialectExecReport>,
}

impl DialectPluginHost {
    /// Opens a host store bound to `host_id` under `root` with empty lazy caches.
    pub fn open(root: impl AsRef<Path>, host_id: &str) -> Result<Self> {
        let store = PackageStore::for_host(root.as_ref(), host_id).map_err(map_ape_err)?;
        Ok(Self {
            store,
            active_gens: BTreeMap::new(),
            exec_cache: BTreeMap::new(),
        })
    }

    pub fn store(&self) -> &PackageStore {
        &self.store
    }

    pub fn cached_generation_count(&self) -> usize {
        self.active_gens.len()
    }

    pub fn cached_exec_count(&self) -> usize {
        self.exec_cache.len()
    }

    /// Installs a `.apepkg` (structural + trust + zero-capability checks; lazy semantic activation).
    pub fn install_apepkg(&mut self, expected_rev: u64, apkg_path: &Path) -> Result<Catalog> {
        self.store
            .apply_with(expected_rev, Command::Install(apkg_path), |_, _| Ok(()))
            .map_err(map_ape_err)
    }

    /// Updates an already-installed plugin atomically after validating full dialect & `.abc` semantics.
    pub fn update_apepkg(&mut self, expected_rev: u64, apkg_path: &Path) -> Result<Catalog> {
        let before = self.store.catalog().map_err(map_ape_err)?;
        if before.revision() != expected_rev {
            return Err(map_ape_err(auto_ape::Error::Conflict(
                "catalog changed".into(),
            )));
        }
        // Validate trust/structure/integrity through store FIRST, then semantics before publishing.
        let (pkg, _entries) = {
            let pkg = auto_ape::store::inspect_apepkg(apkg_path).map_err(map_ape_err)?;
            let entries = auto_ape::pkg::read_apepkg(apkg_path).map_err(map_ape_err)?;
            (pkg, entries)
        };
        let trust = self.store.trust_config().map_err(map_ape_err)?;
        trust.verify_package(&pkg).map_err(map_ape_err)?;
        if self.active_gens.keys().any(|(id, _)| id == pkg.id()) {
            validate_candidate_apepkg_semantics(apkg_path)?;
        }
        let cat = self
            .store
            .apply_with(expected_rev, Command::Update(apkg_path), |_, _| Ok(()))
            .map_err(map_ape_err)?;
        // Drop old cached exec entries for this plugin so new requests never hit stale generations.
        self.exec_cache.retain(|(k, _), _| k.plugin_id != pkg.id());
        self.active_gens.retain(|(id, _), _| id != pkg.id());
        Ok(cat)
    }

    /// Convenience sideload (installs if new; validates semantics & updates if already active).
    pub fn sideload_apepkg(&mut self, apkg_path: &Path) -> Result<Catalog> {
        let cat = self.store.catalog().map_err(map_ape_err)?;
        let rev = cat.revision();
        let pkg = auto_ape::store::inspect_apepkg(apkg_path).map_err(map_ape_err)?;
        let is_existing = cat.active_version(pkg.id()).is_some();
        if is_existing {
            return self.update_apepkg(rev, apkg_path);
        }
        let out = ape_sideload_apepkg(&self.store, rev, apkg_path, |_, _| Ok(()))
            .map_err(map_ape_err)?;
        Ok(out)
    }

    /// Rolls back `plugin_id` to its previous generation and clears stale caches.
    pub fn rollback(&mut self, expected_rev: u64, plugin_id: &str) -> Result<Catalog> {
        let cat = self
            .store
            .apply(expected_rev, Command::Rollback(plugin_id))
            .map_err(map_ape_err)?;
        self.exec_cache.retain(|(k, _), _| k.plugin_id != plugin_id);
        self.active_gens.retain(|(id, _), _| id != plugin_id);
        Ok(cat)
    }

    /// Uninstalls `plugin_id`, drops host caches, and lets `PackageStore` GC unreferenced blobs.
    pub fn uninstall(&mut self, expected_rev: u64, plugin_id: &str) -> Result<Catalog> {
        let cat = self
            .store
            .apply(expected_rev, Command::Uninstall(plugin_id))
            .map_err(map_ape_err)?;
        self.exec_cache.retain(|(k, _), _| k.plugin_id != plugin_id);
        self.active_gens.retain(|(id, _), _| id != plugin_id);
        Ok(cat)
    }

    /// Lazily resolves, verifies, caches, and pins the active `compiler.dialect/v1` generation
    /// handling `suffix`.
    pub fn acquire_generation(&mut self, suffix: &str) -> Result<DialectGenerationHandle> {
        let catalog = self.store.catalog().map_err(map_ape_err)?;
        let Some((pkg, contrib, gen_num)) = catalog
            .select_contribution(COMPILER_DIALECT_POINT, suffix)
            .map_err(map_ape_err)?
        else {
            return Err(DialectError::Core(CoreError::InvalidInput(format!(
                "no active authorized `compiler.dialect/v1` plugin matches suffix `{suffix}`"
            ))));
        };
        let cache_id = (pkg.id().to_string(), gen_num);
        if let Some(existing) = self.active_gens.get(&cache_id) {
            return Ok(DialectGenerationHandle {
                inner: Arc::clone(existing),
            });
        }

        let pkg_clone = pkg.clone();
        let bundle = self
            .store
            .read_dialect_bundle(&pkg_clone, &contrib)
            .map_err(map_ape_err)?;
        let (grammar, dialect, plugin_overrides, exec_limits) = validate_dialect_bundle_semantics(
            &bundle.grammar_apg,
            &bundle.dialect_apd,
            bundle.lower_abc.as_deref(),
            &bundle.manifest.grammar_id,
            &bundle.manifest.cte_budget,
        )?;
        let key = DialectCacheKey {
            plugin_id: pkg_clone.id().to_string(),
            version: pkg_clone.version().to_string(),
            generation: gen_num,
            grammar_id: bundle.manifest.grammar_id.clone(),
            apd_blake3: blake3::hash(&bundle.dialect_apd).to_hex().to_string(),
            abc_blake3: bundle
                .lower_abc
                .as_ref()
                .map(|b| blake3::hash(b).to_hex().to_string()),
        };
        let loaded = Arc::new(LoadedDialectGeneration {
            package: pkg_clone,
            grammar,
            dialect,
            plugin_overrides,
            exec_limits,
            key,
        });
        self.active_gens.insert(cache_id, Arc::clone(&loaded));
        Ok(DialectGenerationHandle { inner: loaded })
    }

    /// Compiles `source` through ACE's unique `verify` gate and runs it on the AV VM using
    /// the pinned dialect generation. Results are cached under `(key, blake3(source))`.
    pub fn compile_and_run_av(
        &mut self,
        handle: &DialectGenerationHandle,
        source: &str,
    ) -> Result<DialectExecReport> {
        let src_hash = blake3::hash(source.as_bytes()).to_hex().to_string();
        let cache_key = (handle.inner.key.clone(), src_hash);
        if let Some(hit) = self.exec_cache.get(&cache_key) {
            let mut out = hit.clone();
            out.cache_hit = true;
            return Ok(out);
        }

        let hir = lower_to_hir_with_options(
            &handle.inner.grammar,
            &handle.inner.dialect,
            source,
            &handle.inner.key.plugin_id,
            None,
            handle.inner.plugin_overrides.as_ref(),
        )?;
        let av = run_av_with_options(
            &handle.inner.grammar,
            &handle.inner.dialect,
            source,
            &handle.inner.key.plugin_id,
            None,
            Some(handle.inner.exec_limits),
            None,
            handle.inner.plugin_overrides.as_ref(),
        )?;
        let av_return = av.value_i32.ok_or_else(|| {
            DialectError::Emit(format!(
                "expected i32 return from AV execution, got status={} trap={:?} msg={:?}",
                av.status, av.trap, av.message
            ))
        })?;
        let report = DialectExecReport {
            key: handle.inner.key.clone(),
            cache_hit: false,
            av_return,
            hir_atom_text: hir.atom_text,
            domain_rows: hir.domain_rows,
        };
        self.exec_cache.insert(cache_key, report.clone());
        Ok(report)
    }

    /// Emits A2R Rust output for `source` using the pinned dialect generation.
    pub fn compile_and_emit_rust(
        &self,
        handle: &DialectGenerationHandle,
        source: &str,
        out_dir: &Path,
    ) -> Result<EmitReport> {
        emit_target_with_options(
            &handle.inner.grammar,
            &handle.inner.dialect,
            source,
            &handle.inner.key.plugin_id,
            None,
            EmitTarget::Rust,
            out_dir,
            None,
            handle.inner.plugin_overrides.as_ref(),
        )
    }
}
