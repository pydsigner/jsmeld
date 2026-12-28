//! JavaScript/TypeScript compiler using SWC

use crate::config::JSMeldOptions;
use crate::errors::{JSMeldError, JSMeldResult};
use crate::util::{
    normalize_source_map, parse_es_version, source_maps_enabled, write_source_map_output,
    JSMeldOutput,
};
use std::path::Path;
use std::sync::Arc;
use swc::config::SourceMapsConfig;
use swc::{HandlerOpts, try_with_handler};
use swc::{Compiler as SwcCompiler, config::{Config, Options}};
use swc_common::{SourceMap, FilePathMapping, FileName, GLOBALS, Globals};

/// Compile a JavaScript/TypeScript file and return the output as a string.
///
/// # Arguments
///
/// * `entry` – Path to the source file.
/// * `options` – Compilation options.
pub fn compile(entry: String, options: JSMeldOptions) -> JSMeldResult<String> {
    Ok(compile_output(entry, options)?.code)
}

/// Compile a JavaScript/TypeScript file and return code plus an optional source map.
pub fn compile_output(entry: String, options: JSMeldOptions) -> JSMeldResult<JSMeldOutput> {
    let compiler = Compiler::new(options);
    let output = compiler.compile_file_output(&entry)?;
    write_source_map_output(&compiler.options, &output)?;
    Ok(output)
}

/// JavaScript/TypeScript compiler
#[derive(Clone)]
pub struct Compiler {
    options: JSMeldOptions,
    swc: Arc<SwcCompiler>,
    globals: Arc<Globals>,
}

impl Compiler {
    /// Create a new compiler instance with the given options.
    pub fn new(options: JSMeldOptions) -> Self {
        let cm = Arc::new(SourceMap::new(FilePathMapping::empty()));
        let globals = Arc::new(Globals::new());
        Compiler {
            options,
            swc: Arc::new(SwcCompiler::new(cm)),
            globals,
        }
    }

    /// Create a compiler that shares a source map and globals with another
    /// component (e.g. a bundler).
    pub fn with_source_map(
        options: JSMeldOptions,
        cm: Arc<SourceMap>,
        globals: Arc<Globals>,
    ) -> Self {
        Compiler {
            options,
            swc: Arc::new(SwcCompiler::new(cm)),
            globals,
        }
    }

    /// Return the source map used by this compiler.
    pub fn cm(&self) -> Arc<SourceMap> {
        self.swc.cm.clone()
    }

    /// Compile JavaScript/TypeScript code from a string
    ///
    /// # Arguments
    ///
    /// * `source` - The source code to compile
    /// * `filename` - The filename for error reporting
    ///
    /// # Returns
    ///
    /// The compiled code as a string
    pub fn compile(
        &self,
        source: &str,
        filename: &str,
    ) -> JSMeldResult<String> {
        Ok(self.compile_output(source, filename)?.code)
    }

    /// Compile JavaScript/TypeScript code and return code plus an optional source map.
    pub fn compile_output(
        &self,
        source: &str,
        filename: &str,
    ) -> JSMeldResult<JSMeldOutput> {
        GLOBALS.set(&self.globals, || {
            self.compile_internal(source, filename)
        })
    }

    fn compile_internal(
        &self,
        source: &str,
        filename: &str,
    ) -> JSMeldResult<JSMeldOutput> {
        let fm = self.swc.cm.new_source_file(
            FileName::Real(filename.into()).into(),
            source.to_string(),
        );

        let emit_source_map = source_maps_enabled(&self.options);
        let mut config = Config {
            minify: self.options.minify.into(),
            source_maps: Some(SourceMapsConfig::Bool(emit_source_map)),
            ..Default::default()
        };
        config.jsc.target = Some(parse_es_version(self.options.target.clone())?);
        let opts = Options {
            config,
            filename: filename.to_string(),
            ..Default::default()
        };

        let output = try_with_handler(self.swc.cm.clone(), HandlerOpts::default(), |handler| {
            self.swc.process_js_file(fm, handler, &opts)
        }).map_err(|err| JSMeldError::from(err.diagnostics()))?;

        let source_map = match output.map {
            Some(map) => {
                let base_dir = Path::new(filename).parent();
                Some(normalize_source_map(map, base_dir)?)
            }
            None => None,
        };

        Ok(JSMeldOutput {
            code: output.code,
            source_map,
        })
    }


    /// Compile a file from disk
    ///
    /// # Arguments
    ///
    /// * `file_path` - Path to the file to compile
    ///
    /// # Returns
    ///
    /// The compiled code as a string
    pub fn compile_file<P: AsRef<Path>>(
        &self,
        file_path: P,
    ) -> JSMeldResult<String> {
        Ok(self.compile_file_output(file_path)?.code)
    }

    /// Compile a file from disk and return code plus an optional source map.
    pub fn compile_file_output<P: AsRef<Path>>(
        &self,
        file_path: P,
    ) -> JSMeldResult<JSMeldOutput> {
        let path = file_path.as_ref();
        let source = std::fs::read_to_string(path)
            .map_err(|e| JSMeldError::IOError(e))?;

        let filename = path
            .to_str()
            .unwrap_or("unknown.js");

        self.compile_output(&source, filename)
    }

    /// Transform code with specific transforms
    ///
    /// # Arguments
    ///
    /// * `source` - The source code to transform
    /// * `filename` - The filename for error reporting
    /// * `_transforms` - List of transforms to apply
    ///
    /// # Returns
    ///
    /// The transformed code as a string
    pub fn transform(
        &self,
        source: &str,
        filename: &str,
        _transforms: Vec<String>,
    ) -> JSMeldResult<String> {
        GLOBALS.set(&self.globals, || {
            // For now, just compile with default options
            // TODO: Apply specific transforms based on the transforms list
            Ok(self.compile_internal(source, filename)?.code)
        })
    }
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new(JSMeldOptions::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compiler_creation() {
        let _compiler = Compiler::new(JSMeldOptions::default());
    }

    #[test]
    fn test_compile_simple_code() {
        let compiler = Compiler::new(JSMeldOptions::default());
        let result = compiler.compile(
            "const x = 42;",
            "test.js",
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_compile_typescript() {
        let compiler = Compiler::new(JSMeldOptions::default());
        let result = compiler.compile(
            "const x: number = 42;",
            "test.ts",
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_compile_minify_source_map() {
        let compiler = Compiler::new(JSMeldOptions {
            minify: true,
            source_map: true,
            ..Default::default()
        });
        let source = "const hello = 1;\nconsole.log(hello);\n";
        let output = compiler
            .compile_output(source, "test.js")
            .expect("minified compile should succeed");

        assert!(!output.code.contains('\n') || output.code.lines().count() <= 2);
        let map = output.source_map.expect("source map should be produced");
        let parsed: serde_json::Value = serde_json::from_str(&map).expect("map json");
        let sources = parsed["sources"].as_array().expect("sources array");
        assert!(
            sources.iter().any(|s| s.as_str().unwrap_or("").ends_with("test.js")),
            "source map should list the original file, got {sources:?}"
        );
        assert!(parsed["mappings"].as_str().unwrap_or("").len() > 0);
    }

    #[test]
    fn test_compile_file_source_map_uses_real_path() {
        let compiler = Compiler::new(JSMeldOptions {
            minify: true,
            source_map: true,
            ..Default::default()
        });
        let output = compiler
            .compile_file_output("examples/other.js")
            .expect("file compile should succeed");
        let map = output.source_map.expect("source map should be produced");
        let parsed: serde_json::Value = serde_json::from_str(&map).expect("map json");
        let sources = parsed["sources"].as_array().expect("sources array");
        let expected = std::fs::canonicalize("examples/other.js")
            .expect("example file should exist")
            .to_string_lossy()
            .into_owned();
        assert!(
            sources.iter().any(|s| s.as_str() == Some(expected.as_str())),
            "source map should list the canonical input path, got {sources:?}"
        );
    }
}
