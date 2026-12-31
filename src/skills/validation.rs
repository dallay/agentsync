//! Offline skill quality validation.
//!
//! This module provides structural and fixture-based checks for skills
//! without executing any code, contacting external services, or invoking
//! model APIs. All validation is completely offline and deterministic.

use crate::diagnostics::{
    BoundedTraversal, Diagnostic, DiagnosticReport, ScanErrorCode, Severity, Span, ValidationRule,
    fingerprint, redact_evidence,
};
use crate::fs_confinement::open_root_directory;
use cap_fs_ext::DirExt;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Validate a skill directory and return a diagnostic report.
pub fn validate_skill(skill_path: &Path) -> Result<DiagnosticReport, ValidationError> {
    let mut findings = Vec::new();

    // Check if the skill directory exists
    if !skill_path.exists() {
        return Err(ValidationError::NotFound(skill_path.to_path_buf()));
    }

    if !skill_path.is_dir() {
        return Err(ValidationError::NotADirectory(skill_path.to_path_buf()));
    }

    let frontmatter_rule = ManifestFrontmatterRule {
        root: skill_path.to_path_buf(),
    };
    let required_fields_rule = RequiredFieldsRule {
        root: skill_path.to_path_buf(),
    };
    let references_rule = RelativeReferencesRule {
        root: skill_path.to_path_buf(),
    };
    let path_escape_rule = PathEscapeRule {
        root: skill_path.to_path_buf(),
    };
    let mut scanned_manifests: Vec<(PathBuf, Option<String>)> = Vec::new();

    // Traverse the skill directory with bounds
    let traversal = BoundedTraversal::new()
        .max_depth(10)
        .max_content_size(5 * 1024 * 1024) // 5MB
        .max_files(500);

    // Check each file
    let traversal_report = traversal.traverse_with_report(skill_path, |path, content| {
        if !is_skill_manifest(path) {
            return true;
        }

        let content = match std::str::from_utf8(content) {
            Ok(content) => content,
            Err(error) => {
                let span = std::str::from_utf8(&content[..error.valid_up_to()])
                    .map(|valid_prefix| span_at(valid_prefix, valid_prefix.len()))
                    .unwrap_or_else(|_| Span::line(1));
                findings.push(diagnostic(
                    "manifest-encoding",
                    Severity::Error,
                    path,
                    skill_path,
                    Some(span),
                    "SKILL.md is not valid UTF-8.",
                    None,
                ));
                scanned_manifests.push((path.to_path_buf(), None));
                return true;
            }
        };

        findings.extend(frontmatter_rule.check_text(path, content));
        findings.extend(required_fields_rule.check_text(path, content));
        findings.extend(references_rule.check_text(path, content));
        findings.extend(path_escape_rule.check_text(path, content));
        scanned_manifests.push((path.to_path_buf(), Some(content.to_string())));
        true // Continue traversal
    });
    for error in traversal_report.errors {
        let (rule_id, message) = match error.code {
            ScanErrorCode::InvalidTarget
            | ScanErrorCode::TargetNotFound
            | ScanErrorCode::PluginTrustUnavailable => (
                "traversal-read",
                "Skill target could not be resolved for inspection.",
            ),
            ScanErrorCode::MaxDepthExceeded => (
                "traversal-depth",
                "Skill directory exceeds maximum traversal depth.",
            ),
            ScanErrorCode::MaxFilesExceeded => {
                ("traversal-files", "Skill contains too many files.")
            }
            ScanErrorCode::MaxEntriesExceeded => (
                "traversal-entries",
                "Skill contains too many directory entries.",
            ),
            ScanErrorCode::MaxContentSizeExceeded => {
                ("traversal-size", "Skill total content size exceeds limit.")
            }
            ScanErrorCode::MaxFileSizeExceeded => {
                ("traversal-size", "Skill file size exceeds limit.")
            }
            ScanErrorCode::SymlinkSkipped => (
                "traversal-symlink",
                "Skill contains a symbolic link that was not traversed.",
            ),
            ScanErrorCode::RootReadFailed
            | ScanErrorCode::DirectoryReadFailed
            | ScanErrorCode::FileReadFailed => {
                ("traversal-read", "Skill content could not be read.")
            }
            ScanErrorCode::UnsupportedEntry => (
                "traversal-unsupported",
                "Skill contains an unsupported file type.",
            ),
            ScanErrorCode::UnsupportedContent => (
                "traversal-unsupported",
                "Skill content could not be inspected.",
            ),
            ScanErrorCode::CallbackStopped => (
                "traversal-stopped",
                "Skill traversal stopped before completion.",
            ),
        };
        let source_path = error
            .source_path
            .as_deref()
            .map(|path| skill_path.join(path).to_string_lossy().into_owned())
            .unwrap_or_else(|| skill_path.to_string_lossy().into_owned());
        let fingerprint_path = error.source_path.as_deref().unwrap_or_default();
        findings.push(Diagnostic {
            rule_id: rule_id.into(),
            target: None,
            severity: Severity::Error,
            fingerprint: fingerprint(rule_id, fingerprint_path, &None),
            source_path,
            span: None,
            message: message.into(),
            evidence: None,
        });
    }

    findings.extend(
        BundleIntegrityRule {
            _root: skill_path.to_path_buf(),
        }
        .check_scanned_manifests(&scanned_manifests),
    );

    Ok(DiagnosticReport::new(findings))
}

/// Error types for skill validation.
#[derive(Debug)]
pub enum ValidationError {
    NotFound(PathBuf),
    NotADirectory(PathBuf),
    IoError(std::io::Error),
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(path) => write!(f, "skill not found: {}", path.display()),
            Self::NotADirectory(path) => write!(f, "not a directory: {}", path.display()),
            Self::IoError(err) => write!(f, "I/O error: {}", err),
        }
    }
}

impl std::error::Error for ValidationError {}

/// Validate that SKILL.md has valid YAML frontmatter.
struct ManifestFrontmatterRule {
    root: PathBuf,
}

impl ValidationRule for ManifestFrontmatterRule {
    fn rule_id(&self) -> &str {
        "manifest-frontmatter"
    }

    fn default_severity(&self) -> Severity {
        Severity::Error
    }

    fn check_file(&self, path: &Path, content: &[u8]) -> Vec<Diagnostic> {
        if !is_skill_manifest(path) {
            return vec![];
        }

        let Ok(content) = std::str::from_utf8(content) else {
            return vec![];
        };
        self.check_text(path, content)
    }
}

impl ManifestFrontmatterRule {
    fn check_text(&self, path: &Path, content: &str) -> Vec<Diagnostic> {
        let Err(error) = parse_skill_frontmatter(content) else {
            return vec![];
        };
        let (span, message) = match error {
            FrontmatterError::MissingOpening => (
                Span::line(1),
                "SKILL.md does not start with YAML frontmatter delimiter (---).",
            ),
            FrontmatterError::MissingClosing => (
                Span::line(content.lines().count().max(1) as u32),
                "SKILL.md frontmatter is missing its closing delimiter (---).",
            ),
            FrontmatterError::InvalidYaml => {
                (Span::line(2), "SKILL.md frontmatter is not valid YAML.")
            }
            FrontmatterError::NotMapping => (
                Span::line(2),
                "SKILL.md frontmatter must be a YAML mapping.",
            ),
        };

        vec![diagnostic(
            self.rule_id(),
            self.default_severity(),
            path,
            &self.root,
            Some(span),
            message,
            None,
        )]
    }
}

/// Validate required fields in SKILL.md frontmatter.
struct RequiredFieldsRule {
    root: PathBuf,
}

impl ValidationRule for RequiredFieldsRule {
    fn rule_id(&self) -> &str {
        "required-fields"
    }

    fn default_severity(&self) -> Severity {
        Severity::Error
    }

    fn check_file(&self, path: &Path, content: &[u8]) -> Vec<Diagnostic> {
        if !is_skill_manifest(path) {
            return vec![];
        }

        let Ok(content) = std::str::from_utf8(content) else {
            return vec![];
        };
        self.check_text(path, content)
    }
}

impl RequiredFieldsRule {
    fn check_text(&self, path: &Path, content: &str) -> Vec<Diagnostic> {
        let Ok((frontmatter, value)) = parse_skill_frontmatter(content) else {
            return vec![];
        };
        let Some(fields) = value.as_object() else {
            return vec![];
        };
        let mut findings = Vec::new();

        let directory_name = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str().map(str::to_string))
            .or_else(|| {
                self.root
                    .canonicalize()
                    .ok()
                    .and_then(|root| root.file_name()?.to_str().map(str::to_string))
            });
        match fields.get("name").and_then(Value::as_str) {
            Some(name) if is_valid_skill_name(name) && directory_name.as_deref() == Some(name) => {}
            Some(_) => findings.push(diagnostic(
                self.rule_id(),
                self.default_severity(),
                path,
                &self.root,
                Some(frontmatter_field_span(content, &frontmatter, "name")),
                if fields
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(is_valid_skill_name)
                {
                    "SKILL.md 'name' must match its parent directory name."
                } else {
                    "SKILL.md 'name' must be 1-64 lowercase Unicode letters or numbers, separated by single hyphens."
                },
                None,
            )),
            None => findings.push(diagnostic_with_fingerprint_component(
                self.rule_id(),
                self.default_severity(),
                path,
                &self.root,
                Some(frontmatter_field_span(content, &frontmatter, "name")),
                "missing:name",
                "SKILL.md frontmatter is missing required string field 'name'.",
            )),
        }

        match fields.get("description").and_then(Value::as_str) {
            Some(description)
                if !description.trim().is_empty() && description.chars().count() <= 1024 => {}
            Some(_) => findings.push(diagnostic(
                self.rule_id(),
                self.default_severity(),
                path,
                &self.root,
                Some(frontmatter_field_span(content, &frontmatter, "description")),
                "SKILL.md 'description' must be a non-empty string of at most 1024 characters.",
                None,
            )),
            None => findings.push(diagnostic_with_fingerprint_component(
                self.rule_id(),
                self.default_severity(),
                path,
                &self.root,
                Some(frontmatter_field_span(content, &frontmatter, "description")),
                "missing:description",
                "SKILL.md frontmatter is missing required string field 'description'.",
            )),
        }

        for (field, max_length) in [
            ("license", None),
            ("allowed-tools", None),
            ("compatibility", Some(500)),
        ] {
            let Some(value) = fields.get(field) else {
                continue;
            };
            let Some(value) = value.as_str() else {
                findings.push(diagnostic(
                    self.rule_id(),
                    self.default_severity(),
                    path,
                    &self.root,
                    Some(frontmatter_field_span(content, &frontmatter, field)),
                    &format!("SKILL.md '{field}' must be a string."),
                    None,
                ));
                continue;
            };
            if max_length.is_some_and(|max| value.trim().is_empty() || value.chars().count() > max)
            {
                findings.push(diagnostic(
                    self.rule_id(),
                    self.default_severity(),
                    path,
                    &self.root,
                    Some(frontmatter_field_span(content, &frontmatter, field)),
                    &format!("SKILL.md '{field}' must contain 1-500 characters."),
                    None,
                ));
            }
        }

        if fields.get("metadata").is_some_and(|metadata| {
            !metadata
                .as_object()
                .is_some_and(|metadata| metadata.values().all(Value::is_string))
                || !metadata_keys_are_strings(frontmatter.yaml)
        }) {
            findings.push(diagnostic(
                self.rule_id(),
                self.default_severity(),
                path,
                &self.root,
                Some(frontmatter_field_span(content, &frontmatter, "metadata")),
                "SKILL.md 'metadata' must be a mapping of string keys to string values.",
                None,
            ));
        }

        findings
    }
}

/// Validate that local references exist.
struct RelativeReferencesRule {
    root: PathBuf,
}

impl ValidationRule for RelativeReferencesRule {
    fn rule_id(&self) -> &str {
        "relative-references"
    }

    fn default_severity(&self) -> Severity {
        Severity::Error
    }

    fn check_file(&self, path: &Path, content: &[u8]) -> Vec<Diagnostic> {
        if !is_skill_manifest(path) {
            return vec![];
        }

        let Ok(content) = std::str::from_utf8(content) else {
            return vec![];
        };
        self.check_text(path, content)
    }
}

impl RelativeReferencesRule {
    fn check_text(&self, path: &Path, content: &str) -> Vec<Diagnostic> {
        let Ok((frontmatter, value)) = parse_skill_frontmatter(content) else {
            return vec![];
        };
        let source_dir = path.parent().unwrap_or(&self.root);

        collect_references(content, &frontmatter, &value)
            .into_iter()
            .filter_map(|reference| {
                let target_path = local_reference_path(&reference.target)?;
                if !matches!(
                    inspect_local_reference(
                        &self.root,
                        source_dir,
                        &target_path.path,
                        target_path.requires_directory,
                    ),
                    ReferenceInspection::Missing
                ) {
                    return None;
                }

                Some(diagnostic(
                    self.rule_id(),
                    self.default_severity(),
                    path,
                    &self.root,
                    Some(reference.span),
                    "Local skill reference does not resolve to a file or directory.",
                    None,
                ))
            })
            .collect()
    }
}

/// Validate that actual local references do not escape the skill root.
struct PathEscapeRule {
    root: PathBuf,
}

impl ValidationRule for PathEscapeRule {
    fn rule_id(&self) -> &str {
        "path-escape"
    }

    fn default_severity(&self) -> Severity {
        Severity::Error
    }

    fn check_file(&self, path: &Path, content: &[u8]) -> Vec<Diagnostic> {
        if !is_skill_manifest(path) {
            return vec![];
        }

        let Ok(content) = std::str::from_utf8(content) else {
            return vec![];
        };
        self.check_text(path, content)
    }
}

impl PathEscapeRule {
    fn check_text(&self, path: &Path, content: &str) -> Vec<Diagnostic> {
        let Ok((frontmatter, value)) = parse_skill_frontmatter(content) else {
            return vec![];
        };
        let source_dir = path.parent().unwrap_or(&self.root);

        collect_references(content, &frontmatter, &value)
            .into_iter()
            .filter_map(|reference| {
                let target_path = local_reference_path(&reference.target)?;
                matches!(
                    inspect_local_reference(
                        &self.root,
                        source_dir,
                        &target_path.path,
                        target_path.requires_directory,
                    ),
                    ReferenceInspection::Unsafe
                )
                .then(|| {
                    diagnostic(
                        self.rule_id(),
                        self.default_severity(),
                        path,
                        &self.root,
                        Some(reference.span),
                        "Local skill reference cannot be safely verified within the skill directory.",
                        None,
                    )
                })
            })
            .collect()
    }
}

/// Validate bundle integrity.
struct BundleIntegrityRule {
    _root: PathBuf,
}

impl ValidationRule for BundleIntegrityRule {
    fn rule_id(&self) -> &str {
        "bundle-integrity"
    }

    fn default_severity(&self) -> Severity {
        Severity::Warning
    }

    fn check_file(&self, _path: &Path, _content: &[u8]) -> Vec<Diagnostic> {
        vec![]
    }
}

impl BundleIntegrityRule {
    fn check_scanned_manifests(&self, manifests: &[(PathBuf, Option<String>)]) -> Vec<Diagnostic> {
        let mut findings = Vec::new();
        let root_manifest = self._root.join("SKILL.md");
        let manifest_was_scanned = manifests.iter().any(|(path, _)| path == &root_manifest);
        let manifest_metadata = std::fs::symlink_metadata(&root_manifest);
        let manifest_is_missing = manifest_metadata
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        let manifest_is_directory = manifest_metadata
            .as_ref()
            .is_ok_and(|metadata| metadata.is_dir());

        if !manifest_was_scanned && (manifest_is_missing || manifest_is_directory) {
            findings.push(diagnostic(
                self.rule_id(),
                Severity::Error,
                &self._root,
                &self._root,
                None,
                if manifest_is_directory {
                    "SKILL.md must be a regular file, not a directory."
                } else {
                    "Skill directory is missing SKILL.md."
                },
                None,
            ));
        }

        let mut seen_names = std::collections::HashSet::new();
        let mut duplicate_names = std::collections::HashSet::new();
        for (manifest_path, content) in manifests {
            if manifest_path == &root_manifest
                || manifest_path.parent().and_then(Path::parent) != Some(self._root.as_path())
            {
                continue;
            }

            let Some(content) = content.as_deref() else {
                continue;
            };
            let Ok((frontmatter, manifest)) = parse_skill_frontmatter(content) else {
                continue;
            };
            let Some(name) = manifest.get("name").and_then(Value::as_str) else {
                continue;
            };
            if !is_valid_skill_name(name) {
                continue;
            }
            if !seen_names.insert(name.to_string()) && duplicate_names.insert(name.to_string()) {
                findings.push(diagnostic(
                    "duplicate-id",
                    Severity::Error,
                    manifest_path,
                    &self._root,
                    Some(frontmatter_field_span(content, &frontmatter, "name")),
                    "Bundle contains duplicate skill names.",
                    Some(name.to_string()),
                ));
            }
        }

        findings
    }
}

#[derive(Debug)]
enum FrontmatterError {
    MissingOpening,
    MissingClosing,
    InvalidYaml,
    NotMapping,
}

struct Frontmatter<'a> {
    yaml: &'a str,
    yaml_offset: usize,
    yaml_start_line: u32,
    body: &'a str,
    body_offset: usize,
}

fn is_skill_manifest(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some("SKILL.md")
}

fn parse_skill_frontmatter(content: &str) -> Result<(Frontmatter<'_>, Value), FrontmatterError> {
    let frontmatter = extract_frontmatter(content)?;
    let value = serde_saphyr::from_str_with_options::<Value>(
        frontmatter.yaml,
        serde_saphyr::options! { strict_booleans: true },
    )
    .map_err(|_| FrontmatterError::InvalidYaml)?;
    if !value.is_object() {
        return Err(FrontmatterError::NotMapping);
    }
    Ok((frontmatter, value))
}

fn metadata_keys_are_strings(yaml: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct MetadataKeyValidation {
        #[serde(default)]
        metadata: Option<std::collections::BTreeMap<StringYamlKey, serde::de::IgnoredAny>>,
    }

    let Ok(validation) = serde_saphyr::from_str_with_options::<MetadataKeyValidation>(
        yaml,
        serde_saphyr::options! { strict_booleans: true },
    ) else {
        return false;
    };
    validation.metadata.is_some()
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct StringYamlKey(String);

impl<'de> serde::Deserialize<'de> for StringYamlKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StringYamlKeyVisitor;

        impl serde::de::Visitor<'_> for StringYamlKeyVisitor {
            type Value = StringYamlKey;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a string YAML mapping key")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(StringYamlKey(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(StringYamlKey(value))
            }
        }

        deserializer.deserialize_any(StringYamlKeyVisitor)
    }
}

fn extract_frontmatter(content: &str) -> Result<Frontmatter<'_>, FrontmatterError> {
    let mut offset = 0;
    let mut yaml_offset = 0;

    for (index, line) in content.split_inclusive('\n').enumerate() {
        let text = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .strip_suffix('\r')
            .unwrap_or_else(|| line.strip_suffix('\n').unwrap_or(line));

        if index == 0 {
            if text != "---" {
                return Err(FrontmatterError::MissingOpening);
            }
            yaml_offset = offset + line.len();
        } else if text == "---" {
            let body_offset = offset + line.len();
            return Ok(Frontmatter {
                yaml: &content[yaml_offset..offset],
                yaml_offset,
                yaml_start_line: 2,
                body: &content[body_offset..],
                body_offset,
            });
        }

        offset += line.len();
    }

    if content.is_empty() {
        Err(FrontmatterError::MissingOpening)
    } else {
        Err(FrontmatterError::MissingClosing)
    }
}

pub(crate) fn is_valid_skill_name(name: &str) -> bool {
    let characters = name.chars().collect::<Vec<_>>();
    !characters.is_empty()
        && characters.len() <= 64
        && characters.first() != Some(&'-')
        && characters.last() != Some(&'-')
        && !name.contains("--")
        && characters.into_iter().all(|character| {
            character == '-'
                || (is_unicode_letter_or_number(character)
                    && (character.is_lowercase() || character.is_numeric()))
        })
}

fn is_unicode_letter_or_number(character: char) -> bool {
    static UNICODE_LETTER_OR_NUMBER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| {
            regex::Regex::new(r"\A[\p{L}\p{N}]\z")
                .expect("Unicode letter/number character class must compile")
        });
    let mut encoded = [0; 4];
    UNICODE_LETTER_OR_NUMBER.is_match(character.encode_utf8(&mut encoded))
}

fn diagnostic(
    rule_id: &str,
    severity: Severity,
    path: &Path,
    root: &Path,
    span: Option<Span>,
    message: &str,
    evidence: Option<String>,
) -> Diagnostic {
    let source_path = path.to_string_lossy().into_owned();
    let fingerprint_path = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
    let evidence = evidence.map(|value| redact_evidence(&value));
    Diagnostic {
        rule_id: rule_id.into(),
        target: None,
        severity,
        fingerprint: fingerprint(rule_id, &fingerprint_path, &span),
        source_path,
        span,
        message: message.into(),
        evidence,
    }
}

fn diagnostic_with_fingerprint_component(
    rule_id: &str,
    severity: Severity,
    path: &Path,
    root: &Path,
    span: Option<Span>,
    fingerprint_component: &str,
    message: &str,
) -> Diagnostic {
    let mut diagnostic = diagnostic(rule_id, severity, path, root, span, message, None);
    let fingerprint_rule = format!("{rule_id}:{fingerprint_component}");
    let fingerprint_path = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
    diagnostic.fingerprint = fingerprint(&fingerprint_rule, &fingerprint_path, &diagnostic.span);
    diagnostic
}

fn frontmatter_field_span(content: &str, frontmatter: &Frontmatter<'_>, field: &str) -> Span {
    let mut offset = frontmatter.yaml_offset;
    for line in frontmatter.yaml.split_inclusive('\n') {
        if yaml_line_has_key(line, field) {
            return span_at(content, offset);
        }
        offset += line.len();
    }
    Span::line(frontmatter.yaml_start_line)
}

fn yaml_line_has_key(line: &str, key: &str) -> bool {
    if line.as_bytes().first().is_some_and(u8::is_ascii_whitespace) {
        return false;
    }
    line.split_once(':').is_some_and(|(candidate, _)| {
        let candidate = candidate.trim();
        let candidate = candidate
            .strip_prefix('"')
            .and_then(|candidate| candidate.strip_suffix('"'))
            .or_else(|| {
                candidate
                    .strip_prefix('\'')
                    .and_then(|candidate| candidate.strip_suffix('\''))
            })
            .unwrap_or(candidate);
        candidate == key
    })
}

#[derive(Clone)]
struct ReferenceTarget {
    target: String,
    span: Span,
}

struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    fn new(content: &str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(content.match_indices('\n').map(|(offset, _)| offset + 1));
        Self { line_starts }
    }

    fn span_at(&self, content: &str, byte_offset: usize) -> Span {
        let byte_offset = byte_offset.min(content.len());
        let line_index = self
            .line_starts
            .partition_point(|line_start| *line_start <= byte_offset)
            .saturating_sub(1);
        let line_start = self.line_starts[line_index];
        Span {
            line: line_index as u32 + 1,
            column: Some(content[line_start..byte_offset].chars().count() as u32 + 1),
            byte_offset: Some(byte_offset),
        }
    }
}

fn collect_references(
    content: &str,
    frontmatter: &Frontmatter<'_>,
    manifest: &Value,
) -> Vec<ReferenceTarget> {
    let mut references = extract_markdown_links(content, frontmatter.body, frontmatter.body_offset);
    collect_frontmatter_references(content, frontmatter, manifest, &mut references);
    references
}

fn collect_frontmatter_references(
    content: &str,
    frontmatter: &Frontmatter<'_>,
    value: &Value,
    references: &mut Vec<ReferenceTarget>,
) {
    if let Some(fields) = value.as_object() {
        for (key, value) in fields {
            if matches!(key.as_str(), "reference" | "file" | "path") {
                collect_reference_values(content, frontmatter, key, value, references);
            }
        }
    }
}

fn collect_reference_values(
    content: &str,
    frontmatter: &Frontmatter<'_>,
    key: &str,
    value: &Value,
    references: &mut Vec<ReferenceTarget>,
) {
    match value {
        Value::String(target) if !target.trim().is_empty() => {
            references.push(ReferenceTarget {
                target: target.clone(),
                span: frontmatter_reference_span(content, frontmatter, key, target),
            });
        }
        _ => {}
    }
}

fn frontmatter_reference_span(
    content: &str,
    frontmatter: &Frontmatter<'_>,
    key: &str,
    target: &str,
) -> Span {
    let mut offset = frontmatter.yaml_offset;
    for line in frontmatter.yaml.split_inclusive('\n') {
        if yaml_line_has_key(line, key)
            && let Some((_, value)) = line.split_once(':')
            && let Some(target_offset) = value.find(target)
        {
            return span_at(content, offset + line.len() - value.len() + target_offset);
        }
        offset += line.len();
    }
    frontmatter_field_span(content, frontmatter, key)
}

fn span_at(content: &str, byte_offset: usize) -> Span {
    let byte_offset = byte_offset.min(content.len());
    let prefix = &content[..byte_offset];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count() as u32 + 1;
    let column = prefix
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count() as u32
        + 1;
    Span {
        line,
        column: Some(column),
        byte_offset: Some(byte_offset),
    }
}

fn extract_markdown_links(
    full_content: &str,
    body: &str,
    base_offset: usize,
) -> Vec<ReferenceTarget> {
    let mut references = Vec::new();
    let lines = LineIndex::new(full_content);
    let code_mask = markdown_code_mask(body);
    let bytes = body.as_bytes();
    let escaped = markdown_escaped_mask(bytes);
    let matching_brackets = matching_delimiters(bytes, &code_mask, &escaped, b'[', b']');
    let mut link_openings = vec![false; bytes.len()];
    for label_end in matching_brackets.iter().flatten() {
        if bytes.get(label_end + 1) == Some(&b'(') {
            link_openings[label_end + 1] = true;
        }
    }
    let matching_parentheses =
        matching_link_parentheses(bytes, &code_mask, &escaped, &link_openings);
    let mut index = 0;
    let mut line_cursor = 0;
    let mut line_start = 0;

    while index < bytes.len() {
        while line_cursor < index {
            if bytes[line_cursor] == b'\n' {
                line_start = line_cursor + 1;
            }
            line_cursor += 1;
        }

        if bytes[index] != b'[' || code_mask[index] || escaped[index] {
            index += 1;
            continue;
        }

        let Some(label_end) = matching_brackets[index] else {
            index += 1;
            continue;
        };
        let after_label = label_end + 1;
        if bytes.get(after_label) == Some(&b'(') {
            let Some(closing) = matching_parentheses[after_label] else {
                index = bytes.len();
                continue;
            };
            if let Some((target, target_offset)) =
                inline_link_destination(body, after_label, closing, &code_mask, &escaped)
            {
                references.push(ReferenceTarget {
                    target,
                    span: lines.span_at(full_content, base_offset + target_offset),
                });
            }
            index = closing + 1;
            continue;
        }

        if let Some((target, target_offset)) =
            markdown_reference_definition(body, index, label_end, line_start, &code_mask, &escaped)
        {
            references.push(ReferenceTarget {
                target,
                span: lines.span_at(full_content, base_offset + target_offset),
            });
        }
        index = label_end + 1;
    }

    references
}

fn opens_fence(line: &str) -> Option<(u8, usize)> {
    let bytes = line.as_bytes();
    let mut start = 0;
    while start < bytes.len() && bytes[start] == b' ' && start < 3 {
        start += 1;
    }
    let marker = *bytes.get(start)?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let mut end = start;
    while bytes.get(end) == Some(&marker) {
        end += 1;
    }
    (end - start >= 3).then_some((marker, end - start))
}

fn leading_whitespace_columns(line: &str) -> usize {
    let mut columns = 0;
    for byte in line.bytes() {
        match byte {
            b' ' => columns += 1,
            b'\t' => columns += 4 - columns % 4,
            _ => break,
        }
    }
    columns
}

fn list_marker_indentation(line: &str) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut marker_start = 0;
    let mut marker_indent = 0;
    while let Some(byte) = bytes.get(marker_start) {
        match byte {
            b' ' => {
                marker_indent += 1;
                marker_start += 1;
            }
            b'\t' => {
                marker_indent += 4 - marker_indent % 4;
                marker_start += 1;
            }
            _ => break,
        }
    }

    let marker_end = match bytes.get(marker_start)? {
        b'-' | b'+' | b'*' => marker_start + 1,
        b'0'..=b'9' => {
            let mut end = marker_start;
            while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            if !matches!(bytes.get(end), Some(b'.' | b')')) {
                return None;
            }
            end + 1
        }
        _ => return None,
    };
    if !bytes
        .get(marker_end)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        return None;
    }

    let mut padding_end = marker_end;
    let mut padding_columns = 0;
    while let Some(byte) = bytes.get(padding_end) {
        match byte {
            b' ' => {
                padding_columns += 1;
                padding_end += 1;
            }
            b'\t' => {
                padding_columns +=
                    4 - (marker_indent + marker_end - marker_start + padding_columns) % 4;
                padding_end += 1;
            }
            _ => break,
        }
    }
    if padding_columns == 0 {
        return None;
    }
    if padding_columns > 4 {
        padding_columns = 1;
    }

    Some((
        marker_indent,
        marker_indent + marker_end - marker_start + padding_columns,
    ))
}

fn is_indented_code(line: &str, list_content_indent: Option<usize>) -> bool {
    let indent = leading_whitespace_columns(line);
    indent >= list_content_indent.map_or(4, |content_indent| content_indent + 4)
}

fn closes_fence(line: &str, fence: (u8, usize)) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while start < bytes.len() && bytes[start] == b' ' && start < 3 {
        start += 1;
    }
    let mut end = start;
    while bytes.get(end) == Some(&fence.0) {
        end += 1;
    }
    end - start >= fence.1 && bytes[end..].iter().all(u8::is_ascii_whitespace)
}

fn markdown_code_mask(content: &str) -> Vec<bool> {
    let bytes = content.as_bytes();
    let mut mask = vec![false; bytes.len()];
    let mut offset = 0;
    let mut fence = None;
    let mut list_indents = Vec::<(usize, usize)>::new();
    let mut indented_code_indent = None;
    let mut previous_line_blank = true;

    for raw_line in content.split_inclusive('\n') {
        let line = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or_else(|| raw_line.strip_suffix('\n').unwrap_or(raw_line));
        let end = offset + raw_line.len();

        let in_indented_code = if fence.is_none() && !line.trim().is_empty() {
            if let Some(code_indent) = indented_code_indent {
                if leading_whitespace_columns(line) >= code_indent {
                    mask[offset..end].fill(true);
                    true
                } else {
                    indented_code_indent = None;
                    false
                }
            } else {
                false
            }
        } else {
            false
        };

        if !in_indented_code {
            if let Some(active_fence) = fence {
                mask[offset..end].fill(true);
                if closes_fence(line, active_fence) {
                    fence = None;
                }
            } else if let Some(opening_fence) = opens_fence(line) {
                mask[offset..end].fill(true);
                fence = Some(opening_fence);
            } else if let Some((marker_indent, content_indent)) = list_marker_indentation(line) {
                while list_indents
                    .last()
                    .is_some_and(|(indent, _)| *indent >= marker_indent)
                {
                    list_indents.pop();
                }
                let code_indent = list_indents
                    .last()
                    .map_or(4, |(_, content_indent)| content_indent + 4);
                if marker_indent >= code_indent && (list_indents.is_empty() || previous_line_blank)
                {
                    mask[offset..end].fill(true);
                    indented_code_indent = Some(code_indent);
                } else {
                    list_indents.push((marker_indent, content_indent));
                }
            } else if !line.trim().is_empty() {
                let indent = leading_whitespace_columns(line);
                while list_indents
                    .last()
                    .is_some_and(|(_, content_indent)| indent < *content_indent)
                {
                    list_indents.pop();
                }
                let list_content_indent = list_indents.last().map(|(_, indent)| *indent);
                if (previous_line_blank || list_content_indent.is_none())
                    && is_indented_code(line, list_content_indent)
                {
                    mask[offset..end].fill(true);
                    indented_code_indent =
                        Some(list_content_indent.map_or(4, |content_indent| content_indent + 4));
                }
            }
        }

        previous_line_blank = line.trim().is_empty();
        offset = end;
    }

    let escaped = markdown_escaped_mask(bytes);
    let mut runs = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'`' || mask[index] || escaped[index] {
            index += 1;
            continue;
        }

        let start = index;
        while bytes.get(index) == Some(&b'`') && !mask[index] && !escaped[index] {
            index += 1;
        }
        runs.push((start, index));
    }

    let mut next_run_by_length = HashMap::new();
    let mut matching_runs = vec![None; bytes.len()];
    for (start, end) in runs.into_iter().rev() {
        let length = end - start;
        if let Some(closing_start) = next_run_by_length.get(&length) {
            matching_runs[start] = Some(*closing_start);
        }
        next_run_by_length.insert(length, start);
    }

    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'`' || mask[index] || escaped[index] {
            index += 1;
            continue;
        }

        let mut opening_end = index;
        while bytes.get(opening_end) == Some(&b'`') && !mask[opening_end] && !escaped[opening_end] {
            opening_end += 1;
        }
        let run_length = opening_end - index;
        let Some(closing_start) = matching_runs[index] else {
            index = opening_end;
            continue;
        };
        let closing_end = closing_start + run_length;
        mask[index..closing_end].fill(true);
        index = closing_end;
    }

    let mut index = 0;
    while index + 4 <= bytes.len() {
        if mask[index] || &bytes[index..index + 4] != b"<!--" || escaped[index] {
            index += 1;
            continue;
        }

        let start = index;
        index += 4;
        while index + 3 <= bytes.len() && &bytes[index..index + 3] != b"-->" {
            index += 1;
        }
        if index + 3 <= bytes.len() {
            index += 3;
        } else {
            index = bytes.len();
        }
        mask[start..index].fill(true);
    }

    mask
}

fn markdown_escaped_mask(bytes: &[u8]) -> Vec<bool> {
    let mut escaped = vec![false; bytes.len()];
    let mut preceding_backslashes = 0;
    for (index, byte) in bytes.iter().enumerate() {
        escaped[index] = preceding_backslashes % 2 == 1;
        if *byte == b'\\' {
            preceding_backslashes += 1;
        } else {
            preceding_backslashes = 0;
        }
    }
    escaped
}

fn matching_delimiters(
    bytes: &[u8],
    code_mask: &[bool],
    escaped: &[bool],
    opening: u8,
    closing: u8,
) -> Vec<Option<usize>> {
    let mut matches = vec![None; bytes.len()];
    let mut stack = Vec::new();
    for index in 0..bytes.len() {
        if code_mask[index] || escaped[index] {
            continue;
        }
        if bytes[index] == opening {
            stack.push(index);
        } else if bytes[index] == closing
            && let Some(opening_index) = stack.pop()
        {
            matches[opening_index] = Some(index);
        }
    }
    matches
}

fn matching_link_parentheses(
    bytes: &[u8],
    code_mask: &[bool],
    escaped: &[bool],
    link_openings: &[bool],
) -> Vec<Option<usize>> {
    let mut matches = vec![None; bytes.len()];
    let mut stack = Vec::new();
    let mut title_quote = None;
    let mut whitespace_before_quote = false;
    for index in 0..bytes.len() {
        if code_mask[index] || escaped[index] {
            continue;
        }

        if let Some(quote) = title_quote {
            if bytes[index] == quote {
                title_quote = None;
            }
            continue;
        }

        if stack.len() == 1 && link_openings[stack[0]] {
            if whitespace_before_quote && matches!(bytes[index], b'"' | b'\'') {
                title_quote = Some(bytes[index]);
                whitespace_before_quote = false;
                continue;
            }
            whitespace_before_quote = bytes[index].is_ascii_whitespace();
        } else {
            whitespace_before_quote = false;
        }

        match bytes[index] {
            b'(' => stack.push(index),
            b')' => {
                if let Some(opening) = stack.pop() {
                    matches[opening] = Some(index);
                }
                whitespace_before_quote = false;
            }
            _ => {}
        }
    }
    matches
}

fn skip_markdown_whitespace(
    bytes: &[u8],
    mut index: usize,
    max_newlines: Option<usize>,
) -> Option<usize> {
    let mut newlines = 0;
    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        if bytes[index] == b'\n' {
            newlines += 1;
            if max_newlines.is_some_and(|maximum| newlines > maximum) {
                return None;
            }
        }
        index += 1;
    }
    Some(index)
}

fn inline_link_destination(
    content: &str,
    opening: usize,
    closing: usize,
    code_mask: &[bool],
    escaped: &[bool],
) -> Option<(String, usize)> {
    let bytes = content.as_bytes();
    let mut index = skip_markdown_whitespace(bytes, opening + 1, None)?;
    if index >= closing {
        return None;
    }
    if bytes.get(index) == Some(&b'<') {
        let start = index + 1;
        let end = find_unescaped_byte(bytes, code_mask, escaped, start, closing, b'>')?;
        link_title_end(bytes, escaped, end + 1, closing)?;
        return Some((decode_markdown_destination(&content[start..end]), start));
    }

    let start = index;
    let mut nested_parentheses = 0;
    while index <= closing {
        if index == closing {
            return (index > start && nested_parentheses == 0)
                .then(|| (decode_markdown_destination(&content[start..index]), start));
        }
        if code_mask[index] {
            return None;
        }
        if escaped[index] {
            index += 1;
            continue;
        }
        match bytes[index] {
            b'(' => nested_parentheses += 1,
            b')' if nested_parentheses == 0 => return None,
            b')' => nested_parentheses -= 1,
            byte if byte.is_ascii_whitespace() && nested_parentheses == 0 => {
                if index == start {
                    return None;
                }
                link_title_end(bytes, escaped, index, closing)?;
                return Some((decode_markdown_destination(&content[start..index]), start));
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn link_title_end(
    bytes: &[u8],
    escaped: &[bool],
    mut index: usize,
    closing: usize,
) -> Option<usize> {
    if index > closing {
        return None;
    }
    index = skip_markdown_whitespace(bytes, index, None)?;
    match bytes.get(index)? {
        b')' if index == closing => Some(index),
        b'"' | b'\'' => {
            let quote = bytes[index];
            index += 1;
            while index < closing {
                if bytes[index] == quote && !escaped[index] {
                    index = skip_markdown_whitespace(bytes, index + 1, None)?;
                    return (index == closing).then_some(index);
                }
                index += 1;
            }
            None
        }
        b'(' => {
            let mut depth = 1;
            index += 1;
            while index < closing {
                if escaped[index] {
                    index += 1;
                    continue;
                }
                match bytes[index] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            index = skip_markdown_whitespace(bytes, index + 1, None)?;
                            return (index == closing).then_some(index);
                        }
                    }
                    _ => {}
                }
                index += 1;
            }
            None
        }
        _ => None,
    }
}

fn find_unescaped_byte(
    bytes: &[u8],
    code_mask: &[bool],
    escaped: &[bool],
    mut index: usize,
    end: usize,
    needle: u8,
) -> Option<usize> {
    while index < end {
        if bytes[index] == needle && !code_mask[index] && !escaped[index] {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn markdown_reference_definition(
    content: &str,
    opening: usize,
    label_end: usize,
    line_start: usize,
    code_mask: &[bool],
    escaped: &[bool],
) -> Option<(String, usize)> {
    let bytes = content.as_bytes();
    let prefix = &bytes[line_start..opening];
    if prefix.len() > 3 || !prefix.iter().all(|byte| *byte == b' ') {
        return None;
    }

    let colon = skip_markdown_whitespace(bytes, label_end + 1, Some(1))?;
    if bytes.get(colon) != Some(&b':') {
        return None;
    }
    let start = skip_markdown_whitespace(bytes, colon + 1, None)?;
    let (destination_start, destination_end) = if bytes.get(start) == Some(&b'<') {
        let end = find_unescaped_byte(bytes, code_mask, escaped, start + 1, bytes.len(), b'>')?;
        (start + 1, end)
    } else {
        let end = bytes[start..]
            .iter()
            .position(u8::is_ascii_whitespace)
            .map_or(bytes.len(), |position| start + position);
        (start, end)
    };
    if destination_start == destination_end {
        return None;
    }
    Some((
        decode_markdown_destination(&content[destination_start..destination_end]),
        destination_start,
    ))
}

fn unescape_markdown(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\\' {
            if let Some(escaped) = chars.next_if(|next| next.is_ascii_punctuation()) {
                output.push(escaped);
            } else {
                output.push(character);
            }
        } else {
            output.push(character);
        }
    }
    output
}

fn decode_markdown_destination(value: &str) -> String {
    html_escape::decode_html_entities(&unescape_markdown(value)).into_owned()
}

struct LocalReferencePath {
    path: PathBuf,
    requires_directory: bool,
}

fn local_reference_path(target: &str) -> Option<LocalReferencePath> {
    let target = target.trim();
    if target.is_empty() || target.starts_with('#') || target.starts_with("//") {
        return None;
    }
    if is_file_uri(target) || is_windows_absolute_path(target) {
        return Some(LocalReferencePath {
            path: PathBuf::from("/"),
            requires_directory: false,
        });
    }
    if has_uri_scheme(target) {
        return None;
    }

    let end = target
        .char_indices()
        .find_map(|(index, character)| matches!(character, '?' | '#').then_some(index))
        .unwrap_or(target.len());
    let decoded = percent_decode(&target[..end]);
    if decoded.is_empty() {
        return None;
    }
    let requires_directory = decoded.ends_with('/') || decoded.ends_with('\\');
    // Treat backslashes as Windows path separators to detect cross-platform traversal.
    Some(LocalReferencePath {
        path: PathBuf::from(decoded.replace('\\', "/")),
        requires_directory,
    })
}

fn is_file_uri(target: &str) -> bool {
    target
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}

fn is_windows_absolute_path(target: &str) -> bool {
    let bytes = target.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

fn has_uri_scheme(target: &str) -> bool {
    let first_segment = target.split(['/', '?', '#']).next().unwrap_or_default();
    let Some((scheme, _)) = first_segment.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-'))
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).unwrap_or_else(|_| value.to_string())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReferenceInspection {
    Exists,
    Missing,
    Unsafe,
}

fn inspect_local_reference(
    root: &Path,
    source_dir: &Path,
    target: &Path,
    requires_directory: bool,
) -> ReferenceInspection {
    if target.is_absolute() {
        return ReferenceInspection::Unsafe;
    }

    let Ok(source_relative) = source_dir.strip_prefix(root) else {
        return ReferenceInspection::Unsafe;
    };
    let mut lexical_depth = 0usize;
    for path in [source_relative, target] {
        for component in path.components() {
            match component {
                std::path::Component::Normal(_) => lexical_depth += 1,
                std::path::Component::ParentDir if lexical_depth > 0 => lexical_depth -= 1,
                std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_) => return ReferenceInspection::Unsafe,
                std::path::Component::CurDir => {}
            }
        }
    }
    let Ok(root_directory) = open_root_directory(root) else {
        return ReferenceInspection::Unsafe;
    };
    let mut directories = vec![root_directory];
    let mut components = Vec::new();
    for path in [source_relative, target] {
        for component in path.components() {
            match component {
                std::path::Component::Normal(name) => components.push(Some(PathBuf::from(name))),
                std::path::Component::ParentDir => components.push(None),
                std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                    return ReferenceInspection::Unsafe;
                }
                std::path::Component::CurDir => {}
            }
        }
    }

    for (index, component) in components.iter().enumerate() {
        let Some(component) = component else {
            if directories.len() == 1 {
                return ReferenceInspection::Unsafe;
            }
            directories.pop();
            continue;
        };
        let Some(directory) = directories.last() else {
            return ReferenceInspection::Unsafe;
        };
        let metadata = match directory.symlink_metadata(component.as_os_str()) {
            Ok(metadata) => metadata,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return ReferenceInspection::Missing;
            }
            Err(_) => return ReferenceInspection::Unsafe,
        };
        if metadata.file_type().is_symlink() {
            return ReferenceInspection::Unsafe;
        }
        if index + 1 < components.len() {
            if !metadata.is_dir() {
                return ReferenceInspection::Missing;
            }
            let child = match directory.open_dir_nofollow(component.as_os_str()) {
                Ok(directory) => directory,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    return ReferenceInspection::Missing;
                }
                Err(_) => return ReferenceInspection::Unsafe,
            };
            directories.push(child);
        } else {
            return if requires_directory && !metadata.is_dir() {
                ReferenceInspection::Missing
            } else {
                ReferenceInspection::Exists
            };
        }
    }
    ReferenceInspection::Exists
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn create_test_skill(dir: &Path, content: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("SKILL.md"), content).unwrap();
    }

    #[test]
    fn test_valid_skill() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("test-skill");
        create_test_skill(
            &skill,
            "---\nname: test-skill\nversion: 1.0.0\ndescription: A test skill.\ncompatibility: Linux and macOS.\nmetadata:\n  category: \"engineering: tools\"\n---\n\n# Test Skill\n\nThis is a test skill.",
        );

        let report = validate_skill(&skill).unwrap();
        assert!(!report.has_errors());
    }

    #[test]
    fn skill_names_require_lowercase_alphanumeric_unicode_characters() {
        assert!(!is_valid_skill_name("a\u{0345}-skill"));
        assert!(is_valid_skill_name("café-skill"));
    }

    #[test]
    fn oversized_root_manifest_is_not_reported_as_missing() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("oversized-skill");
        fs::create_dir_all(&skill).unwrap();
        let manifest = skill.join("SKILL.md");
        fs::write(&manifest, vec![b' '; 5 * 1024 * 1024 + 1]).unwrap();

        let report = validate_skill(&skill).unwrap();

        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "traversal-size")
        );
        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "bundle-integrity")
        );
    }

    #[test]
    fn test_missing_frontmatter() {
        let temp_dir = TempDir::new().unwrap();
        create_test_skill(
            temp_dir.path(),
            "# Test Skill\n\nThis is a test skill without frontmatter.",
        );

        let report = validate_skill(temp_dir.path()).unwrap();
        assert!(report.has_errors());

        let frontmatter_errors = report
            .findings
            .iter()
            .filter(|f| f.rule_id == "manifest-frontmatter")
            .collect::<Vec<_>>();
        assert!(!frontmatter_errors.is_empty());
    }

    #[test]
    fn test_missing_name_field() {
        let temp_dir = TempDir::new().unwrap();
        create_test_skill(
            temp_dir.path(),
            "---\ndescription: test\n---\n\n# Test Skill",
        );

        let report = validate_skill(temp_dir.path()).unwrap();
        assert!(report.has_errors());

        let required_errors = report
            .findings
            .iter()
            .filter(|f| f.rule_id == "required-fields")
            .collect::<Vec<_>>();
        assert!(!required_errors.is_empty());
    }

    #[test]
    fn test_path_traversal() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("test");
        create_test_skill(
            &skill,
            "---\nname: test\ndescription: Traversal test.\npath: ../escape\n---\n\n# Test",
        );

        let report = validate_skill(&skill).unwrap();
        assert!(report.has_errors());

        let escape_errors = report
            .findings
            .iter()
            .filter(|f| f.rule_id == "path-escape")
            .collect::<Vec<_>>();
        assert!(!escape_errors.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn bundle_integrity_does_not_read_skills_through_symlinks() {
        use std::os::unix::fs::symlink;

        let project = TempDir::new().unwrap();
        let root = project.path().join("root-skill");
        let first = root.join("child-a");
        let outside = project.path().join("outside");
        let second = outside.join("child-b");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        fs::write(
            root.join("SKILL.md"),
            "---\nname: root\ndescription: Root skill\n---\n",
        )
        .unwrap();
        fs::write(
            first.join("SKILL.md"),
            "---\nname: duplicate\ndescription: First child\n---\n",
        )
        .unwrap();
        fs::write(
            second.join("SKILL.md"),
            "---\nname: duplicate\ndescription: External child\n---\n",
        )
        .unwrap();
        symlink(&second, root.join("child-b")).unwrap();

        let report = validate_skill(&root).unwrap();

        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "duplicate-id")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "traversal-symlink")
        );
    }

    #[test]
    fn test_missing_skill_md() {
        let temp_dir = TempDir::new().unwrap();
        // Don't create SKILL.md

        let report = validate_skill(temp_dir.path()).unwrap();
        assert!(report.has_errors());

        let bundle_errors = report
            .findings
            .iter()
            .filter(|f| f.rule_id == "bundle-integrity")
            .collect::<Vec<_>>();
        assert!(!bundle_errors.is_empty());
    }

    #[test]
    fn malformed_yaml_frontmatter_is_an_error() {
        let temp_dir = TempDir::new().unwrap();
        create_test_skill(
            temp_dir.path(),
            "---\nname: [unterminated\ndescription: Invalid YAML\n---\n",
        );

        let report = validate_skill(temp_dir.path()).unwrap();

        assert!(report.findings.iter().any(|finding| {
            finding.rule_id == "manifest-frontmatter" && finding.severity == Severity::Error
        }));
    }

    #[test]
    fn required_fields_include_a_non_empty_description() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("test-skill");
        create_test_skill(&skill, "---\nname: test-skill\n---\nSkill body.\n");

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.iter().any(|finding| {
            finding.rule_id == "required-fields"
                && finding.message.contains("description")
                && finding.severity == Severity::Error
        }));
    }

    #[test]
    fn required_fields_validate_name_directory_and_optional_metadata_constraints() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("test-skill");
        let content = format!(
            "---\nname: different-name\ndescription: {}\ncompatibility: {}\nmetadata:\n  owner: 42\n---\n",
            "d".repeat(1025),
            "c".repeat(501)
        );
        create_test_skill(&skill, &content);

        let report = validate_skill(&skill).unwrap();
        let messages = report
            .findings
            .iter()
            .filter(|finding| finding.rule_id == "required-fields")
            .map(|finding| finding.message.as_str())
            .collect::<Vec<_>>();

        assert!(
            messages
                .iter()
                .any(|message| message.contains("parent directory"))
        );
        assert!(
            messages
                .iter()
                .any(|message| message.contains("description"))
        );
        assert!(
            messages
                .iter()
                .any(|message| message.contains("compatibility"))
        );
        assert!(messages.iter().any(|message| message.contains("metadata")));
    }

    #[test]
    fn fingerprints_do_not_depend_on_the_absolute_skill_root() {
        let first_root = TempDir::new().unwrap();
        let second_root = TempDir::new().unwrap();
        let mut fingerprints = Vec::new();

        for root in [first_root.path(), second_root.path()] {
            let skill = root.join("stable-skill");
            create_test_skill(&skill, "---\nname: stable-skill\n---\nSkill body.\n");
            let report = validate_skill(&skill).unwrap();
            let finding = report
                .findings
                .iter()
                .find(|finding| {
                    finding.rule_id == "required-fields" && finding.message.contains("description")
                })
                .expect("missing description finding");
            fingerprints.push(finding.fingerprint.clone());
        }

        assert_eq!(fingerprints[0], fingerprints[1]);
    }

    #[test]
    fn markdown_references_are_checked_and_report_the_destination_span() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("ref-skill");
        fs::create_dir_all(skill.join("docs")).unwrap();
        fs::write(skill.join("docs/guide.md"), "Guide\n").unwrap();
        let content = "---\nname: ref-skill\ndescription: Reference checks.\n---\nSee [guide](./docs/guide.md) and [missing](./docs/missing.md).\n";
        create_test_skill(&skill, content);

        let report = validate_skill(&skill).unwrap();
        let finding = report
            .findings
            .iter()
            .find(|finding| finding.rule_id == "relative-references")
            .expect("broken markdown link should be reported");
        let line = content.lines().nth(4).unwrap();
        let column = line.find("./docs/missing.md").unwrap() as u32 + 1;

        assert_eq!(finding.severity, Severity::Error);
        assert_eq!(finding.span.as_ref().map(|span| span.line), Some(5));
        assert_eq!(
            finding.span.as_ref().and_then(|span| span.column),
            Some(column)
        );
        assert_eq!(report.findings.len(), 1);
    }

    #[test]
    fn markdown_reference_with_trailing_separator_requires_a_directory() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("directory-reference");
        create_test_skill(
            &skill,
            "---\nname: directory-reference\ndescription: Directory references.\n---\n[guide](./guide.md/)\n",
        );
        fs::write(skill.join("guide.md"), "A regular file, not a directory.\n").unwrap();

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.iter().any(|finding| {
            finding.rule_id == "relative-references" && finding.severity == Severity::Error
        }));
    }

    #[test]
    fn frontmatter_reference_span_uses_the_matching_top_level_quoted_key() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("span-skill");
        let content = concat!(
            "---\n",
            "metadata:\n",
            "  path: ./nested-missing.md\n",
            "\"name\": span-skill\n",
            "\"description\": Span checks.\n",
            "\"path\": ./missing.md\n",
            "---\n"
        );
        create_test_skill(&skill, content);

        let report = validate_skill(&skill).unwrap();
        let finding = report
            .findings
            .iter()
            .find(|finding| finding.rule_id == "relative-references")
            .expect("broken top-level path should be reported");
        let column = content
            .lines()
            .nth(5)
            .unwrap()
            .find("./missing.md")
            .unwrap() as u32
            + 1;

        assert_eq!(report.findings.len(), 1);
        assert_eq!(finding.span.as_ref().map(|span| span.line), Some(6));
        assert_eq!(
            finding.span.as_ref().and_then(|span| span.column),
            Some(column)
        );
    }

    #[test]
    fn only_actual_markdown_links_are_checked_for_path_escape() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("safe-links");
        fs::create_dir_all(skill.join("docs")).unwrap();
        fs::write(skill.join("inside.md"), "Inside\n").unwrap();
        let content = concat!(
            "---\nname: safe-links\ndescription: Link checks.\n---\n",
            "The text ../outside.md is only an example.\n",
            "`[inline code](../outside.md)`\n",
            "```markdown\n[code block](../outside.md)\n```\n",
            "[inside](docs/../inside.md)\n",
            "[outside](../outside.md)\n",
            "    [indented code](../outside.md)\n"
        );
        create_test_skill(&skill, content);

        let report = validate_skill(&skill).unwrap();
        let escape_findings = report
            .findings
            .iter()
            .filter(|finding| finding.rule_id == "path-escape")
            .collect::<Vec<_>>();

        assert_eq!(escape_findings.len(), 1);
        assert_eq!(
            escape_findings[0].span.as_ref().map(|span| span.line),
            Some(11)
        );
        assert_eq!(escape_findings[0].severity, Severity::Error);
    }

    #[test]
    fn bundle_duplicate_detection_uses_only_skill_names() {
        let temp_dir = TempDir::new().unwrap();
        let bundle = temp_dir.path().join("bundle-root");
        create_test_skill(
            &bundle,
            "---\nname: bundle-root\ndescription: Bundle root.\n---\n",
        );
        let first = bundle.join("first");
        let second = bundle.join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        fs::write(
            first.join("SKILL.md"),
            "---\nname: first-skill\ndescription: Shared description.\nversion: 1.0.0\n---\n",
        )
        .unwrap();
        fs::write(
            second.join("SKILL.md"),
            "---\nname: second-skill\ndescription: Shared description.\nversion: 1.0.0\n---\n",
        )
        .unwrap();

        let report = validate_skill(&bundle).unwrap();

        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "duplicate-id")
        );
    }

    #[test]
    fn bundle_duplicate_detection_reports_repeated_skill_names() {
        let temp_dir = TempDir::new().unwrap();
        let bundle = temp_dir.path().join("bundle-root");
        create_test_skill(
            &bundle,
            "---\nname: bundle-root\ndescription: Bundle root.\n---\n",
        );
        for directory in ["first", "second"] {
            let skill = bundle.join(directory);
            fs::create_dir_all(&skill).unwrap();
            fs::write(
                skill.join("SKILL.md"),
                format!("---\nname: duplicated-skill\ndescription: {directory} skill.\n---\n"),
            )
            .unwrap();
        }

        let report = validate_skill(&bundle).unwrap();

        assert_eq!(
            report
                .findings
                .iter()
                .filter(|finding| finding.rule_id == "duplicate-id")
                .count(),
            1
        );
        let duplicate = report
            .findings
            .iter()
            .find(|finding| finding.rule_id == "duplicate-id")
            .unwrap();
        assert_eq!(
            Path::new(&duplicate.source_path)
                .strip_prefix(temp_dir.path())
                .unwrap(),
            Path::new("bundle-root/second/SKILL.md")
        );
        assert_eq!(duplicate.span.as_ref().map(|span| span.line), Some(2));
    }

    #[test]
    fn invalid_utf8_manifest_emits_one_encoding_finding() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("utf8-skill");
        fs::create_dir_all(&skill).unwrap();
        let mut content =
            b"---\nname: utf8-skill\ndescription: Valid metadata.\n---\nBody: ".to_vec();
        let invalid_offset = content.len();
        content.push(0xff);
        fs::write(skill.join("SKILL.md"), content).unwrap();

        let report = validate_skill(&skill).unwrap();

        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].rule_id, "manifest-encoding");
        assert_eq!(
            report.findings[0]
                .span
                .as_ref()
                .and_then(|span| span.byte_offset),
            Some(invalid_offset)
        );
    }

    #[test]
    fn directory_at_root_manifest_path_reports_bundle_error() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("directory-manifest");
        fs::create_dir_all(skill.join("SKILL.md")).unwrap();

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.iter().any(|finding| {
            finding.rule_id == "bundle-integrity" && finding.severity == Severity::Error
        }));
    }

    #[test]
    fn markdown_inline_links_require_an_immediate_parenthesis() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("whitespace-link");
        create_test_skill(
            &skill,
            "---\nname: whitespace-link\ndescription: Whitespace is not inline-link syntax.\n---\n[missing] (./not-present.md)\n",
        );

        let report = validate_skill(&skill).unwrap();

        assert!(!report.findings.iter().any(|finding| {
            matches!(
                finding.rule_id.as_str(),
                "relative-references" | "path-escape"
            )
        }));
    }

    #[test]
    fn markdown_destinations_decode_character_references_only_in_markdown() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("entity-links");
        fs::create_dir_all(skill.join("docs")).unwrap();
        fs::write(skill.join("docs/guide.md"), "Guide\n").unwrap();
        fs::write(skill.join("docs/yaml&sol;md"), "Literal YAML target\n").unwrap();
        create_test_skill(
            &skill,
            concat!(
                "---\nname: entity-links\ndescription: Character references.\n",
                "path: ./docs/yaml&sol;md\n---\n",
                "[inline](./docs/guide&#46;md)\n",
                "\n[guide]: ./docs/guide&#46;md\n"
            ),
        );

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn markdown_reference_byte_offsets_follow_original_utf8_bytes() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("utf8-offsets");
        let manifest = concat!(
            "---\nname: utf8-offsets\ndescription: Byte offsets.\n---\n",
            "Café.\n[missing](./missing.md)\n\nÉ.\n[guide]: ./missing-ref.md\n"
        );
        create_test_skill(&skill, manifest);

        let report = validate_skill(&skill).unwrap();

        for target in ["./missing.md", "./missing-ref.md"] {
            let expected_offset = manifest.find(target).unwrap();
            let finding = report
                .findings
                .iter()
                .find(|finding| {
                    finding.rule_id == "relative-references"
                        && finding.span.as_ref().and_then(|span| span.byte_offset)
                            == Some(expected_offset)
                })
                .unwrap_or_else(|| panic!("missing byte-aligned reference finding for {target}"));
            let offset = finding.span.as_ref().unwrap().byte_offset.unwrap();
            assert_eq!(
                &manifest.as_bytes()[offset..offset + target.len()],
                target.as_bytes()
            );
        }
    }

    #[test]
    fn markdown_diagnostics_omit_raw_link_targets_from_evidence() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("query-links");
        create_test_skill(
            &skill,
            concat!(
                "---\nname: query-links\ndescription: Query values must stay private.\n---\n",
                "[missing](./missing.md?token=SECRET_QUERY_VALUE)\n",
                "[outside](../outside.md?token=SECRET_QUERY_VALUE)\n"
            ),
        );

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.len() >= 2);
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.evidence.is_none())
        );
    }

    #[test]
    fn markdown_backslash_path_separators_detect_windows_style_traversal() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("backslash-links");
        create_test_skill(
            &skill,
            "---\nname: backslash-links\ndescription: Windows path separators.\n---\n[outside](..\\\\outside.md)\n",
        );

        let report = validate_skill(&skill).unwrap();

        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "path-escape")
        );
    }

    #[test]
    fn markdown_scanners_complete_in_linear_time_on_adversarial_inputs() {
        use std::time::{Duration, Instant};

        let unmatched_brackets = "[".repeat(200_000);
        let started = Instant::now();
        assert!(extract_markdown_links(&unmatched_brackets, &unmatched_brackets, 0).is_empty());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "unmatched bracket scan took {:?}",
            started.elapsed()
        );

        let unmatched_backticks = (1..=700)
            .map(|length| format!("{}x", "`".repeat(length)))
            .collect::<String>();
        let started = Instant::now();
        assert_eq!(
            markdown_code_mask(&unmatched_backticks).len(),
            unmatched_backticks.len()
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "backtick scan took {:?}",
            started.elapsed()
        );

        let repeated_labels = "[x]".repeat(20_000);
        let started = Instant::now();
        assert!(extract_markdown_links(&repeated_labels, &repeated_labels, 0).is_empty());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "reference-definition scan took {:?}",
            started.elapsed()
        );

        let long_backslash_run = "\\".repeat(30_000);
        let inline_link = format!("[link]({long_backslash_run})");
        let started = Instant::now();
        assert_eq!(
            extract_markdown_links(&inline_link, &inline_link, 0).len(),
            1
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "inline-link escape scan took {:?}",
            started.elapsed()
        );

        let reference_definition = format!("[guide]: <{long_backslash_run}>");
        let started = Instant::now();
        assert_eq!(
            extract_markdown_links(&reference_definition, &reference_definition, 0).len(),
            1
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "reference-definition escape scan took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn markdown_links_with_balanced_brackets_in_labels_are_preserved() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("balanced-label");
        create_test_skill(
            &skill,
            "---\nname: balanced-label\ndescription: Nested bracket labels.\n---\n[outer [inner]](./missing.md)\n",
        );

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.iter().any(|finding| {
            finding.rule_id == "relative-references"
                && finding.span.as_ref().is_some_and(|span| span.line == 5)
        }));
    }

    #[cfg(unix)]
    #[test]
    fn local_reference_through_symlink_cannot_escape_skill_root() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("symlink-skill");
        let outside = temp_dir.path().join("outside");
        fs::create_dir_all(&skill).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("guide.md"), "Outside content.\n").unwrap();
        symlink(outside.join("guide.md"), skill.join("guide.md")).unwrap();
        create_test_skill(
            &skill,
            "---\nname: symlink-skill\ndescription: References a symbolic link.\n---\n[guide](./guide.md)\n",
        );

        let report = validate_skill(&skill).unwrap();

        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "path-escape")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "traversal-symlink")
        );
    }

    #[cfg(unix)]
    #[test]
    fn skipped_root_manifest_symlink_keeps_traversal_error_without_missing_manifest_error() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("symlink-manifest");
        fs::create_dir_all(&skill).unwrap();
        fs::write(temp_dir.path().join("outside.md"), "Not followed.\n").unwrap();
        symlink(temp_dir.path().join("outside.md"), skill.join("SKILL.md")).unwrap();

        let report = validate_skill(&skill).unwrap();

        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "traversal-symlink")
        );
        assert!(!report.findings.iter().any(|finding| {
            finding.rule_id == "bundle-integrity" && finding.message.contains("missing SKILL.md")
        }));
    }

    #[test]
    fn metadata_requires_string_yaml_keys() {
        let temp_dir = TempDir::new().unwrap();
        let numeric_key = temp_dir.path().join("numeric-key");
        create_test_skill(
            &numeric_key,
            "---\nname: numeric-key\ndescription: Check metadata keys.\nmetadata: {42: owner}\n---\n",
        );

        let numeric_report = validate_skill(&numeric_key).unwrap();
        assert!(numeric_report.findings.iter().any(|finding| {
            finding.rule_id == "required-fields"
                && finding.message
                    == "SKILL.md 'metadata' must be a mapping of string keys to string values."
        }));

        let string_key = temp_dir.path().join("string-key");
        create_test_skill(
            &string_key,
            "---\nname: string-key\ndescription: Check metadata keys.\nmetadata: {\"42\": owner}\n---\n",
        );

        let string_report = validate_skill(&string_key).unwrap();
        assert!(
            !string_report
                .findings
                .iter()
                .any(|finding| finding.rule_id == "required-fields")
        );
    }

    #[test]
    fn missing_required_fields_have_distinct_fingerprints() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("missing-required-fields");
        create_test_skill(&skill, "---\nmetadata: {}\n---\n");

        let report = validate_skill(&skill).unwrap();
        let findings = report
            .findings
            .iter()
            .filter(|finding| finding.rule_id == "required-fields")
            .collect::<Vec<_>>();

        assert_eq!(findings.len(), 2);
        assert_ne!(findings[0].fingerprint, findings[1].fingerprint);
    }

    #[test]
    fn ordered_list_continuations_are_not_masked_as_indented_code() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("ordered-list-links");
        create_test_skill(
            &skill,
            "---\nname: ordered-list-links\ndescription: Check list continuation links.\n---\n1. Item\n    [missing](missing.md)\n       [continuation](continuation.md)\n\n       [code-only](code-only.md)\n",
        );

        let report = validate_skill(&skill).unwrap();
        let findings = report
            .findings
            .iter()
            .filter(|finding| finding.rule_id == "relative-references")
            .collect::<Vec<_>>();

        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].span.as_ref().map(|span| span.line), Some(6));
        assert_eq!(findings[1].span.as_ref().map(|span| span.line), Some(7));
    }

    #[test]
    fn indented_code_list_markers_are_not_extracted_as_links() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("indented-code-list-marker");
        create_test_skill(
            &skill,
            "---\nname: indented-code-list-marker\ndescription: Check indented code markers.\n---\n    - [example](missing.md)\n",
        );

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.iter().all(|finding| {
            finding.rule_id != "relative-references" && finding.rule_id != "path-escape"
        }));
    }

    #[test]
    fn subsequent_lines_in_indented_code_blocks_are_not_extracted_as_links() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("indented-code-block");
        create_test_skill(
            &skill,
            "---\nname: indented-code-block\ndescription: Check multiline indented code.\n---\n\n    first code line\n    [example](missing.md)\n",
        );

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn markdown_links_inside_html_comments_are_ignored() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("html-comments");
        let content = "---\nname: html-comments\ndescription: Check HTML comments.\n---\n<!-- [commented](missing.md) -->\n[visible](missing.md)\n";
        create_test_skill(&skill, content);

        let report = validate_skill(&skill).unwrap();
        let references = report
            .findings
            .iter()
            .filter(|finding| finding.rule_id == "relative-references")
            .collect::<Vec<_>>();

        assert_eq!(references.len(), 1);
        assert_eq!(references[0].span.as_ref().map(|span| span.line), Some(6));
    }

    #[test]
    fn markdown_links_after_escaped_html_comment_openers_are_checked() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("escaped-html-comment");
        let content = concat!(
            "---\nname: escaped-html-comment\ndescription: Check escaped openers.\n---\n",
            r"\<!-- [visible](missing.md) -->",
            "\n"
        );
        create_test_skill(&skill, content);

        let report = validate_skill(&skill).unwrap();
        let references = report
            .findings
            .iter()
            .filter(|finding| finding.rule_id == "relative-references")
            .collect::<Vec<_>>();

        assert_eq!(references.len(), 1);
        assert_eq!(references[0].span.as_ref().map(|span| span.line), Some(5));
    }

    #[test]
    fn large_backslash_runs_do_not_trigger_repeated_escape_scans() {
        let content = "\\".repeat(1024 * 1024);

        let mask = markdown_code_mask(&content);

        assert_eq!(mask.len(), content.len());
        assert!(mask.iter().all(|masked| !masked));
    }

    #[test]
    fn unmatched_markdown_brackets_do_not_create_references() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join("unmatched-brackets");
        let content = format!(
            "---\nname: unmatched-brackets\ndescription: Adversarial links.\n---\n{}",
            "[".repeat(8 * 1024)
        );
        create_test_skill(&skill, &content);

        let report = validate_skill(&skill).unwrap();

        assert!(report.findings.iter().all(|finding| !matches!(
            finding.rule_id.as_str(),
            "relative-references" | "path-escape"
        )));
    }

    #[test]
    fn matching_markdown_brackets_respects_escaping_and_nesting() {
        let content = r"\[escaped] [outer [inner]]";
        let bytes = content.as_bytes();
        let code_mask = vec![false; bytes.len()];
        let escaped = markdown_escaped_mask(bytes);
        let matches = matching_delimiters(bytes, &code_mask, &escaped, b'[', b']');
        let escaped_opening = content.find('[').unwrap();
        let outer_opening = content.find("[outer").unwrap();
        let inner_opening = content.find("[inner").unwrap();

        assert_eq!(matches[escaped_opening], None);
        assert_eq!(matches[outer_opening], content.rfind(']'));
        assert_eq!(matches[inner_opening], content.find("]]"));
    }
}
