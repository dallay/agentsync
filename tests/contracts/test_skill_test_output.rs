use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

#[derive(serde::Deserialize)]
struct SkillTestFixtureCatalog {
    cases: Vec<SkillTestFixtureCase>,
}

#[derive(serde::Deserialize)]
struct SkillTestFixtureCase {
    name: String,
    manifest: Option<String>,
    #[serde(default)]
    files: Vec<SkillTestFixtureFile>,
    expected_exit_code: i32,
    expected_errors: u64,
    expected_warnings: u64,
    expected_rules: Vec<String>,
}

#[derive(serde::Deserialize)]
struct SkillTestFixtureFile {
    path: String,
    content: String,
}

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_agentsync")
}

fn write_skill(path: &std::path::Path, manifest: &str) {
    std::fs::create_dir_all(path).unwrap();
    std::fs::write(path.join("SKILL.md"), manifest).unwrap();
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn collect(root: &Path, directory: &Path, snapshot: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            let metadata = std::fs::symlink_metadata(&path).unwrap();
            if metadata.is_dir() {
                snapshot.insert(relative, None);
                collect(root, &path, snapshot);
            } else if metadata.file_type().is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                snapshot.insert(relative, Some(target.to_string_lossy().as_bytes().to_vec()));
            } else {
                snapshot.insert(relative, Some(std::fs::read(path).unwrap()));
            }
        }
    }

    let mut snapshot = BTreeMap::new();
    collect(root, root, &mut snapshot);
    snapshot
}

fn assert_skill_test_report_contract(report: &serde_json::Value, context: &str) {
    assert_eq!(
        report
            .get("schema_version")
            .and_then(serde_json::Value::as_u64),
        Some(1),
        "{context} schema version"
    );

    let summary = report
        .get("summary")
        .and_then(serde_json::Value::as_object)
        .unwrap_or_else(|| panic!("summary must be an object for {context}"));
    let info = summary
        .get("info")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_else(|| panic!("summary.info must be an unsigned integer for {context}"));
    let warning = summary
        .get("warning")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_else(|| panic!("summary.warning must be an unsigned integer for {context}"));
    let error = summary
        .get("error")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_else(|| panic!("summary.error must be an unsigned integer for {context}"));

    let findings = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .unwrap_or_else(|| panic!("findings must be an array for {context}"));
    let mut actual_info = 0;
    let mut actual_warning = 0;
    let mut actual_error = 0;

    for finding in findings {
        for field in ["rule_id", "source_path", "message", "fingerprint"] {
            assert!(
                finding
                    .get(field)
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|value| !value.is_empty()),
                "{field} must be a non-empty string for {context}"
            );
        }

        match finding
            .get("severity")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("severity must be a string for {context}"))
        {
            "info" => actual_info += 1,
            "warning" => actual_warning += 1,
            "error" => actual_error += 1,
            severity => panic!("unknown severity {severity:?} for {context}"),
        }

        assert!(
            finding.get("span").is_some_and(|span| {
                span.is_null()
                    || span.as_object().is_some_and(|span| {
                        span.get("line")
                            .and_then(serde_json::Value::as_u64)
                            .is_some_and(|line| line > 0)
                            && ["column", "byte_offset"].iter().all(|field| {
                                span.get(*field).is_some_and(|value| {
                                    value.is_null() || value.as_u64().is_some()
                                })
                            })
                    })
            }),
            "span must be null or contain valid line, column, and byte offset values for {context}"
        );
        assert!(
            finding
                .get("evidence")
                .is_some_and(|evidence| evidence.is_null() || evidence.is_string()),
            "evidence must be null or a string for {context}"
        );
        if let Some(target) = finding.get("target") {
            assert!(
                target.is_null() || target.as_str().is_some_and(|value| !value.is_empty()),
                "target must be null or a non-empty string for {context}"
            );
        }
    }

    assert_eq!(info, actual_info, "{context} info count matches findings");
    assert_eq!(
        warning, actual_warning,
        "{context} warning count matches findings"
    );
    assert_eq!(
        error, actual_error,
        "{context} error count matches findings"
    );
}

#[test]
fn skill_test_json_matches_declarative_fixture_matrix() {
    let catalog: SkillTestFixtureCatalog =
        toml::from_str(include_str!("../fixtures/skill-validation/cases.toml"))
            .expect("parse skill test fixture catalog");

    for case in catalog.cases {
        let target = TempDir::new().unwrap();
        let skill = target.path().join(&case.name);
        std::fs::create_dir_all(&skill).unwrap();
        if let Some(manifest) = &case.manifest {
            write_skill(&skill, manifest);
        }
        for file in &case.files {
            let path = skill.join(&file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &file.content).unwrap();
        }
        let output = Command::new(binary())
            .args(["skill", "test"])
            .arg(&skill)
            .arg("--json")
            .output()
            .unwrap_or_else(|error| panic!("run fixture {}: {error}", case.name));

        assert_eq!(
            output.status.code(),
            Some(case.expected_exit_code),
            "unexpected exit code for fixture {}: {}",
            case.name,
            String::from_utf8_lossy(&output.stderr)
        );

        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("invalid JSON for fixture {}: {error}", case.name));
        assert_skill_test_report_contract(&report, &case.name);
        assert_eq!(
            report["summary"]["error"].as_u64(),
            Some(case.expected_errors),
            "fixture {} error count",
            case.name
        );
        assert_eq!(
            report["summary"]["warning"].as_u64(),
            Some(case.expected_warnings),
            "fixture {} warning count",
            case.name
        );

        let findings = report["findings"]
            .as_array()
            .unwrap_or_else(|| panic!("findings must be an array for fixture {}", case.name));
        let mut actual_rules = findings
            .iter()
            .map(|finding| finding["rule_id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        actual_rules.sort();

        let mut expected_rules = case.expected_rules;
        expected_rules.sort();
        assert_eq!(actual_rules, expected_rules, "fixture {} rules", case.name);
    }
}

#[test]
fn skill_test_json_accepts_skill_id_and_passes_clean_skill() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join(".agents/skills/example-skill");
    write_skill(
        &skill,
        "---\nname: example-skill\ndescription: An example skill.\n---\nA skill.\n",
    );
    write_skill(
        &project.path().join("example-skill"),
        "This colliding working-directory path is not a valid skill.\n",
    );
    let execution_marker = project.path().join("skill-test-executed");
    std::fs::write(
        skill.join("setup.sh"),
        format!("#!/bin/sh\ntouch '{}'\n", execution_marker.display()),
    )
    .unwrap();

    let output = Command::new(binary())
        .current_dir(project.path())
        .args(["--log-level", "off", "skill", "--project-root"])
        .arg(project.path())
        .args(["test", "example-skill", "--json"])
        .output()
        .expect("run agentsync skill test");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&value, "valid installed skill");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["findings"], serde_json::json!([]));
    assert_eq!(value["summary"]["error"], 0);
    assert!(
        !execution_marker.exists(),
        "skill scripts must not be executed"
    );
}

#[test]
fn skill_test_json_accepts_unicode_installed_skill_id() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join(".agents/skills/café-skill");
    write_skill(
        &skill,
        "---\nname: café-skill\ndescription: Tests a Unicode installed skill ID.\n---\n",
    );

    let output = Command::new(binary())
        .current_dir(project.path())
        .args(["--log-level", "off", "skill", "--project-root"])
        .arg(project.path())
        .args(["test", "café-skill", "--json"])
        .output()
        .expect("run agentsync skill test");

    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&report, "Unicode installed skill ID");
    assert_eq!(report["findings"], serde_json::json!([]));
}

#[test]
fn skill_test_json_is_deterministic_for_the_same_skill_tree() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("deterministic-skill");
    write_skill(
        &skill,
        "---\nname: deterministic-skill\ndescription: Check stable diagnostics.\n---\n[missing](./missing.md)\n",
    );

    let run = || {
        Command::new(binary())
            .args(["skill", "test"])
            .arg(&skill)
            .arg("--json")
            .output()
            .expect("run agentsync skill test")
    };

    let first = run();
    let second = run();

    assert_eq!(first.status.code(), Some(1));
    assert_eq!(second.status.code(), Some(1));
    assert_eq!(first.stdout, second.stdout);
}

#[test]
fn skill_test_does_not_modify_project_files() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join(".agents/skills/read-only-skill");
    write_skill(
        &skill,
        "---\nname: read-only-skill\ndescription: Check that validation is read-only.\n---\n",
    );
    let before = snapshot_tree(project.path());

    let output = Command::new(binary())
        .current_dir(project.path())
        .args(["--log-level", "off", "skill", "--project-root"])
        .arg(project.path())
        .args(["test", "read-only-skill", "--json"])
        .output()
        .expect("run agentsync skill test");

    assert!(output.status.success());
    assert_eq!(before, snapshot_tree(project.path()));
}

#[test]
fn skill_test_json_reports_validation_errors_and_uses_exit_code_one() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("skill-without-frontmatter");
    write_skill(&skill, "This is missing frontmatter.\n");

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Command failed"));
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&value, "validation error");
    assert_eq!(value["summary"]["error"], 1);
    assert_eq!(value["findings"][0]["rule_id"], "manifest-frontmatter");
}

#[test]
fn skill_test_rejects_non_utf8_manifest_content() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("non-utf8-manifest");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        b"---\nname: non-utf8-manifest\ndescription: Valid text\xff\n---\n",
    )
    .unwrap();

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let finding = &report["findings"][0];
    assert_eq!(finding["rule_id"], "manifest-encoding");
    assert_eq!(finding["message"], "SKILL.md is not valid UTF-8.");
}

#[test]
fn skill_test_json_omits_raw_local_reference_destinations() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("reference-secrets");
    write_skill(
        &skill,
        "---\nname: reference-secrets\ndescription: Check reference evidence.\n---\n[broken](./missing.md?password=REFERENCE_PASSWORD_CANARY#api_key=REFERENCE_FRAGMENT_CANARY)\n[escape](../../outside.md?credential=REFERENCE_ESCAPE_CANARY#auth=REFERENCE_ESCAPE_FRAGMENT_CANARY)\n",
    );

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    assert!(findings.iter().all(|finding| finding["span"].is_object()));
    assert!(findings.iter().all(|finding| finding["evidence"].is_null()));
    for canary in [
        "REFERENCE_PASSWORD_CANARY",
        "REFERENCE_FRAGMENT_CANARY",
        "REFERENCE_ESCAPE_CANARY",
        "REFERENCE_ESCAPE_FRAGMENT_CANARY",
    ] {
        assert!(!stdout.contains(canary), "stdout leaked {canary}");
        assert!(!stderr.contains(canary), "stderr leaked {canary}");
    }
}

#[test]
fn skill_test_human_output_shows_line_and_column_for_each_reference() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("two-broken-links");
    write_skill(
        &skill,
        "---\nname: two-broken-links\ndescription: Report link locations.\n---\n[first](missing-one.md)\n[second](missing-two.md)\n",
    );

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("SKILL.md:5:9"), "{stdout}");
    assert!(stdout.contains("SKILL.md:6:10"), "{stdout}");
}

#[test]
fn skill_test_dot_resolves_manifest_name_from_current_directory() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("example-skill");
    write_skill(
        &skill,
        "---\nname: example-skill\ndescription: Check current directory target.\n---\n",
    );

    let output = Command::new(binary())
        .args(["skill", "test", "."])
        .current_dir(&skill)
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("No findings detected."));
}

#[test]
fn skill_test_json_reports_missing_target_and_uses_exit_code_two() {
    let project = TempDir::new().unwrap();
    let output = Command::new(binary())
        .args(["skill", "--project-root"])
        .arg(project.path())
        .args(["test", "missing-skill", "--json"])
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(2));
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&value, "missing target");
    assert_eq!(value["summary"]["error"], 1);
    assert_eq!(value["findings"][0]["rule_id"], "target-not-found");
}

#[test]
fn skill_test_json_reports_content_limit_as_incomplete() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("large-skill");
    write_skill(
        &skill,
        "---\nname: large-skill\ndescription: Tests the content bound.\n---\n",
    );
    std::fs::write(skill.join("large.txt"), vec![b'a'; 5 * 1024 * 1024 + 1]).unwrap();

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(2));
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&value, "content limit");
    assert_eq!(value["findings"][0]["rule_id"], "traversal-size");
    assert_eq!(value["summary"]["error"], 1);
    assert!(
        output.stdout.len() < 10_000,
        "report must not include source content"
    );
}

#[test]
fn skill_test_json_reports_depth_limit_without_scanning_nested_content() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("deep-skill");
    write_skill(
        &skill,
        "---\nname: deep-skill\ndescription: Tests the traversal depth bound.\n---\n",
    );

    let mut deep_directory = skill.clone();
    for level in 0..11 {
        deep_directory.push(format!("level-{level}"));
    }
    std::fs::create_dir_all(&deep_directory).unwrap();
    std::fs::write(
        deep_directory.join("hidden.md"),
        "DEPTH_CONTENT_CANARY_MUST_NOT_BE_SCANNED",
    )
    .unwrap();

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&report, "depth limit");
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["rule_id"] == "traversal-depth")
    );
    assert!(!stdout.contains("DEPTH_CONTENT_CANARY_MUST_NOT_BE_SCANNED"));
}

#[cfg(unix)]
#[test]
fn skill_test_json_preserves_partial_findings_and_uses_exit_code_two() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("skill-with-link");
    write_skill(&skill, "---\nname: skill-with-link\n---\n");
    std::os::unix::fs::symlink("missing-target", skill.join("linked-file")).unwrap();

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(2));
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&value, "partial findings");
    let findings = value["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["rule_id"] == "required-fields")
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding["rule_id"] == "traversal-symlink")
    );
    assert_eq!(value["summary"]["error"], 2);
}

#[cfg(unix)]
#[test]
fn skill_test_json_does_not_read_referenced_content_through_external_symlink() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("linked-skill");
    let outside = project.path().join("outside-skill");
    write_skill(
        &skill,
        "---\nname: linked-skill\ndescription: Tests external symlink handling.\n---\n[private](./linked/private.md)\n",
    );
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(
        outside.join("private.md"),
        "EXTERNAL_SKILL_CONTENT_CANARY_MUST_NOT_BE_READ",
    )
    .unwrap();
    std::os::unix::fs::symlink(&outside, skill.join("linked")).unwrap();

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&report, "external symlink");
    let findings = report["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["rule_id"] == "path-escape")
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding["rule_id"] == "traversal-symlink")
    );
    assert!(!stdout.contains("EXTERNAL_SKILL_CONTENT_CANARY_MUST_NOT_BE_READ"));
    assert!(!stdout.contains(&outside.display().to_string()));
}

#[cfg(unix)]
#[test]
fn skill_test_json_reports_symlink_before_parent_component() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("parent-resolution-skill");
    let outside = project.path().join("outside-root");
    let outside_nested = outside.join("nested");
    write_skill(
        &skill,
        "---\nname: parent-resolution-skill\ndescription: Tests symlink and parent traversal.\n---\n[private](./linked/../private.md)\n",
    );
    std::fs::create_dir_all(&outside_nested).unwrap();
    std::fs::write(
        outside.join("private.md"),
        "PARENT_RESOLUTION_CONTENT_CANARY_MUST_NOT_BE_READ",
    )
    .unwrap();
    std::os::unix::fs::symlink(&outside_nested, skill.join("linked")).unwrap();

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .arg("--json")
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&report, "symlink before parent component");
    let findings = report["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["rule_id"] == "path-escape")
    );
    assert!(!stdout.contains("PARENT_RESOLUTION_CONTENT_CANARY_MUST_NOT_BE_READ"));
}

#[test]
fn skill_test_dot_from_inside_skill_directory_passes() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("example-skill");
    write_skill(
        &skill,
        "---\nname: example-skill\ndescription: An example skill.\n---\nA skill.\n",
    );

    let output = Command::new(binary())
        .args(["skill", "test", ".", "--json"])
        .current_dir(&skill)
        .output()
        .expect("run agentsync skill test from inside skill directory");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_skill_test_report_contract(&value, "current-directory skill target");
    assert_eq!(value["findings"], serde_json::json!([]));
}

#[test]
fn skill_test_human_output_includes_source_line_and_column() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("human-skill");
    write_skill(
        &skill,
        "---\nname: mismatched-name\ndescription: Name mismatch.\n---\n",
    );

    let output = Command::new(binary())
        .args(["skill", "test"])
        .arg(&skill)
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("{}:2:1:", skill.join("SKILL.md").display())),
        "{stdout}"
    );
}
