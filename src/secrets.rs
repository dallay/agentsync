//! Secret reference resolution and redaction.
//!
//! Implements the secret-reference syntax (`${ENV_NAME}`), redaction rules,
//! and provider integration interface as specified in ADR-002.
//! This module provides a unified API for secret handling across all output channels.

mod mcp;
pub use mcp::McpSecretMode;
pub(crate) use mcp::{contains_secret_reference, is_op_reference};

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

use crate::config::McpServerConfig;

static SENSITIVE_KEYS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(token|secret|password|passwd|credential|api[_-]?key|apikey|authorization|auth|cookie|signature)")
        .expect("sensitive keys regex must compile")
});

/// Classification of a string value for secret handling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretClassification {
    /// Value is an environment variable reference like `${ENV_NAME}`.
    EnvironmentReference,
    /// Value is a plaintext literal in a sensitive context.
    OpaqueSensitiveLiteral,
    /// Value is a plaintext literal in a non-sensitive context.
    SafeLiteral,
}

/// Result of explicitly resolving a secret reference at a runtime boundary.
pub struct SecretResolution {
    resolved: bool,
    value: Option<ResolvedSecret>,
    classification: SecretClassification,
}

impl std::fmt::Debug for SecretResolution {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SecretResolution")
            .field("resolved", &self.resolved)
            .field("classification", &self.classification)
            .finish_non_exhaustive()
    }
}

impl SecretResolution {
    pub fn is_resolved(&self) -> bool {
        self.resolved
    }

    pub fn classification(&self) -> &SecretClassification {
        &self.classification
    }

    /// Consume the resolution to transfer its value to an explicit runtime consumer.
    pub fn into_value(self) -> Option<ResolvedSecret> {
        self.value
    }
}

/// A resolved value that can only be accessed explicitly and is never serializable.
pub struct ResolvedSecret(String);

impl ResolvedSecret {
    /// Expose the secret to the runtime operation that explicitly requested resolution.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ResolvedSecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ResolvedSecret(<redacted>)")
    }
}

/// Configuration for secret handling.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretConfig {
    /// Whether to allow environment variable resolution.
    pub allow_env_resolution: bool,
    /// Custom sensitive key patterns to add.
    pub additional_sensitive_patterns: Vec<String>,
}

impl Default for SecretConfig {
    fn default() -> Self {
        Self {
            allow_env_resolution: true,
            additional_sensitive_patterns: Vec::new(),
        }
    }
}

/// Check if a key name is sensitive based on known patterns.
pub fn is_sensitive_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase().replace(['-', '.'], "_");
    normalized == "sig" || normalized == "key" || SENSITIVE_KEYS_RE.is_match(&normalized)
}

fn is_sensitive_argument_key(key: &str) -> bool {
    is_sensitive_key(key) || matches!(key.to_ascii_lowercase().as_str(), "k" | "p" | "t")
}

pub(crate) fn is_sensitive_url_query_key(key: &str) -> bool {
    let decoded_key = url::form_urlencoded::parse(key.as_bytes())
        .next()
        .map(|(key, _)| key.into_owned())
        .unwrap_or_else(|| key.to_string());
    is_sensitive_key(&decoded_key)
}

/// Check if a value is an environment variable reference.
pub fn is_environment_reference(value: &str) -> bool {
    let value = value.trim();
    let valid_name = |name: &str| {
        !name.is_empty()
            && name.chars().enumerate().all(|(index, character)| {
                (index == 0 && (character.is_ascii_alphabetic() || character == '_'))
                    || (index > 0 && (character.is_ascii_alphanumeric() || character == '_'))
            })
    };

    if let Some(name) = value.strip_prefix("${").and_then(|v| v.strip_suffix('}')) {
        return valid_name(name);
    }
    value.strip_prefix('$').is_some_and(valid_name)
}

/// Return whether a URL contains a literal value in a credential-bearing component.
pub(crate) fn has_opaque_sensitive_url_value(value: &str) -> bool {
    let rest = if let Some((_, rest)) = value.split_once("://") {
        rest
    } else {
        value.strip_prefix("//").unwrap_or(value)
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if let Some((userinfo, _)) = authority.rsplit_once('@')
        && userinfo
            .split(':')
            .any(|component| !component.is_empty() && !is_environment_reference(component))
    {
        return true;
    }

    let Some((_, query)) = rest.split_once('?') else {
        return false;
    };
    query.split(['&', ';']).any(|parameter| {
        let (key, value) = parameter.split_once('=').unwrap_or((parameter, ""));
        if !is_sensitive_url_query_key(key) || value.is_empty() {
            return false;
        }
        let decoded_value = url::form_urlencoded::parse(format!("value={value}").as_bytes())
            .next()
            .map(|(_, value)| value.into_owned())
            .unwrap_or_else(|| value.to_string());
        !is_environment_reference(&decoded_value)
    })
}

/// Return whether command arguments include an opaque value in a sensitive context.
pub(crate) fn has_opaque_sensitive_argument(args: &[String]) -> bool {
    let mut sensitive_value_next = false;
    for arg in args {
        if sensitive_value_next {
            sensitive_value_next = false;
            if !arg.trim().is_empty() && !is_header_environment_reference(arg) {
                return true;
            }
            continue;
        }
        if is_complete_sensitive_single_dash_flag(arg) {
            sensitive_value_next = true;
            continue;
        }
        if let Some((_, value)) = attached_sensitive_short_value(arg) {
            if !is_header_environment_reference(value) {
                return true;
            }
            continue;
        }
        if arg.starts_with('-') {
            let flag = arg.trim_start_matches('-');
            if let Some((key, _, value)) = split_argument_operand(flag) {
                if is_sensitive_argument_key(key) {
                    if value.trim().is_empty() {
                        continue;
                    }
                    if !is_header_environment_reference(value) {
                        return true;
                    }
                    continue;
                }
                if is_url_argument(value) && has_opaque_sensitive_url_value(value) {
                    return true;
                }
                continue;
            }
            sensitive_value_next = is_sensitive_argument_key(flag);
            continue;
        }
        if is_url_argument(arg) {
            if has_opaque_sensitive_url_value(arg) {
                return true;
            }
        } else if has_opaque_inline_secret(arg) {
            return true;
        }
    }
    false
}

/// Check whether a string contains a valid reference, excluding escaped `${...}` literals.
pub fn contains_environment_reference(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'$' {
            index += 1;
            continue;
        }

        let remaining = &value[index..];
        if let Some(escaped) = remaining.strip_prefix("$$${") {
            index += escaped.find('}').map_or(3, |end| end + 5);
            continue;
        }
        if remaining.starts_with("${") {
            if let Some(end) = remaining.find('}')
                && is_environment_reference(&remaining[..=end])
            {
                return true;
            }
            index += 2;
            continue;
        }

        let name_start = index + 1;
        let Some(first) = bytes.get(name_start) else {
            break;
        };
        if !(first.is_ascii_alphabetic() || *first == b'_') {
            index += 1;
            continue;
        }
        let mut end = name_start + 1;
        while bytes
            .get(end)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            end += 1;
        }
        if is_environment_reference(&value[index..end]) {
            return true;
        }
        index = end;
    }
    false
}

/// Check if a header value is an environment reference (including "Bearer ${TOKEN}" format).
pub fn is_header_environment_reference(value: &str) -> bool {
    let value = value.trim();
    is_environment_reference(value)
        || value
            .strip_prefix("Bearer ")
            .is_some_and(is_environment_reference)
}

/// Classify a value based on its content and the sensitivity of its key.
pub fn classify_value(key: &str, value: &str) -> SecretClassification {
    if is_environment_reference(value) {
        SecretClassification::EnvironmentReference
    } else if is_sensitive_key(key) {
        SecretClassification::OpaqueSensitiveLiteral
    } else {
        SecretClassification::SafeLiteral
    }
}

/// Redact a value based on its classification.
pub fn redact_value(key: &str, value: &str) -> String {
    match classify_value(key, value) {
        SecretClassification::EnvironmentReference => value.to_string(),
        SecretClassification::OpaqueSensitiveLiteral => "<redacted>".to_string(),
        SecretClassification::SafeLiteral => value.to_string(),
    }
}

/// Redact sensitive values in a BTreeMap, preserving environment references.
pub fn redact_map_values(values: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    values
        .iter()
        .map(|(key, value)| (key.clone(), redact_value(key, value)))
        .collect()
}

/// Classify values in a BTreeMap without retaining the original keys or values.
pub fn classify_map_values(values: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    values
        .iter()
        .enumerate()
        .map(|(index, (key, value))| {
            (
                format!("entry_{}", index + 1),
                match classify_value(key, value) {
                    SecretClassification::EnvironmentReference => "environment-reference".into(),
                    SecretClassification::OpaqueSensitiveLiteral => "redacted-literal".into(),
                    SecretClassification::SafeLiteral => "literal-redacted".into(),
                },
            )
        })
        .collect()
}

/// Redact sensitive arguments in a command line.
pub fn redact_args(args: &[String]) -> Vec<String> {
    let mut redact_next = false;
    args.iter()
        .map(|arg| {
            if redact_next || arg.contains("op://") {
                redact_next = false;
                return "<redacted>".into();
            }
            if is_complete_sensitive_single_dash_flag(arg) {
                redact_next = true;
                return arg.clone();
            }
            if let Some((option, _)) = attached_sensitive_short_value(arg) {
                return format!("-{option}<redacted>");
            }
            let flag = arg.trim_start_matches('-');
            if flag.starts_with("--") || arg.starts_with('-') {
                let operand = split_argument_operand(flag);
                if let Some((key, separator, value)) = operand {
                    if is_sensitive_argument_key(key) && !value.is_empty() {
                        let prefix = &arg[..arg.len() - flag.len()];
                        return format!("{prefix}{key}{separator}<redacted>");
                    }
                    if is_url_argument(value) {
                        let prefix = &arg[..arg.len() - flag.len()];
                        return format!("{prefix}{key}{separator}{}", redact_url(value));
                    }
                    if contains_environment_reference(value) {
                        let prefix = &arg[..arg.len() - flag.len()];
                        return format!("{prefix}{key}{separator}<environment-reference-redacted>");
                    }
                }
                if contains_environment_reference(arg) {
                    return "<environment-reference-redacted>".into();
                }
                redact_next = operand.is_none() && is_sensitive_argument_key(flag);
                return arg.clone();
            }
            redact_next = false;
            let value = if is_url_argument(arg) {
                redact_url(arg)
            } else {
                arg.clone()
            };
            if contains_environment_reference(&value) {
                "<environment-reference-redacted>".into()
            } else {
                redact_inline_secret(&value)
            }
        })
        .collect()
}

fn is_url_argument(value: &str) -> bool {
    value.contains("://") || value.starts_with("//")
}

fn split_argument_operand(value: &str) -> Option<(&str, char, &str)> {
    let equals = value.find('=');
    let colon = value.find(':');
    let (offset, separator) = match (equals, colon) {
        (Some(equals), Some(colon)) if colon < equals => (colon, ':'),
        (Some(equals), _) => (equals, '='),
        (None, Some(colon)) => (colon, ':'),
        (None, None) => return None,
    };
    Some((&value[..offset], separator, &value[offset + 1..]))
}

fn attached_sensitive_short_value(arg: &str) -> Option<(&str, &str)> {
    let short_option = arg.strip_prefix('-')?;
    if short_option.starts_with('-') {
        return None;
    }

    let option_length = short_option.chars().next()?.len_utf8();
    let (option, value) = short_option.split_at(option_length);
    (!value.is_empty() && !value.starts_with(['=', ':']) && is_sensitive_argument_key(option))
        .then_some((option, value))
}

fn is_complete_sensitive_single_dash_flag(arg: &str) -> bool {
    let Some(key) = arg.strip_prefix('-') else {
        return false;
    };
    if key.starts_with('-') {
        return false;
    }

    let normalized = key.to_ascii_lowercase().replace(['-', '.'], "_");
    matches!(normalized.as_str(), "k" | "p" | "t" | "sig")
        || SENSITIVE_KEYS_RE
            .find(&normalized)
            .is_some_and(|matched| matched.start() == 0 && matched.end() == normalized.len())
}

/// Redact sensitive arguments while retaining unresolved references for lock hashing.
pub(crate) fn redact_args_for_hash(args: &[String]) -> Vec<String> {
    let mut redact_next = false;
    args.iter()
        .map(|arg| {
            if redact_next {
                redact_next = false;
                return if is_header_environment_reference(arg) {
                    arg.clone()
                } else {
                    "<redacted>".into()
                };
            }

            if is_complete_sensitive_single_dash_flag(arg) {
                redact_next = true;
                return arg.clone();
            }
            if let Some((option, value)) = attached_sensitive_short_value(arg) {
                let value = if is_header_environment_reference(value) {
                    value
                } else {
                    "<redacted>"
                };
                return format!("-{option}{value}");
            }

            if arg.starts_with('-') {
                let flag = arg.trim_start_matches('-');
                let (key, separator, value) = split_argument_operand(flag)
                    .map(|(key, separator, value)| (key, Some(separator), value))
                    .unwrap_or((flag, None, ""));
                if is_sensitive_argument_key(key) {
                    let Some(separator) = separator else {
                        redact_next = true;
                        return arg.clone();
                    };
                    let value = if is_header_environment_reference(value) {
                        value
                    } else {
                        "<redacted>"
                    };
                    let prefix = &arg[..arg.len() - flag.len()];
                    return format!("{prefix}{key}{separator}{value}");
                }
                if is_url_argument(value)
                    && let Some(separator) = separator
                {
                    let prefix = &arg[..arg.len() - flag.len()];
                    return format!("{prefix}{key}{separator}{}", redact_url(value));
                }
            }

            if is_environment_reference(arg) {
                return arg.clone();
            }
            if is_url_argument(arg) {
                return redact_url(arg);
            }
            if let Some((key, value)) = arg.split_once('=')
                && is_sensitive_key(key)
            {
                let value = if is_header_environment_reference(value) {
                    value
                } else {
                    "<redacted>"
                };
                return format!("{key}={value}");
            }
            if let Some((key, value)) = arg.split_once(':')
                && is_sensitive_key(key)
            {
                let value = if is_header_environment_reference(value.trim()) {
                    value
                } else {
                    "<redacted>"
                };
                return format!("{key}:{value}");
            }
            arg.clone()
        })
        .collect()
}

/// Redact an inline secret in key=value or key: value format.
fn redact_inline_secret(value: &str) -> String {
    if let Some((key, _)) = value.split_once('=')
        && is_sensitive_key(key.trim().trim_start_matches('-'))
    {
        return format!("{key}=<redacted>");
    }
    if let Some((key, _)) = value.split_once(':')
        && is_sensitive_key(key.trim().trim_start_matches('-'))
    {
        return format!("{key}: <redacted>");
    }
    value.to_string()
}

fn has_opaque_inline_secret(value: &str) -> bool {
    let Some((key, _, value)) = split_argument_operand(value) else {
        return false;
    };
    let value = value.trim();
    is_sensitive_key(key.trim().trim_start_matches('-'))
        && !value.is_empty()
        && !is_header_environment_reference(value)
}

/// Redact sensitive information in a URL (credentials, sensitive query params, and fragments).
pub fn redact_url(value: &str) -> String {
    let (scheme, rest) = value.split_once("://").unwrap_or(("", value));
    let (authority_prefix, rest) = if scheme.is_empty() {
        match rest.strip_prefix("//") {
            Some(rest) => ("//", rest),
            None => ("", rest),
        }
    } else {
        ("", rest)
    };
    let (rest, has_fragment) = match rest.split_once('#') {
        Some((url, _)) => (url, true),
        None => (rest, false),
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path_query) = rest.split_at(authority_end);
    let (path, query) = match path_query.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path_query, None),
    };
    let safe_path = if path.is_empty() {
        String::new()
    } else {
        "/<redacted>".to_string()
    };

    let safe_authority = if contains_environment_reference(authority) {
        "<redacted>".to_string()
    } else if let Some((_, host)) = authority.rsplit_once('@') {
        format!("<redacted>@{host}")
    } else {
        authority.to_string()
    };
    let base_value = if scheme.is_empty() {
        format!("{authority_prefix}{safe_authority}{safe_path}")
    } else {
        format!("{scheme}://{safe_authority}{safe_path}")
    };
    let redacted = if let Some(query) = query {
        let redacted_query = if query.contains(';') {
            "<redacted>".to_string()
        } else {
            query
                .split('&')
                .map(|parameter| {
                    let (key, val) = parameter.split_once('=').unwrap_or((parameter, ""));
                    if is_sensitive_url_query_key(key) {
                        format!("{key}=<redacted>")
                    } else if contains_environment_reference(val) {
                        format!("{key}=<environment-reference-redacted>")
                    } else {
                        parameter.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("&")
        };
        format!("{base_value}?{redacted_query}")
    } else {
        base_value
    };
    if has_fragment {
        format!("{redacted}#<redacted>")
    } else {
        redacted
    }
}

/// Preserve URL identity and references for configuration hashing without hashing opaque values.
pub(crate) fn redact_url_for_hash(value: &str) -> String {
    let (scheme, rest) = value.split_once("://").unwrap_or(("", value));
    let (authority_prefix, rest) = if scheme.is_empty() {
        match rest.strip_prefix("//") {
            Some(rest) => ("//", rest),
            None => ("", rest),
        }
    } else {
        ("", rest)
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path_query) = rest.split_at(authority_end);
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let safe_authority = authority;
    let base_value = if scheme.is_empty() {
        format!("{authority_prefix}{safe_authority}")
    } else {
        format!("{scheme}://{safe_authority}")
    };

    let Some((_, query)) = path_query.split_once('?') else {
        return base_value;
    };
    let redacted_query = query
        .split_inclusive(['&', ';'])
        .map(|part| {
            let (parameter, separator) = match part.as_bytes().last() {
                Some(b'&' | b';') => part.split_at(part.len() - 1),
                _ => (part, ""),
            };
            let (key, value) = parameter.split_once('=').unwrap_or((parameter, ""));
            let decoded_value = url::form_urlencoded::parse(format!("value={value}").as_bytes())
                .next()
                .map(|(_, value)| value.into_owned())
                .unwrap_or_else(|| value.to_string());
            let redacted_parameter = if is_environment_reference(&decoded_value) {
                parameter.to_string()
            } else if is_sensitive_url_query_key(key) && !value.is_empty() {
                format!("{key}=<redacted>")
            } else {
                parameter.to_string()
            };
            format!("{redacted_parameter}{separator}")
        })
        .collect::<Vec<_>>()
        .join("");
    if redacted_query.is_empty() {
        base_value
    } else {
        format!("{base_value}?{redacted_query}")
    }
}

/// Explicitly resolve a secret reference for a runtime operation.
///
/// Read-only configuration, inspection, validation, audit, import, and lock flows must not call
/// this function.
pub fn resolve_secret_reference(reference: &str, config: &SecretConfig) -> SecretResolution {
    if !is_environment_reference(reference) {
        return SecretResolution {
            resolved: false,
            value: None,
            classification: SecretClassification::OpaqueSensitiveLiteral,
        };
    }

    let env_name = reference
        .strip_prefix("${")
        .and_then(|v| v.strip_suffix('}'))
        .or_else(|| reference.strip_prefix('$'))
        .unwrap_or(reference);

    if config.allow_env_resolution
        && let Ok(value) = std::env::var(env_name)
    {
        return SecretResolution {
            resolved: true,
            value: Some(ResolvedSecret(value)),
            classification: SecretClassification::EnvironmentReference,
        };
    }

    SecretResolution {
        resolved: false,
        value: None,
        classification: SecretClassification::EnvironmentReference,
    }
}

/// Detect plaintext secrets in sensitive contexts and return warnings.
pub fn detect_plaintext_secrets(
    env: &BTreeMap<String, String>,
    headers: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut warnings = Vec::new();

    for (key, value) in env {
        if is_sensitive_key(key) && !is_environment_reference(value) {
            warnings.push(
                "Environment configuration contains a plaintext sensitive value; replace it with an environment reference."
                    .to_string(),
            );
        }
    }

    for (key, value) in headers {
        if is_sensitive_key(key) && !is_header_environment_reference(value) {
            warnings.push(
                "Header configuration contains a plaintext sensitive value; replace it with an environment reference."
                    .to_string(),
            );
        }
    }

    warnings
}

/// Escape a literal `${` sequence to prevent it from being interpreted as a reference.
pub fn escape_literal_dollar_brace(input: &str) -> String {
    input.replace("${", "$$${")
}

/// Unescape a `$$` escape prefix back to a literal `${`.
pub fn unescape_literal_dollar_brace(input: &str) -> String {
    input.replace("$$${", "${")
}

pub(crate) fn unescape_mcp_server_escapes(server: &mut McpServerConfig) {
    let unescape = |value: &mut String| *value = unescape_literal_dollar_brace(value);
    if let Some(command) = &mut server.command {
        unescape(command);
    }
    for argument in &mut server.args {
        unescape(argument);
    }
    for value in server.env.values_mut().chain(server.headers.values_mut()) {
        unescape(value);
    }
    if let Some(url) = &mut server.url {
        unescape(url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_sensitive_key_detects_common_patterns() {
        assert!(is_sensitive_key("token"));
        assert!(is_sensitive_key("api_key"));
        assert!(is_sensitive_key("API-KEY"));
        assert!(is_sensitive_key("authorization"));
        assert!(is_sensitive_key("Authorization"));
        assert!(is_sensitive_key("x-api-key"));
        assert!(is_sensitive_key("secret_token"));
        assert!(is_sensitive_key("sig"));
        assert!(is_sensitive_key("SIG"));
        assert!(is_sensitive_key("X-Amz-Signature"));
        assert!(is_sensitive_key("x-goog-signature"));
        assert!(!is_sensitive_key("signal"));
        assert!(!is_sensitive_key("username"));
        assert!(!is_sensitive_key("host"));
    }

    #[test]
    fn test_is_environment_reference_valid_formats() {
        assert!(is_environment_reference("${TOKEN}"));
        assert!(is_environment_reference("$TOKEN"));
        assert!(is_environment_reference("${API_KEY}"));
        assert!(is_environment_reference("${_PRIVATE}"));
        assert!(!is_environment_reference("${INVALID-NAME}"));
        assert!(!is_environment_reference("${123INVALID}"));
        assert!(!is_environment_reference("plaintext_value"));
        assert!(!is_environment_reference("$$${LITERAL}"));
        assert!(contains_environment_reference("https://${API_HOST}/path"));
        assert!(!contains_environment_reference("https://host/$$${LITERAL}"));
    }

    #[test]
    fn test_classify_value_environment_reference() {
        let classification = classify_value("api_key", "${API_KEY}");
        assert_eq!(classification, SecretClassification::EnvironmentReference);
    }

    #[test]
    fn test_classify_value_opaque_sensitive() {
        let classification = classify_value("api_key", "sk-abc123");
        assert_eq!(classification, SecretClassification::OpaqueSensitiveLiteral);
    }

    #[test]
    fn test_classify_value_safe_literal() {
        let classification = classify_value("host", "localhost");
        assert_eq!(classification, SecretClassification::SafeLiteral);
    }

    #[test]
    fn test_redact_value_preserves_env_refs() {
        let redacted = redact_value("api_key", "${API_KEY}");
        assert_eq!(redacted, "${API_KEY}");
    }

    #[test]
    fn test_redact_value_redacts_sensitive_literals() {
        let redacted = redact_value("api_key", "sk-abc123");
        assert_eq!(redacted, "<redacted>");
    }

    #[test]
    fn test_redact_value_preserves_safe_literals() {
        let redacted = redact_value("host", "localhost");
        assert_eq!(redacted, "localhost");
    }

    #[test]
    fn test_redact_args_sensitive_flags() {
        let args = vec![
            "--api-key".to_string(),
            "sk-abc123".to_string(),
            "--host".to_string(),
            "localhost".to_string(),
            "-p".to_string(),
            "password-canary".to_string(),
        ];
        let redacted = redact_args(&args);
        assert_eq!(redacted[0], "--api-key");
        assert_eq!(redacted[1], "<redacted>");
        assert_eq!(redacted[2], "--host");
        assert_eq!(redacted[3], "localhost");
        assert_eq!(redacted[4], "-p");
        assert_eq!(redacted[5], "<redacted>");
    }

    #[test]
    fn test_redact_args_inline_sensitive() {
        let args = vec!["--token=sk-abc123".to_string()];
        let redacted = redact_args(&args);
        assert_eq!(redacted[0], "--token=<redacted>");
    }

    #[test]
    fn test_redact_args_redacts_embedded_environment_references() {
        let args = vec![
            "--mode=read-${EMBEDDED_FLAG_REFERENCE_CANARY}".to_string(),
            "--mode-${EMBEDDED_STANDALONE_FLAG_REFERENCE_CANARY}".to_string(),
            "prefix-${EMBEDDED_POSITIONAL_REFERENCE_CANARY}-suffix".to_string(),
            "--endpoint=https://example.invalid/mcp?mode=read-${EMBEDDED_URL_REFERENCE_CANARY}"
                .to_string(),
        ];
        let redacted = redact_args(&args);

        for canary in [
            "EMBEDDED_FLAG_REFERENCE_CANARY",
            "EMBEDDED_STANDALONE_FLAG_REFERENCE_CANARY",
            "EMBEDDED_POSITIONAL_REFERENCE_CANARY",
            "EMBEDDED_URL_REFERENCE_CANARY",
        ] {
            assert!(!redacted.join(" ").contains(canary));
        }
    }

    #[test]
    fn test_redact_args_attached_sensitive_short_value() {
        let args = vec!["-pSHORT_OPTION_SECRET_CANARY".to_string()];
        let redacted = redact_args(&args);

        assert_eq!(redacted[0], "-p<redacted>");
        assert!(!redacted[0].contains("SHORT_OPTION_SECRET_CANARY"));
    }

    #[test]
    fn test_redact_complete_single_dash_sensitive_flag() {
        let literal_args = vec![
            "-token".to_string(),
            "SINGLE_DASH_TOKEN_SECRET_CANARY".to_string(),
        ];
        assert_eq!(
            redact_args(&literal_args),
            ["-token", "<redacted>"].map(str::to_string)
        );
        assert_eq!(
            redact_args_for_hash(&literal_args),
            ["-token", "<redacted>"].map(str::to_string)
        );
        assert!(has_opaque_sensitive_argument(&literal_args));

        let reference_args = vec!["-token".to_string(), "${TOKEN_REFERENCE}".to_string()];
        assert_eq!(
            redact_args(&reference_args),
            ["-token", "<redacted>"].map(str::to_string)
        );
        assert_eq!(
            redact_args_for_hash(&reference_args),
            ["-token", "${TOKEN_REFERENCE}"].map(str::to_string)
        );
        assert!(!has_opaque_sensitive_argument(&reference_args));
    }

    #[test]
    fn test_inline_environment_references_are_not_opaque_sensitive_arguments() {
        for argument in [
            "API_TOKEN=${TOKEN_REFERENCE}",
            "API_TOKEN: ${TOKEN_REFERENCE}",
        ] {
            assert!(
                !has_opaque_sensitive_argument(&[argument.to_string()]),
                "environment reference was classified as opaque: {argument}"
            );
        }

        for argument in ["API_TOKEN=literal-canary", "API_TOKEN: literal-canary"] {
            assert!(
                has_opaque_sensitive_argument(&[argument.to_string()]),
                "literal was not classified as opaque: {argument}"
            );
        }

        assert!(has_opaque_sensitive_argument(&[
            "Authorization: Bearer CANARY_LITERAL=${TOKEN_REF}".to_string()
        ]));
        assert!(!has_opaque_sensitive_argument(&[
            "Authorization: Bearer ${TOKEN_REF}".to_string()
        ]));
    }

    #[test]
    fn test_bearer_environment_references_in_sensitive_arguments_are_preserved_for_hashing() {
        let cases = [
            vec![
                "--authorization".to_string(),
                "Bearer ${BEARER_SEPARATE_REFERENCE}".to_string(),
            ],
            vec!["--authorization=Bearer ${BEARER_INLINE_REFERENCE}".to_string()],
            vec!["-pBearer ${BEARER_SHORT_REFERENCE}".to_string()],
        ];

        for args in cases {
            assert!(!has_opaque_sensitive_argument(&args));
            assert_eq!(redact_args_for_hash(&args), args);
            assert!(
                redact_args(&args)
                    .iter()
                    .all(|argument| !argument.contains("BEARER_"))
            );
        }

        let with_prefix = vec![
            "--authorization".to_string(),
            "prefix Bearer ${BEARER_REFERENCE}".to_string(),
        ];
        let with_suffix = vec![
            "--authorization".to_string(),
            "Bearer ${BEARER_REFERENCE} suffix".to_string(),
        ];
        assert!(has_opaque_sensitive_argument(&with_prefix));
        assert!(has_opaque_sensitive_argument(&with_suffix));
        assert_eq!(redact_args_for_hash(&with_prefix)[1], "<redacted>");
        assert_eq!(redact_args_for_hash(&with_suffix)[1], "<redacted>");
    }

    #[test]
    fn test_empty_sensitive_argument_values_do_not_consume_following_arguments() {
        for args in [
            vec!["--token=".to_string(), "--mode=read".to_string()],
            vec!["--token:".to_string(), "--mode=read".to_string()],
            vec!["-p=".to_string(), "--mode=read".to_string()],
            vec![
                "--token".to_string(),
                String::new(),
                "--mode=read".to_string(),
            ],
            vec!["--token".to_string(), "   ".to_string()],
        ] {
            assert!(
                !has_opaque_sensitive_argument(&args),
                "empty sensitive value was classified as opaque: {args:?}"
            );
        }

        for args in [
            vec!["--token=literal-canary".to_string()],
            vec!["--token".to_string(), "literal-canary".to_string()],
        ] {
            assert!(has_opaque_sensitive_argument(&args));
        }
    }

    #[test]
    fn test_url_operands_with_explicit_separators_are_detected_and_hashed_safely() {
        let equals_a = vec![
            "--endpoint=https://example.invalid/mcp?token=URL_ARG_SECRET_A&mode=read".to_string(),
        ];
        let equals_b = vec![
            "--endpoint=https://example.invalid/mcp?token=URL_ARG_SECRET_B&mode=read".to_string(),
        ];
        let colon = vec![
            "--endpoint:https://example.invalid/mcp?token=URL_ARG_COLON_SECRET&mode=read"
                .to_string(),
        ];

        assert!(has_opaque_sensitive_argument(&equals_a));
        assert!(has_opaque_sensitive_argument(&colon));
        assert_eq!(
            redact_args_for_hash(&equals_a),
            redact_args_for_hash(&equals_b)
        );
        let colon_hash = redact_args_for_hash(&colon);
        assert!(!colon_hash[0].contains("URL_ARG_COLON_SECRET"));
        assert!(!colon_hash[0].contains("/mcp"));

        let reference_a = vec![
            "--endpoint=https://example.invalid/mcp?token=${URL_ARG_REFERENCE_A}&mode=read"
                .to_string(),
        ];
        let reference_b = vec![
            "--endpoint=https://example.invalid/mcp?token=${URL_ARG_REFERENCE_B}&mode=read"
                .to_string(),
        ];
        let changed_path = vec![
            "--endpoint=https://example.invalid/another/path?token=URL_ARG_SECRET_C&mode=read"
                .to_string(),
        ];
        assert_eq!(
            redact_args_for_hash(&reference_a),
            redact_args_for_hash(&reference_b)
        );
        assert_eq!(
            redact_args_for_hash(&equals_a),
            redact_args_for_hash(&changed_path)
        );
        assert!(!has_opaque_sensitive_argument(&reference_a));

        let safe_url = vec!["--endpoint=https://example.invalid/mcp?mode=read".to_string()];
        assert!(!has_opaque_sensitive_argument(&safe_url));
    }

    #[test]
    fn test_explicit_short_option_separators_preserve_environment_references() {
        for (prefix, reference) in [
            ("-p=", "${SHORT_OPTION_EQUAL_REFERENCE}"),
            ("-p:", "${SHORT_OPTION_COLON_REFERENCE}"),
        ] {
            let reference_arg = format!("{prefix}{reference}");
            let reference_args = vec![reference_arg.clone()];
            let redacted = format!("{prefix}<redacted>");
            assert_eq!(redact_args(&reference_args), [redacted]);
            assert_eq!(redact_args_for_hash(&reference_args), [reference_arg]);
            assert!(!has_opaque_sensitive_argument(&reference_args));

            let literal_args = vec![format!("{prefix}SHORT_OPTION_LITERAL_CANARY")];
            let expected = format!("{prefix}<redacted>");
            assert_eq!(redact_args(&literal_args), std::slice::from_ref(&expected));
            assert_eq!(redact_args_for_hash(&literal_args), [expected]);
            assert!(has_opaque_sensitive_argument(&literal_args));
        }
    }

    #[test]
    fn test_redact_args_for_hash_attached_sensitive_short_value() {
        let args = vec![
            "-pSHORT_OPTION_SECRET_CANARY".to_string(),
            "-p${SHORT_OPTION_REFERENCE}".to_string(),
        ];
        let redacted = redact_args_for_hash(&args);

        assert_eq!(redacted[0], "-p<redacted>");
        assert_eq!(redacted[1], "-p${SHORT_OPTION_REFERENCE}");
        assert!(!redacted[0].contains("SHORT_OPTION_SECRET_CANARY"));
    }

    #[test]
    fn test_redact_args_for_hash_protocol_relative_url() {
        let args = vec![
            "//user:PROTOCOL_RELATIVE_USER_CANARY@example.invalid/path?token=PROTOCOL_RELATIVE_QUERY_CANARY"
                .to_string(),
        ];
        let redacted = redact_args_for_hash(&args);

        assert_eq!(
            redacted[0],
            "//<redacted>@example.invalid/<redacted>?token=<redacted>"
        );
        assert!(!redacted[0].contains("PROTOCOL_RELATIVE_USER_CANARY"));
        assert!(!redacted[0].contains("PROTOCOL_RELATIVE_QUERY_CANARY"));
    }

    #[test]
    fn test_redact_url_credentials_in_authority() {
        let url = "https://user:password@api.example.com/path";
        let redacted = redact_url(url);
        assert!(redacted.contains("<redacted>@api.example.com"));
        assert!(!redacted.contains("password"));
    }

    #[test]
    fn test_redact_url_environment_reference_in_authority() {
        for url in [
            "https://${MCP_HOST_REFERENCE_CANARY}/mcp?mode=read",
            "//${MCP_HOST_REFERENCE_CANARY}/mcp?mode=read",
        ] {
            let redacted = redact_url(url);
            assert!(!redacted.contains("MCP_HOST_REFERENCE_CANARY"));
        }
    }

    #[test]
    fn test_redact_url_hides_embedded_references_in_path_and_query() {
        let path = redact_url("https://example.invalid/private/${PATH_REFERENCE_CANARY}/mcp");
        let query = redact_url("https://example.invalid/mcp?mode=read-${QUERY_REFERENCE_CANARY}");
        assert!(!path.contains("PATH_REFERENCE_CANARY"));
        assert!(!query.contains("QUERY_REFERENCE_CANARY"));
        assert!(query.ends_with("?mode=<environment-reference-redacted>"));
    }

    #[test]
    fn test_redact_url_protocol_relative_credentials_in_authority() {
        let url = "//user:password@api.example.com/path";
        let redacted = redact_url(url);
        assert!(redacted.contains("//<redacted>@api.example.com"));
        assert!(!redacted.contains("password"));
    }

    #[test]
    fn test_redact_url_preserves_sensitive_looking_host_names_in_hashes() {
        let first = "https://auth-a.example.invalid:443/mcp";
        let second = "https://auth-b.example.invalid:443/mcp";

        assert_eq!(
            redact_url(first),
            "https://auth-a.example.invalid:443/<redacted>"
        );
        assert_ne!(
            redact_args_for_hash(&[first.to_string()]),
            redact_args_for_hash(&[second.to_string()])
        );
    }

    #[test]
    fn test_redact_url_sensitive_query_params() {
        let url = "https://api.example.com/path?token=sk-abc123&sig=azure-sig&X-Amz%2dSignature=aws-sig&host=localhost";
        let redacted = redact_url(url);
        assert!(redacted.contains("token=<redacted>"));
        assert!(redacted.contains("sig=<redacted>"));
        assert!(redacted.contains("X-Amz%2dSignature=<redacted>"));
        assert!(!redacted.contains("azure-sig"));
        assert!(!redacted.contains("aws-sig"));
        assert!(redacted.contains("host=localhost"));
    }

    #[test]
    fn test_redact_url_key_query_param() {
        let redacted = redact_url("https://api.example.com/path?key=api-key-canary");
        assert!(redacted.ends_with("?key=<redacted>"));
        assert!(!redacted.contains("api-key-canary"));
    }

    #[test]
    fn test_redact_url_auth_query_param() {
        let redacted = redact_url("https://api.example.com/mcp?auth=AUTH_QUERY_CANARY");

        assert!(redacted.ends_with("?auth=<redacted>"));
        assert!(!redacted.contains("AUTH_QUERY_CANARY"));
    }

    #[test]
    fn test_redact_url_ambiguous_semicolon_query() {
        let cases = [
            (
                "https://api.example.com/path?mode=read;X-Amz-Signature=signature-canary",
                "signature-canary",
            ),
            (
                "https://api.example.com/path?token=part1;tail=semicolon-canary",
                "semicolon-canary",
            ),
        ];
        for (url, canary) in cases {
            let redacted = redact_url(url);
            assert!(!redacted.contains(canary));
            assert!(redacted.ends_with("?<redacted>"));
        }
    }

    #[test]
    fn test_sensitive_url_detector_handles_semicolon_query_parameters() {
        for url in [
            "https://api.example.com/mcp?mode=read;token=SEMICOLON_TOKEN_CANARY",
            "https://api.example.com/mcp?mode=read;X-Amz-Signature=SEMICOLON_SIGNATURE_CANARY",
        ] {
            assert!(
                has_opaque_sensitive_url_value(url),
                "URL not detected: {url}"
            );
        }
    }

    #[test]
    fn test_redact_url_for_hash_preserves_identity_without_sensitive_values() {
        let first = redact_url_for_hash(
            "https://user:URL_USER_CANARY@${MCP_HOST_REFERENCE_A}/private/one?token=URL_TOKEN_CANARY_A&profile=${MCP_QUERY_REFERENCE_A}&mode=read#fragment-canary",
        );
        let same_identity = redact_url_for_hash(
            "https://other:URL_USER_CANARY_B@${MCP_HOST_REFERENCE_A}/private/two?token=URL_TOKEN_CANARY_B&profile=${MCP_QUERY_REFERENCE_A}&mode=read#other-fragment",
        );
        let changed_reference = redact_url_for_hash(
            "https://user:URL_USER_CANARY@${MCP_HOST_REFERENCE_B}/private/one?token=URL_TOKEN_CANARY_A&profile=${MCP_QUERY_REFERENCE_A}#fragment-canary",
        );
        let changed_query_reference = redact_url_for_hash(
            "https://user:URL_USER_CANARY@${MCP_HOST_REFERENCE_A}/private/one?token=URL_TOKEN_CANARY_A&profile=${MCP_QUERY_REFERENCE_B}#fragment-canary",
        );
        let changed_scheme = redact_url_for_hash(
            "http://user:URL_USER_CANARY@${MCP_HOST_REFERENCE_A}/private/one?token=URL_TOKEN_CANARY_A&profile=${MCP_QUERY_REFERENCE_A}#fragment-canary",
        );
        let changed_non_sensitive_query = redact_url_for_hash(
            "https://user:URL_USER_CANARY@${MCP_HOST_REFERENCE_A}/private/one?token=URL_TOKEN_CANARY_A&profile=${MCP_QUERY_REFERENCE_A}&mode=write#fragment-canary",
        );

        assert_eq!(first, same_identity);
        assert_ne!(first, changed_reference);
        assert_ne!(first, changed_query_reference);
        assert_ne!(first, changed_scheme);
        assert_ne!(first, changed_non_sensitive_query);
        assert_eq!(
            first,
            "https://${MCP_HOST_REFERENCE_A}?token=<redacted>&profile=${MCP_QUERY_REFERENCE_A}&mode=read"
        );
        for canary in [
            "URL_USER_CANARY",
            "URL_TOKEN_CANARY",
            "/private/",
            "fragment-canary",
        ] {
            assert!(!first.contains(canary));
        }
    }

    #[test]
    fn test_redact_url_for_hash_preserves_literal_hostnames() {
        let host_a = redact_url_for_hash("https://auth-a.example.invalid:443/mcp?token=TOKEN_A");
        let host_b = redact_url_for_hash("https://auth-b.example.invalid:443/mcp?token=TOKEN_B");

        assert_ne!(host_a, host_b);
        assert_eq!(
            host_a,
            "https://auth-a.example.invalid:443?token=<redacted>"
        );
        assert_eq!(
            host_b,
            "https://auth-b.example.invalid:443?token=<redacted>"
        );
    }

    #[test]
    fn test_redact_url_for_hash_preserves_query_separators() {
        let semicolon = redact_url_for_hash("https://mcp.example.invalid?mode=read;tenant=blue");
        let ampersand = redact_url_for_hash("https://mcp.example.invalid?mode=read&tenant=blue");

        assert_ne!(semicolon, ampersand);
        assert_eq!(
            semicolon,
            "https://mcp.example.invalid?mode=read;tenant=blue"
        );
        assert_eq!(
            ampersand,
            "https://mcp.example.invalid?mode=read&tenant=blue"
        );
    }

    #[test]
    fn test_redact_url_fragments() {
        for url in [
            "https://api.example.com/path#access_token=fragment-canary",
            "https://api.example.com/path?mode=read#access_token=fragment-canary",
        ] {
            let redacted = redact_url(url);
            assert!(!redacted.contains("fragment-canary"));
            assert!(redacted.ends_with("#<redacted>"));
        }
    }

    #[test]
    fn test_redact_url_env_ref_in_query() {
        // Token is a sensitive key, so even env refs get redacted for sensitive keys
        let url = "https://api.example.com/path?token=${API_TOKEN}";
        let redacted = redact_url(url);
        assert!(redacted.contains("token=<redacted>"));
        // Non-sensitive key with env ref shows the env ref indicator
        let url2 = "https://api.example.com/path?host=${API_HOST}";
        let redacted2 = redact_url(url2);
        assert!(redacted2.contains("host=<environment-reference-redacted>"));
    }

    #[test]
    fn test_resolve_secret_reference_valid() {
        unsafe {
            std::env::set_var("TEST_SECRET_CANARY", "test_value_123");
        }
        let config = SecretConfig::default();
        let resolution = resolve_secret_reference("${TEST_SECRET_CANARY}", &config);
        assert_eq!(
            resolution.classification(),
            &SecretClassification::EnvironmentReference
        );
        assert!(resolution.is_resolved());
        assert_eq!(
            resolution
                .into_value()
                .as_ref()
                .map(ResolvedSecret::expose_secret),
            Some("test_value_123")
        );
        unsafe {
            std::env::remove_var("TEST_SECRET_CANARY");
        }
    }

    #[test]
    fn test_secret_resolution_debug_does_not_expose_resolved_value_or_reference() {
        unsafe {
            std::env::set_var("TEST_SECRET_DEBUG_CANARY", "resolved-secret-canary");
        }
        let resolution =
            resolve_secret_reference("${TEST_SECRET_DEBUG_CANARY}", &SecretConfig::default());

        let debug = format!("{resolution:?}");
        assert!(!debug.contains("resolved-secret-canary"));
        assert!(!debug.contains("TEST_SECRET_DEBUG_CANARY"));
        let value = resolution.into_value().unwrap();
        assert!(!format!("{value:?}").contains("resolved-secret-canary"));
        unsafe {
            std::env::remove_var("TEST_SECRET_DEBUG_CANARY");
        }
    }

    #[test]
    fn test_resolve_secret_reference_unresolved() {
        let config = SecretConfig::default();
        let resolution = resolve_secret_reference("${NONEXISTENT_VAR}", &config);
        assert_eq!(
            resolution.classification(),
            &SecretClassification::EnvironmentReference
        );
        assert!(!resolution.is_resolved());
        assert!(resolution.into_value().is_none());
    }

    #[test]
    fn test_resolve_secret_reference_invalid() {
        let config = SecretConfig::default();
        let resolution = resolve_secret_reference("sk-abc123", &config);
        assert_eq!(
            resolution.classification(),
            &SecretClassification::OpaqueSensitiveLiteral
        );
        assert!(!resolution.is_resolved());
    }

    #[test]
    fn test_detect_plaintext_secrets_env() {
        let mut env = BTreeMap::new();
        let key = "SECRET_IDENTIFIER_CANARY_0089";
        let secret = "PLAINTEXT_SECRET_CANARY_07cf";
        env.insert(key.to_string(), secret.to_string());
        env.insert("host".to_string(), "localhost".to_string());
        let headers = BTreeMap::new();
        let warnings = detect_plaintext_secrets(&env, &headers);
        assert_eq!(warnings.len(), 1);
        assert!(!warnings[0].contains(key));
        assert!(!warnings[0].contains(secret));
    }

    #[test]
    fn test_detect_plaintext_secrets_headers() {
        let env = BTreeMap::new();
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), "Bearer sk-abc123".to_string());
        let warnings = detect_plaintext_secrets(&env, &headers);
        assert_eq!(warnings.len(), 1);
        assert!(!warnings[0].contains("Authorization"));
        assert!(!warnings[0].contains("sk-abc123"));
    }

    #[test]
    fn test_detect_plaintext_secrets_no_warnings_for_env_refs() {
        let mut env = BTreeMap::new();
        env.insert("api_key".to_string(), "${API_KEY}".to_string());
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), "Bearer ${TOKEN}".to_string());
        let warnings = detect_plaintext_secrets(&env, &headers);
        assert!(warnings.is_empty());
    }

    #[test]
    fn test_escape_unescape_literal_dollar_brace() {
        let input = "This is a literal ${ENV_NAME} reference";
        let escaped = escape_literal_dollar_brace(input);
        assert_eq!(escaped, "This is a literal $$${ENV_NAME} reference");
        let unescaped = unescape_literal_dollar_brace(&escaped);
        assert_eq!(unescaped, input);
    }

    #[test]
    fn test_header_environment_reference_bearer_format() {
        assert!(is_header_environment_reference("Bearer ${TOKEN}"));
        assert!(is_header_environment_reference("${TOKEN}"));
        assert!(!is_header_environment_reference("Bearer sk-abc123"));
    }

    #[test]
    fn test_secret_canary_never_leaked() {
        // Verify that the test secret canary value never appears in redacted output
        let canary = "TEST_SECRET_CANARY_12345";
        let redacted = redact_value("api_key", canary);
        assert_eq!(redacted, "<redacted>");
        assert!(!redacted.contains(canary));
    }

    #[test]
    fn test_classify_map_values() {
        let mut values = BTreeMap::new();
        values.insert("api_key".to_string(), "${API_KEY}".to_string());
        values.insert("token".to_string(), "sk-abc123".to_string());
        values.insert("host".to_string(), "localhost".to_string());
        let classified = classify_map_values(&values);
        assert_eq!(classified["entry_1"], "environment-reference");
        assert_eq!(classified["entry_2"], "literal-redacted");
        assert_eq!(classified["entry_3"], "redacted-literal");
        assert!(!classified.contains_key("api_key"));
        assert!(!classified.contains_key("token"));
        assert!(!classified.contains_key("host"));
    }

    #[test]
    fn test_redact_map_values() {
        let mut values = BTreeMap::new();
        values.insert("api_key".to_string(), "${API_KEY}".to_string());
        values.insert("token".to_string(), "sk-abc123".to_string());
        values.insert("host".to_string(), "localhost".to_string());
        let redacted = redact_map_values(&values);
        assert_eq!(redacted["api_key"], "${API_KEY}");
        assert_eq!(redacted["token"], "<redacted>");
        assert_eq!(redacted["host"], "localhost");
    }
}
