//! Offline skill quality validation.
//!
//! This module provides structural and fixture-based checks for skills
//! without executing any code, contacting external services, or invoking
//! model APIs. All validation is completely offline and deterministic.

use crate::diagnostics::{
    BoundedTraversal, Diagnostic, DiagnosticReport, ScanErrorCode, Severity, Span, fingerprint,
    redact_evidence,
};
use serde_json::Value;
use std::collections::HashSet;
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

    let root_manifest = skill_path.join("SKILL.md");
    let mut manifest_was_scanned = false;
    let mut seen_names = HashSet::new();
    let mut duplicate_names = HashSet::new();

    // Traverse the skill directory with bounds
    let traversal = BoundedTraversal::new()
        .max_depth(10)
        .max_content_size(5 * 1024 * 1024) // 5MB
        .max_files(500);

    // Check each file
    let traversal_report = traversal.traverse_with_report(skill_path, |path, content| {
        if is_skill_manifest(path) {
            manifest_was_scanned |= path == root_manifest;
            match std::str::from_utf8(content) {
                Ok(content) => match parse_skill_frontmatter(content) {
                    Ok((frontmatter, fields)) => {
                        findings.extend(check_required_fields(
                            skill_path,
                            path,
                            content,
                            &frontmatter,
                            &fields,
                        ));
                        findings.extend(check_references(
                            skill_path,
                            path,
                            content,
                            &frontmatter,
                            &fields,
                        ));
                        if path != root_manifest
                            && path.parent().and_then(Path::parent) == Some(skill_path)
                            && let Some(name) = fields.get("name").and_then(Value::as_str)
                            && is_valid_skill_name(name)
                            && !seen_names.insert(name.to_string())
                            && duplicate_names.insert(name.to_string())
                        {
                            findings.push(diagnostic(
                                "duplicate-id",
                                Severity::Error,
                                path,
                                skill_path,
                                Some(frontmatter_field_span(content, &frontmatter, "name")),
                                "Bundle contains duplicate skill names.",
                                Some(name.to_string()),
                            ));
                        }
                    }
                    Err(error) => {
                        findings.push(frontmatter_diagnostic(skill_path, path, content, error))
                    }
                },
                Err(error) => {
                    let offset = error.valid_up_to();
                    let span = span_from_utf8_prefix(&content[..offset]);
                    findings.push(diagnostic(
                        "manifest-encoding",
                        Severity::Error,
                        path,
                        skill_path,
                        Some(span),
                        "SKILL.md must be valid UTF-8.",
                        None,
                    ));
                }
            }
        }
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

    if !manifest_was_scanned {
        let problem = match std::fs::symlink_metadata(&root_manifest) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Some("Skill directory is missing SKILL.md.")
            }
            Ok(metadata) if metadata.is_dir() => {
                Some("Skill directory contains a directory named SKILL.md; expected a file.")
            }
            _ => None, // Traversal already reports skipped links and file read failures.
        };
        if let Some(message) = problem {
            findings.push(diagnostic(
                "bundle-integrity",
                Severity::Error,
                skill_path,
                skill_path,
                None,
                message,
                None,
            ));
        }
    }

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

fn frontmatter_diagnostic(
    root: &Path,
    path: &Path,
    content: &str,
    error: FrontmatterError,
) -> Diagnostic {
    let (span, message) = match error {
        FrontmatterError::MissingOpening => (
            Span::line(1),
            "SKILL.md does not start with YAML frontmatter delimiter (---).",
        ),
        FrontmatterError::MissingClosing => (
            Span::line(content.lines().count().max(1) as u32),
            "SKILL.md frontmatter is missing its closing delimiter (---).",
        ),
        FrontmatterError::InvalidYaml => (Span::line(2), "SKILL.md frontmatter is not valid YAML."),
        FrontmatterError::NotMapping => (
            Span::line(2),
            "SKILL.md frontmatter must be a YAML mapping.",
        ),
    };

    diagnostic(
        "manifest-frontmatter",
        Severity::Error,
        path,
        root,
        Some(span),
        message,
        None,
    )
}

fn check_required_fields(
    root: &Path,
    path: &Path,
    content: &str,
    frontmatter: &Frontmatter<'_>,
    fields: &Value,
) -> Vec<Diagnostic> {
    let Some(fields) = fields.as_object() else {
        return vec![];
    };
    let mut findings = Vec::new();

    let parent = path.parent().unwrap_or(root);
    let absolute_parent;
    let directory = if parent.file_name().is_none() && parent.is_relative() {
        // Resolve the basename for dot-relative paths without changing the traversal path.
        absolute_parent = std::fs::canonicalize(parent).ok();
        absolute_parent.as_deref().unwrap_or(parent)
    } else {
        parent
    };
    let directory_name = directory.file_name().and_then(|name| name.to_str());
    match fields.get("name").and_then(Value::as_str) {
        Some(name) if is_valid_skill_name(name) && directory_name == Some(name) => {}
        Some(_) => findings.push(diagnostic(
            "required-fields",
            Severity::Error,
            path,
            root,
            Some(frontmatter_field_span(content, frontmatter, "name")),
            if fields
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(is_valid_skill_name)
            {
                "SKILL.md 'name' must match its parent directory name."
            } else {
                "SKILL.md 'name' must be 1-64 lowercase letters, numbers, or single hyphens."
            },
            None,
        )),
        None => findings.push(diagnostic(
            "required-fields",
            Severity::Error,
            path,
            root,
            Some(frontmatter_field_span(content, frontmatter, "name")),
            "SKILL.md frontmatter is missing required string field 'name'.",
            None,
        )),
    }

    match fields.get("description").and_then(Value::as_str) {
        Some(description)
            if !description.trim().is_empty() && description.chars().count() <= 1024 => {}
        Some(_) => findings.push(diagnostic(
            "required-fields",
            Severity::Error,
            path,
            root,
            Some(frontmatter_field_span(content, frontmatter, "description")),
            "SKILL.md 'description' must be a non-empty string of at most 1024 characters.",
            None,
        )),
        None => findings.push(diagnostic(
            "required-fields",
            Severity::Error,
            path,
            root,
            Some(frontmatter_field_span(content, frontmatter, "description")),
            "SKILL.md frontmatter is missing required string field 'description'.",
            None,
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
                "required-fields",
                Severity::Error,
                path,
                root,
                Some(frontmatter_field_span(content, frontmatter, field)),
                &format!("SKILL.md '{field}' must be a string."),
                None,
            ));
            continue;
        };
        if max_length.is_some_and(|max| value.trim().is_empty() || value.chars().count() > max) {
            findings.push(diagnostic(
                "required-fields",
                Severity::Error,
                path,
                root,
                Some(frontmatter_field_span(content, frontmatter, field)),
                &format!("SKILL.md '{field}' must contain 1-500 characters."),
                None,
            ));
        }
    }

    if let Some(metadata) = fields.get("metadata")
        && !metadata
            .as_object()
            .is_some_and(|metadata| metadata.values().all(Value::is_string))
    {
        findings.push(diagnostic(
            "required-fields",
            Severity::Error,
            path,
            root,
            Some(frontmatter_field_span(content, frontmatter, "metadata")),
            "SKILL.md 'metadata' must be a mapping of string keys to string values.",
            None,
        ));
    }

    findings
}

fn check_references(
    root: &Path,
    path: &Path,
    content: &str,
    frontmatter: &Frontmatter<'_>,
    fields: &Value,
) -> Vec<Diagnostic> {
    let source_dir = path.parent().unwrap_or(root);
    collect_references(content, frontmatter, fields)
        .into_iter()
        .filter_map(|reference| {
            let target_path = local_reference_path(&reference.target)?;
            let (rule, message) = if reference_escapes_root(root, source_dir, &target_path) {
                (
                    "path-escape",
                    "Local skill reference escapes the skill directory.",
                )
            } else if !source_dir.join(target_path).exists() {
                (
                    "relative-references",
                    "Local skill reference does not resolve to a file or directory.",
                )
            } else {
                return None;
            };
            Some(diagnostic(
                rule,
                Severity::Error,
                path,
                root,
                Some(reference.span),
                message,
                None,
            ))
        })
        .collect()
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

fn is_valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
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
    span_from_utf8_prefix(prefix.as_bytes())
}

fn span_from_utf8_prefix(prefix: &[u8]) -> Span {
    let line = prefix.iter().filter(|&&byte| byte == b'\n').count() as u32 + 1;
    let column = prefix
        .iter()
        .rev()
        .take_while(|&&byte| byte != b'\n')
        .filter(|&&byte| byte & 0xc0 != 0x80)
        .count() as u32
        + 1;
    Span {
        line,
        column: Some(column),
        byte_offset: Some(prefix.len()),
    }
}

fn extract_markdown_links(
    full_content: &str,
    body: &str,
    base_offset: usize,
) -> Vec<ReferenceTarget> {
    let mut references = Vec::new();
    let code_mask = markdown_code_mask(body);
    let bytes = body.as_bytes();
    let brackets = matching_brackets(bytes, &code_mask);
    let mut index = 0;

    while index < bytes.len() {
        let label_end = brackets[index];
        if label_end == 0 {
            index += 1;
            continue;
        }
        let after_label = label_end + 1;
        if bytes.get(after_label) == Some(&b'(')
            && let Some((target, target_offset, closing)) =
                inline_link_destination(body, after_label, &code_mask)
        {
            references.push(ReferenceTarget {
                target,
                span: span_at(full_content, base_offset + target_offset),
            });
            index = closing + 1;
            continue;
        }

        if let Some((target, target_offset)) =
            markdown_reference_definition(body, index, label_end, &code_mask)
        {
            references.push(ReferenceTarget {
                target,
                span: span_at(full_content, base_offset + target_offset),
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

fn is_indented_code(line: &str) -> bool {
    line.starts_with("    ") || line.starts_with('\t')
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

    for raw_line in content.split_inclusive('\n') {
        let line = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or_else(|| raw_line.strip_suffix('\n').unwrap_or(raw_line));
        let end = offset + raw_line.len();

        if let Some(active_fence) = fence {
            mask[offset..end].fill(true);
            if closes_fence(line, active_fence) {
                fence = None;
            }
        } else if let Some(opening_fence) = opens_fence(line) {
            mask[offset..end].fill(true);
            fence = Some(opening_fence);
        } else if is_indented_code(line) {
            mask[offset..end].fill(true);
        }

        offset = end;
    }

    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'`' || mask[index] || is_escaped(bytes, index) {
            index += 1;
            continue;
        }

        let mut opening_end = index;
        while bytes.get(opening_end) == Some(&b'`') && !mask[opening_end] {
            opening_end += 1;
        }
        let run_length = opening_end - index;
        let Some(closing_start) = matching_backtick_run(bytes, &mask, opening_end, run_length)
        else {
            index = opening_end;
            continue;
        };
        let closing_end = closing_start + run_length;
        mask[index..closing_end].fill(true);
        index = closing_end;
    }

    mask
}

fn matching_backtick_run(
    bytes: &[u8],
    code_mask: &[bool],
    start: usize,
    run_length: usize,
) -> Option<usize> {
    let mut index = start;
    while index < bytes.len() {
        if bytes[index] != b'`' || code_mask[index] || is_escaped(bytes, index) {
            index += 1;
            continue;
        }
        let mut end = index;
        while bytes.get(end) == Some(&b'`') && !code_mask[end] {
            end += 1;
        }
        if end - index == run_length {
            return Some(index);
        }
        index = end;
    }
    None
}

fn is_escaped(bytes: &[u8], index: usize) -> bool {
    let mut backslashes = 0;
    let mut cursor = index;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes % 2 == 1
}

fn matching_brackets(bytes: &[u8], code_mask: &[bool]) -> Vec<usize> {
    // A closing bracket's offset is always nonzero. Unmatched openings keep zero.
    let mut ends = vec![0; bytes.len()];
    let mut openings = Vec::new();
    for (index, &byte) in bytes.iter().enumerate() {
        if !matches!(byte, b'[' | b']') || code_mask[index] || is_escaped(bytes, index) {
            continue;
        }
        if byte == b'[' {
            openings.push(index);
        } else if let Some(opening) = openings.pop() {
            ends[opening] = index;
        }
    }
    ends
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
    code_mask: &[bool],
) -> Option<(String, usize, usize)> {
    let bytes = content.as_bytes();
    let mut index = skip_markdown_whitespace(bytes, opening + 1, None)?;
    if bytes.get(index) == Some(&b'<') {
        let start = index + 1;
        let end = find_unescaped_byte(bytes, code_mask, start, b'>')?;
        let closing = link_title_end(bytes, end + 1)?;
        return Some((unescape_markdown(&content[start..end]), start, closing));
    }

    let start = index;
    let mut nested_parentheses = 0;
    while index < bytes.len() {
        if code_mask[index] {
            return None;
        }
        if is_escaped(bytes, index) {
            index += 1;
            continue;
        }
        match bytes[index] {
            b'(' => nested_parentheses += 1,
            b')' if nested_parentheses == 0 => {
                return (index > start)
                    .then(|| (unescape_markdown(&content[start..index]), start, index));
            }
            b')' => nested_parentheses -= 1,
            byte if byte.is_ascii_whitespace() && nested_parentheses == 0 => {
                if index == start {
                    return None;
                }
                let closing = link_title_end(bytes, index)?;
                return Some((unescape_markdown(&content[start..index]), start, closing));
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn link_title_end(bytes: &[u8], mut index: usize) -> Option<usize> {
    index = skip_markdown_whitespace(bytes, index, None)?;
    match bytes.get(index)? {
        b')' => Some(index),
        b'"' | b'\'' => {
            let quote = bytes[index];
            index += 1;
            while index < bytes.len() {
                if bytes[index] == quote && !is_escaped(bytes, index) {
                    index = skip_markdown_whitespace(bytes, index + 1, None)?;
                    return (bytes.get(index) == Some(&b')')).then_some(index);
                }
                index += 1;
            }
            None
        }
        b'(' => {
            let mut depth = 1;
            index += 1;
            while index < bytes.len() {
                if is_escaped(bytes, index) {
                    index += 1;
                    continue;
                }
                match bytes[index] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            index = skip_markdown_whitespace(bytes, index + 1, None)?;
                            return (bytes.get(index) == Some(&b')')).then_some(index);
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
    mut index: usize,
    needle: u8,
) -> Option<usize> {
    while index < bytes.len() {
        if bytes[index] == needle && !code_mask[index] && !is_escaped(bytes, index) {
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
    code_mask: &[bool],
) -> Option<(String, usize)> {
    let bytes = content.as_bytes();
    let prefix = bytes[..opening]
        .iter()
        .rev()
        .take(4)
        .take_while(|&&byte| byte != b'\n');
    if !prefix
        .enumerate()
        .all(|(index, &byte)| index < 3 && byte == b' ')
    {
        return None;
    }

    let colon = skip_markdown_whitespace(bytes, label_end + 1, Some(1))?;
    if bytes.get(colon) != Some(&b':') {
        return None;
    }
    let start = skip_markdown_whitespace(bytes, colon + 1, None)?;
    let (destination_start, destination_end) = if bytes.get(start) == Some(&b'<') {
        let end = find_unescaped_byte(bytes, code_mask, start + 1, b'>')?;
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
        unescape_markdown(&content[destination_start..destination_end]),
        destination_start,
    ))
}

fn unescape_markdown(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        if character == '\\'
            && let Some((_, next)) = chars.next_if(|(_, next)| next.is_ascii_punctuation())
        {
            output.push(next);
        } else if character == '&'
            && let Some(length) = decode_markdown_entity(&value[index + 1..], &mut output)
        {
            let end = index + 1 + length;
            while chars.next_if(|(offset, _)| *offset < end).is_some() {}
        } else {
            output.push(character);
        }
    }
    output
}

fn decode_markdown_entity(after_ampersand: &str, output: &mut String) -> Option<usize> {
    // CommonMark's longest named entity has 31 characters before the semicolon.
    let end = after_ampersand
        .bytes()
        .take(32)
        .position(|byte| byte == b';')?;
    let entity = after_ampersand.get(..end)?;
    if let Some(number) = entity.strip_prefix('#') {
        let (digits, radix, max_digits) = if let Some(hex) = number.strip_prefix(['x', 'X']) {
            (hex, 16, 6)
        } else {
            (number, 10, 7)
        };
        if digits.is_empty() || digits.len() > max_digits || digits.starts_with('+') {
            return None;
        }
        let codepoint = u32::from_str_radix(digits, radix).ok()?;
        output.push(
            char::from_u32(codepoint)
                .filter(|&character| character != '\0')
                .unwrap_or(char::REPLACEMENT_CHARACTER),
        );
    } else {
        let index = html_escape::NAMED_ENTITIES
            .binary_search_by_key(&entity.as_bytes(), |&(name, _)| name)
            .ok()?;
        output.push_str(html_escape::NAMED_ENTITIES[index].1);
    }
    Some(end + 1)
}

fn local_reference_path(target: &str) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty() || target.starts_with('#') || target.starts_with("//") {
        return None;
    }
    if is_file_uri(target) || is_windows_absolute_path(target) {
        return Some(PathBuf::from("/"));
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
    Some(PathBuf::from(decoded.replace('\\', "/")))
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

fn reference_escapes_root(root: &Path, source_dir: &Path, target: &Path) -> bool {
    if target.is_absolute() {
        return true;
    }

    let source_relative = source_dir
        .strip_prefix(root)
        .unwrap_or_else(|_| Path::new(""));
    let mut depth = source_relative
        .components()
        .filter(|component| matches!(component, std::path::Component::Normal(_)))
        .count();
    for component in target.components() {
        match component {
            std::path::Component::ParentDir if depth == 0 => return true,
            std::path::Component::ParentDir => depth -= 1,
            std::path::Component::Normal(_) => depth += 1,
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return true,
            std::path::Component::CurDir => {}
        }
    }

    let candidate = source_dir.join(target);
    let Some(root_canonical) = root.canonicalize().ok() else {
        return false;
    };
    let mut existing = candidate.as_path();
    loop {
        if let Ok(canonical) = existing.canonicalize() {
            return !canonical.starts_with(&root_canonical);
        }
        let Some(parent) = existing.parent() else {
            return false;
        };
        if parent == existing {
            return false;
        }
        existing = parent;
    }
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
    fn root_manifest_directory_is_a_bundle_error() {
        let skill = TempDir::new().unwrap();
        fs::create_dir(skill.path().join("SKILL.md")).unwrap();

        let report = validate_skill(skill.path()).unwrap();

        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].rule_id, "bundle-integrity");
        assert!(report.has_errors());
    }

    #[cfg(unix)]
    #[test]
    fn root_manifest_symlink_retains_the_traversal_error() {
        let skill = TempDir::new().unwrap();
        std::os::unix::fs::symlink("missing-target", skill.path().join("SKILL.md")).unwrap();

        let report = validate_skill(skill.path()).unwrap();

        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].rule_id, "traversal-symlink");
    }

    #[test]
    fn invalid_utf8_reports_one_encoding_error_and_skips_dependent_rules() {
        let base = TempDir::new().unwrap();
        let skill = base.path().join("test-skill");
        let prefix = "---\nname: test-skill\n---\nCafé ";
        let mut bytes = prefix.as_bytes().to_vec();
        bytes.extend(b"\xff [invalid](../escape)");
        fs::create_dir(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), bytes).unwrap();

        let report = validate_skill(&skill).unwrap();

        assert_eq!(report.findings.len(), 1);
        let finding = &report.findings[0];
        assert_eq!(finding.rule_id, "manifest-encoding");
        let span = finding.span.as_ref().unwrap();
        assert_eq!(span.byte_offset, Some(prefix.len()));
        assert_eq!((span.line, span.column), (4, Some(6)));
    }

    #[test]
    fn markdown_references_keep_raw_byte_offsets_and_omit_queries() {
        let base = TempDir::new().unwrap();
        let skill = base.path().join("ref-skill");
        let unmatched = "[".repeat(32_768);
        let content = format!(
            concat!(
                "---\r\nname: ref-skill\r\ndescription: Café\r\n---\r\n{}\n",
                "[text] (../ignored)\n[text]\n(../also-ignored)\n",
                "Café [nested [label]](\n  ./missing.md?custom=hidden\n)\n",
                "[outside]: &period;&#46;&#x2f;outside.md?private=hidden\n",
            ),
            unmatched,
        );
        create_test_skill(&skill, &content);

        let report = validate_skill(&skill).unwrap();

        assert_eq!(report.findings.len(), 2);
        for (rule, raw_destination) in [
            ("relative-references", "./missing.md"),
            ("path-escape", "&period;"),
        ] {
            let finding = report.findings.iter().find(|f| f.rule_id == rule).unwrap();
            assert!(finding.evidence.is_none());
            assert_eq!(
                finding.span.as_ref().unwrap().byte_offset,
                content.find(raw_destination),
            );
        }
    }

    #[test]
    fn only_markdown_destinations_decode_entities_and_escapes() {
        let base = TempDir::new().unwrap();
        let skill = base.path().join("ref-skill");
        create_test_skill(
            &skill,
            concat!(
                "---\nname: ref-skill\ndescription: Entity checks.\npath: './yaml&amp;b.md'\n---\n",
                "[named](./a&amp;b.md)\n",
                "[escaped entity](./escaped\\&amp;b.md)\n",
                "[numeric]: ./numeric&#38;b.md\n",
            ),
        );
        for filename in [
            "a&b.md",
            "escaped&amp;b.md",
            "numeric&b.md",
            "yaml&amp;b.md",
        ] {
            fs::write(skill.join(filename), "").unwrap();
        }

        assert!(validate_skill(&skill).unwrap().findings.is_empty());
        assert_eq!(unescape_markdown(r"a\b\(c\)"), r"a\b(c)");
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
}
