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

    let output = Command::new(binary())
        .current_dir(project.path())
        .args(["skill", "--project-root"])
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
}

#[test]
fn skill_test_accepts_dot_from_inside_a_skill() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("example-skill");
    write_skill(
        &skill,
        "---\nname: example-skill\ndescription: An example skill.\n---\n",
    );

    let output = Command::new(binary())
        .current_dir(&skill)
        .args(["skill", "test", ".", "--json"])
        .output()
        .expect("run agentsync skill test");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["findings"], serde_json::json!([]));
}

#[test]
fn skill_test_human_output_includes_location_when_column_is_known() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("example-skill");
    write_skill(
        &skill,
        "---\nname: wrong-name\ndescription: ''\n---\n[missing](./missing.md)\n",
    );

    let output = Command::new(binary())
        .current_dir(&skill)
        .args(["skill", "test", "."])
        .output()
        .expect("run agentsync skill test");

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).unwrap();
    let path = std::path::Path::new(".").join("SKILL.md");
    assert!(stdout.contains(&format!("[required-fields] {}:2:1: ", path.display())));
    assert!(stdout.contains(&format!("[relative-references] {}:5:11: ", path.display())));

    std::fs::write(skill.join("SKILL.md"), "No frontmatter.").unwrap();
    let output = Command::new(binary())
        .current_dir(&skill)
        .args(["skill", "test", "."])
        .output()
        .expect("run agentsync skill test");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains(&format!("[manifest-frontmatter] {}: ", path.display())));
}

#[test]
fn skill_test_json_reports_validation_errors_and_uses_exit_code_one() {
    let project = TempDir::new().unwrap();
    let skill = project.path().join("skill-without-frontmatter");
    write_skill(&skill, "This is missing frontmatter.\n");

    let output = Command::new(binary())
        .args(["--log-level", "error", "skill", "test"])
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
fn skill_test_json_reports_missing_target_and_uses_exit_code_two() {
    let project = TempDir::new().unwrap();
    let output = Command::new(binary())
        .current_dir(project.path())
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
    let mut rules: Vec<_> = value["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["rule_id"].as_str().unwrap())
        .collect();
    rules.sort_unstable();
    assert_eq!(rules, ["required-fields", "traversal-symlink"]);
    assert_eq!(value["summary"]["error"], 2);
}
