use crate::config::JSMeldOptions;
use crate::errors::{JSMeldError, JSMeldResult};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use swc_common::source_map::{DefaultSourceMapGenConfig, SourceMapGenConfig};
use swc_common::{BytePos, FileName, LineCol, SourceMap};
use swc_ecma_ast::EsVersion;

/// Result of compilation or bundling, including an optional source map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JSMeldOutput {
    /// Generated JavaScript code.
    pub code: String,
    /// Source map JSON, present when source maps are enabled.
    pub source_map: Option<String>,
}

pub fn parse_es_version(s: String) -> JSMeldResult<EsVersion> {
    match s.to_lowercase().as_str() {
        "es3" => Ok(EsVersion::Es3),
        "es5" => Ok(EsVersion::Es5),
        "es2015" | "es6" => Ok(EsVersion::Es2015),
        "es2016" => Ok(EsVersion::Es2016),
        "es2017" => Ok(EsVersion::Es2017),
        "es2018" => Ok(EsVersion::Es2018),
        "es2019" => Ok(EsVersion::Es2019),
        "es2020" => Ok(EsVersion::Es2020),
        "es2021" => Ok(EsVersion::Es2021),
        "es2022" => Ok(EsVersion::Es2022),
        "es2023" => Ok(EsVersion::Es2023),
        "es2024" => Ok(EsVersion::Es2024),
        "esnext" => Ok(EsVersion::EsNext),
        _ => Err(JSMeldError::ConfigError(format!("Unknown ES version: {s}"))),
    }
}

/// Source maps should be generated when explicitly requested or when a map
/// output path is provided.
pub fn source_maps_enabled(options: &JSMeldOptions) -> bool {
    options.source_map || options.source_map_output.is_some()
}

struct CustodySourceMapGenConfig;

impl SourceMapGenConfig for CustodySourceMapGenConfig {
    fn file_name_to_source(&self, f: &FileName) -> String {
        match f {
            FileName::Real(path) => canonicalize_source_path(path),
            _ => DefaultSourceMapGenConfig.file_name_to_source(f),
        }
    }

    fn inline_sources_content(&self, _f: &FileName) -> bool {
        false
    }
}

fn canonicalize_source_path(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Build a source map JSON string from SWC codegen mappings.
pub fn serialize_source_map(
    cm: &SourceMap,
    mappings: &[(BytePos, LineCol)],
) -> JSMeldResult<String> {
    let map = cm.build_source_map(mappings, None, CustodySourceMapGenConfig);
    let mut buf = Vec::new();
    map.to_writer(&mut buf).map_err(|e| {
        JSMeldError::CompilationError(format!("Failed to write source map: {e}"))
    })?;
    String::from_utf8(buf).map_err(|e| {
        JSMeldError::CompilationError(format!("Source map was not valid UTF-8: {e}"))
    })
}

/// Rewrite source map `sources` to absolute filesystem paths when possible.
///
/// Anchovy custody tracking uses these paths to record every original file that
/// contributed to a compiled or bundled output.
pub fn normalize_source_map(map_json: String, base_dir: Option<&Path>) -> JSMeldResult<String> {
    let mut value: serde_json::Value = serde_json::from_str(&map_json)?;
    let source_root = value
        .get("sourceRoot")
        .and_then(|v| v.as_str())
        .map(PathBuf::from);

    if let Some(sources) = value.get_mut("sources").and_then(|s| s.as_array_mut()) {
        for source in sources {
            let Some(raw) = source.as_str() else {
                continue;
            };
            if raw.is_empty() {
                continue;
            }
            let resolved = resolve_source_path(raw, source_root.as_deref(), base_dir);
            *source = serde_json::Value::String(resolved);
        }
    }

    Ok(serde_json::to_string(&value)?)
}

/// Ensure every loaded input path is listed in `sources`, even if dead-code
/// elimination removed that file from the emitted JavaScript.
///
/// Extracted CSS modules are a common case: they still affect the build output
/// and must be visible to Anchovy custody tracking.
pub fn merge_source_map_sources(map_json: String, extra_sources: &[PathBuf]) -> JSMeldResult<String> {
    let mut value: serde_json::Value = serde_json::from_str(&map_json)?;
    let sources = value
        .as_object_mut()
        .and_then(|obj| obj.get_mut("sources"))
        .and_then(|s| s.as_array_mut());
    let Some(sources) = sources else {
        return Ok(map_json);
    };

    let mut seen: HashSet<String> = sources
        .iter()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect();

    for path in extra_sources {
        let resolved = canonicalize_source_path(path);
        if seen.insert(resolved.clone()) {
            sources.push(serde_json::Value::String(resolved));
        }
    }

    Ok(serde_json::to_string(&value)?)
}

fn resolve_source_path(raw: &str, source_root: Option<&Path>, base_dir: Option<&Path>) -> String {
    let raw_path = PathBuf::from(raw);
    if raw_path.is_absolute() || raw_path.exists() {
        return canonicalize_source_path(&raw_path);
    }

    if let Some(root) = source_root {
        let joined = root.join(&raw_path);
        if joined.exists() {
            return canonicalize_source_path(&joined);
        }
    }

    if let Some(base) = base_dir {
        let joined = base.join(&raw_path);
        if joined.exists() {
            return canonicalize_source_path(&joined);
        }
    }

    canonicalize_source_path(&raw_path)
}

/// Write a source map to `source_map_output` when that option is set.
pub fn write_source_map_output(options: &JSMeldOptions, output: &JSMeldOutput) -> JSMeldResult<()> {
    let Some(map_path) = options.source_map_output.as_deref() else {
        return Ok(());
    };
    let Some(map) = output.source_map.as_deref() else {
        return Err(JSMeldError::ConfigError(
            "source_map_output was set but no source map was generated".to_string(),
        ));
    };

    let path = Path::new(map_path);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(JSMeldError::IOError)?;
        }
    }
    std::fs::write(path, map).map_err(JSMeldError::IOError)?;
    Ok(())
}
