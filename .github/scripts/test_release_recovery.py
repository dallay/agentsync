#!/usr/bin/env python3
"""Unit tests for .github/scripts/release_recovery.py and .github/workflows/release.yml."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile

SCRIPTS_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPTS_DIR.parent.parent
WORKFLOW_PATH = REPO_ROOT / ".github" / "workflows" / "release.yml"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import release_recovery as rr  # noqa: E402


def git(repo_dir: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", *args],
        cwd=str(repo_dir),
        capture_output=True,
        text=True,
        check=True,
    )
    return result.stdout.strip()


def make_test_git_repo(root: Path, version: str = "1.56.0", tag: str = "v1.56.0") -> tuple[Path, str]:
    repo = root / "repo"
    repo.mkdir()
    git(repo, "init", "-b", "main")
    git(repo, "config", "user.name", "Test User")
    git(repo, "config", "user.email", "test@example.com")
    (repo / "Cargo.toml").write_text(
        f'[package]\nname = "agentsync"\nversion = "{version}"\nedition = "2024"\n',
        encoding="utf-8",
    )
    git(repo, "add", "Cargo.toml")
    git(repo, "commit", "-m", f"chore(main): release {version}")
    sha = git(repo, "rev-parse", "HEAD")
    git(repo, "tag", tag, sha)
    git(repo, "update-ref", "refs/remotes/origin/main", sha)
    return repo, sha


def make_passing_check_runs(sha: str) -> dict:
    return {
        "total_count": len(rr.REQUIRED_CI_CHECKS),
        "check_runs": [
            {
                "id": 1000 + idx,
                "name": name,
                "head_sha": sha,
                "status": "completed",
                "conclusion": "success",
                "app": {"id": rr.GITHUB_ACTIONS_APP_ID},
            }
            for idx, name in enumerate(rr.REQUIRED_CI_CHECKS, start=1)
        ],
    }


def make_artifact_zip(
    dest_zip: Path,
    *,
    version: str,
    target: str,
    archive_bytes: bytes = b"dummy-archive-payload",
    corrupt_sidecar: bool = False,
    extra_entry: tuple[str, bytes] | None = None,
) -> tuple[int, str]:
    ext = rr.TARGET_BY_NAME[target]["archive"]
    archive_name = f"agentsync-{version}-{target}.{ext}"
    sidecar_name = f"{archive_name}.sha256"
    archive_digest = "0" * 64 if corrupt_sidecar else hashlib.sha256(archive_bytes).hexdigest()
    sidecar_bytes = f"{archive_digest}  {archive_name}\n".encode("utf-8")

    with zipfile.ZipFile(dest_zip, "w", compression=zipfile.ZIP_DEFLATED) as zipped:
        zipped.writestr(archive_name, archive_bytes)
        zipped.writestr(sidecar_name, sidecar_bytes)
        if extra_entry is not None:
            zipped.writestr(extra_entry[0], extra_entry[1])

    return dest_zip.stat().st_size, f"sha256:{rr.sha256_file(dest_zip)}"


class TestTagAuthorizationAndCI(unittest.TestCase):
    def test_release_tag_validation_and_sanitization(self) -> None:
        self.assertEqual(rr.sanitize_release_tag("v1.56.0"), ("v1.56.0", "1.56.0"))
        self.assertEqual(rr.sanitize_identifier("51858355363", rr.RUN_ID_PATTERN, "source_run_id"), "51858355363")
        for bad_tag in ("", "1.56.0", "v01.56.0", "v1.56.0-rc.1", "v1.56.0;rm -rf /", "refs/tags/v1.56.0"):
            with self.subTest(tag=bad_tag):
                with self.assertRaises(rr.ReleaseError):
                    rr.validate_release_tag(bad_tag)

    def test_resolve_verified_tag_enforces_metadata_ancestry_version_and_ci(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo, sha = make_test_git_repo(Path(tmp), version="1.56.0", tag="v1.56.0")
            release = {
                "tag_name": "v1.56.0",
                "draft": False,
                "prerelease": False,
                "published_at": "2026-12-28T16:37:00Z",
                "target_commitish": sha,
            }
            checks = make_passing_check_runs(sha)

            resolved = rr.resolve_verified_tag(
                "v1.56.0",
                repo_dir=repo,
                fetch_release=lambda _t: release,
                fetch_check_runs=lambda _s: checks,
            )
            self.assertEqual(resolved, {"tag": "v1.56.0", "version": "1.56.0", "sha": sha})

            # Reject draft/prerelease/target_commitish mismatch
            with self.assertRaisesRegex(rr.ReleaseError, "draft"):
                rr.resolve_verified_tag(
                    "v1.56.0",
                    repo_dir=repo,
                    fetch_release=lambda _t: dict(release, draft=True),
                    fetch_check_runs=lambda _s: checks,
                )
            with self.assertRaisesRegex(rr.ReleaseError, "target_commitish"):
                rr.resolve_verified_tag(
                    "v1.56.0",
                    repo_dir=repo,
                    fetch_release=lambda _t: dict(release, target_commitish="a" * 40),
                    fetch_check_runs=lambda _s: checks,
                )

            # Reject failed required native/security CI check (e.g. Test (windows-latest) failure)
            failed_checks = make_passing_check_runs(sha)
            for cr in failed_checks["check_runs"]:
                if cr["name"] == "Test (windows-latest)":
                    cr["conclusion"] = "failure"
            with self.assertRaisesRegex(rr.ReleaseError, r"Test \(windows-latest\)=completed/failure"):
                rr.resolve_verified_tag(
                    "v1.56.0",
                    repo_dir=repo,
                    fetch_release=lambda _t: release,
                    fetch_check_runs=lambda _s: failed_checks,
                )

            # Reject spoofed non-GitHub-Actions check run
            spoofed_checks = make_passing_check_runs(sha)
            for cr in spoofed_checks["check_runs"]:
                if cr["name"] == "Security Audit":
                    cr["app"] = {"id": 99999}
            with self.assertRaisesRegex(rr.ReleaseError, "Security Audit=missing"):
                rr.resolve_verified_tag(
                    "v1.56.0",
                    repo_dir=repo,
                    fetch_release=lambda _t: release,
                    fetch_check_runs=lambda _s: spoofed_checks,
                )

            # Reject commit not reachable from origin/main
            git(repo, "checkout", "-b", "side-branch")
            (repo / "Cargo.toml").write_text(
                '[package]\nname = "agentsync"\nversion = "1.58.0"\nedition = "2024"\n',
                encoding="utf-8",
            )
            git(repo, "commit", "-am", "side commit")
            side_sha = git(repo, "rev-parse", "HEAD")
            git(repo, "tag", "v1.58.0", side_sha)
            with self.assertRaisesRegex(rr.ReleaseError, "not reachable from origin/main"):
                rr.resolve_verified_tag(
                    "v1.58.0",
                    repo_dir=repo,
                    fetch_release=lambda _t: dict(release, tag_name="v1.58.0", target_commitish=side_sha),
                    fetch_check_runs=lambda _s: make_passing_check_runs(side_sha),
                )

    def test_release_please_push_validates_rp_tag_name(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo, sha = make_test_git_repo(Path(tmp), version="1.56.0", tag="v1.56.0")
            outputs = rr.resolve_release_context(
                {
                    "EVENT_NAME": "push",
                    "RP_RELEASE_CREATED": "true",
                    "RP_VERSION": "1.56.0",
                    "RP_TAG_NAME": "v1.56.0",
                    "RP_SHA": "",
                    "GITHUB_REPOSITORY": "dallay/agentsync",
                    "GITHUB_REF": "refs/heads/main",
                    "GITHUB_SHA": sha,
                },
                repo_dir=repo,
            )
            self.assertEqual(outputs["publish_requested"], "true")
            self.assertEqual(outputs["new_release_created"], "true")
            self.assertEqual(outputs["release_sha"], sha)

            with self.assertRaisesRegex(rr.ReleaseError, "invalid release_tag"):
                rr.resolve_release_context(
                    {
                        "EVENT_NAME": "push",
                        "RP_RELEASE_CREATED": "true",
                        "RP_VERSION": "1.56.0",
                        "RP_TAG_NAME": "v1.56.0;echo pwned",
                        "RP_SHA": "",
                        "GITHUB_REPOSITORY": "dallay/agentsync",
                        "GITHUB_REF": "refs/heads/main",
                        "GITHUB_SHA": sha,
                    },
                    repo_dir=repo,
                )


class TestReadOnlyRecoveryAndNoLiveHistoricalWrites(unittest.TestCase):
    def test_full_build_matrix_consolidates_macos_to_one_runner(self) -> None:
        matrix = rr.build_matrix_for_targets(list(rr.ALL_TARGETS))
        self.assertEqual(len(matrix), 7)
        macos_jobs = [job for job in matrix if job["os"] == "macos-latest"]
        self.assertEqual(len(macos_jobs), 1)
        self.assertEqual(macos_jobs[0]["targets"], "aarch64-apple-darwin,x86_64-apple-darwin")
        self.assertEqual(macos_jobs[0]["name"], "macos-arm64+x64")

        expected_cross_targets = {
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-gnu",
            "aarch64-unknown-linux-musl",
        }
        for job in matrix:
            self.assertIsInstance(job["use_cross"], bool)
            self.assertEqual(
                job["use_cross"],
                job["target"] in expected_cross_targets,
                f"unexpected use_cross for {job['name']}",
            )

    def test_v156_read_only_recovery_requires_dry_run_and_all_seven_digest_pins(self) -> None:
        """Simulate v1.56.0 run 51858355363: 7 real artifacts present, only aarch64-apple-darwin missing."""
        real_v156_artifacts = [
            {
                "id": 17877251552,
                "name": "agentsync-aarch64-unknown-linux-musl",
                "size_in_bytes": 5975555,
                "expired": False,
                "digest": "sha256:c521c35b5eb978946322adc3ee2fd21d1f7ddb093063e49d629f24e5672682e9",
            },
            {
                "id": 17877173140,
                "name": "agentsync-aarch64-pc-windows-msvc",
                "size_in_bytes": 6250824,
                "expired": False,
                "digest": "sha256:d6907b7f6f9645e00a6194ceffe1c675f7f85a7895a2202278cf681ee4957382",
            },
            {
                "id": 17877063464,
                "name": "agentsync-x86_64-pc-windows-msvc",
                "size_in_bytes": 6624650,
                "expired": False,
                "digest": "sha256:24facab4c776555cb55df4c61278ab6c4cf00ebcee6c5a55885fb17e174e68ea",
            },
            {
                "id": 17876834449,
                "name": "agentsync-x86_64-apple-darwin",
                "size_in_bytes": 6349944,
                "expired": False,
                "digest": "sha256:fdb44a1c695a7947cdeb0077b769c6ade83ba8b3da4de256717e7d6ac658a9d2",
            },
            {
                "id": 17876828446,
                "name": "agentsync-aarch64-unknown-linux-gnu",
                "size_in_bytes": 5993590,
                "expired": False,
                "digest": "sha256:1e4f04b77d790646962f173d487c0cfb5ab69611438ae197147a22a62a06e35e",
            },
            {
                "id": 17876774293,
                "name": "agentsync-x86_64-unknown-linux-gnu",
                "size_in_bytes": 6536252,
                "expired": False,
                "digest": "sha256:958a9394c05d2a07ada983b49c1f629682832a4bbc44f55b29c47c685661abfd",
            },
            {
                "id": 17876607440,
                "name": "agentsync-x86_64-unknown-linux-musl",
                "size_in_bytes": 6683461,
                "expired": False,
                "digest": "sha256:64ea3f2770aaef84dcd93716c568d265fba3208a903ccc38929c3019f80984f1",
            },
        ]
        all_seven_pins = {a["name"]: a["digest"] for a in real_v156_artifacts}

        with tempfile.TemporaryDirectory() as tmp:
            repo, sha = make_test_git_repo(Path(tmp), version="1.56.0", tag="v1.56.0")
            run_data = {
                "id": 51858355363,
                "path": ".github/workflows/release.yml",
                "status": "completed",
                "event": "push",
                "head_branch": "main",
                "head_sha": sha,
                "repository": {"full_name": "dallay/agentsync"},
                "head_repository": {"full_name": "dallay/agentsync"},
            }
            artifacts_payload = {"total_count": 7, "artifacts": real_v156_artifacts}
            release_meta = {
                "tag_name": "v1.56.0",
                "draft": False,
                "prerelease": False,
                "published_at": "2026-12-28T16:37:00Z",
                "target_commitish": sha,
            }
            checks = make_passing_check_runs(sha)

            # 1. Read-only dry-run with all 7 digest pins succeeds and never requests publishing
            outputs = rr.resolve_release_context(
                {
                    "EVENT_NAME": "workflow_dispatch",
                    "DRY_RUN": "true",
                    "INPUT_RELEASE_TAG": "v1.56.0",
                    "SOURCE_RUN_ID": "51858355363",
                    "EXPECTED_ARTIFACT_DIGESTS": json.dumps(all_seven_pins),
                    "GITHUB_REPOSITORY": "dallay/agentsync",
                    "GITHUB_REF": "refs/heads/ci/test-branch",
                    "GITHUB_SHA": sha,
                },
                repo_dir=repo,
                fetch_release=lambda _t: release_meta,
                fetch_check_runs=lambda _s: checks,
                fetch_run=lambda _r: run_data,
                fetch_artifacts=lambda _r: artifacts_payload,
            )
            self.assertEqual(outputs["publish_requested"], "false")
            self.assertEqual(outputs["new_release_created"], "false")
            self.assertEqual(len(json.loads(outputs["reused_targets"])), 7)
            self.assertEqual(json.loads(outputs["missing_targets"]), ["aarch64-apple-darwin"])
            self.assertEqual(len(json.loads(outputs["build_matrix"])), 1)

            # 2. Live historical recovery (dry_run=false) MUST fail closed even on refs/heads/main
            with self.assertRaisesRegex(rr.ReleaseError, "live historical tag recovery is disabled"):
                rr.resolve_release_context(
                    {
                        "EVENT_NAME": "workflow_dispatch",
                        "DRY_RUN": "false",
                        "INPUT_RELEASE_TAG": "v1.56.0",
                        "SOURCE_RUN_ID": "51858355363",
                        "EXPECTED_ARTIFACT_DIGESTS": json.dumps(all_seven_pins),
                        "GITHUB_REPOSITORY": "dallay/agentsync",
                        "GITHUB_REF": "refs/heads/main",
                        "GITHUB_SHA": sha,
                    },
                    repo_dir=repo,
                    fetch_release=lambda _t: release_meta,
                    fetch_check_runs=lambda _s: checks,
                    fetch_run=lambda _r: run_data,
                    fetch_artifacts=lambda _r: artifacts_payload,
                )

            # 3. Partial subset of digest pins MUST fail closed (all reused pins required)
            subset_pins = dict(all_seven_pins)
            subset_pins.pop("agentsync-x86_64-apple-darwin")
            with self.assertRaisesRegex(rr.ReleaseError, "must pin every reused artifact exactly"):
                rr.validate_source_run_artifacts(
                    "51858355363", sha, run_data, artifacts_payload, expected_digests=subset_pins
                )

            # 4. Empty digest pins MUST fail closed
            with self.assertRaisesRegex(rr.ReleaseError, "must pin all reused artifacts"):
                rr.validate_source_run_artifacts(
                    "51858355363", sha, run_data, artifacts_payload, expected_digests={}
                )

            # 5. Digest mismatch MUST fail closed
            tampered_pins = dict(all_seven_pins)
            tampered_pins["agentsync-x86_64-apple-darwin"] = "sha256:" + ("f" * 64)
            with self.assertRaisesRegex(rr.ReleaseError, "digest mismatch"):
                rr.validate_source_run_artifacts(
                    "51858355363", sha, run_data, artifacts_payload, expected_digests=tampered_pins
                )

            # 6. Non-main source run MUST fail closed
            with self.assertRaisesRegex(rr.ReleaseError, "originate from main"):
                rr.validate_source_run_artifacts(
                    "51858355363",
                    sha,
                    dict(run_data, head_branch="feature"),
                    artifacts_payload,
                    expected_digests=all_seven_pins,
                )

    def test_extract_verified_artifact_zip_enforces_integrity(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            valid_zip = root / "valid.zip"
            size, digest = make_artifact_zip(valid_zip, version="1.56.0", target="x86_64-apple-darwin")
            extracted = rr.extract_verified_artifact_zip(
                valid_zip,
                root / "out_valid",
                expected_size=size,
                expected_digest=digest,
                version="1.56.0",
                target="x86_64-apple-darwin",
            )
            self.assertEqual(len(extracted), 2)

            with self.assertRaisesRegex(rr.ReleaseError, "SHA-256 mismatch"):
                rr.extract_verified_artifact_zip(
                    valid_zip,
                    root / "out_bad_digest",
                    expected_size=size,
                    expected_digest="sha256:" + ("0" * 64),
                    version="1.56.0",
                    target="x86_64-apple-darwin",
                )

            extra_zip = root / "extra.zip"
            s2, d2 = make_artifact_zip(
                extra_zip,
                version="1.56.0",
                target="x86_64-apple-darwin",
                extra_entry=("../evil.txt", b"nope"),
            )
            with self.assertRaisesRegex(rr.ReleaseError, "unexpected files"):
                rr.extract_verified_artifact_zip(
                    extra_zip,
                    root / "out_extra",
                    expected_size=s2,
                    expected_digest=d2,
                    version="1.56.0",
                    target="x86_64-apple-darwin",
                )


class TestReleaseWorkflowInvariants(unittest.TestCase):
    def test_workflow_guardrails_permissions_macos_smoke_and_no_live_recovery(self) -> None:
        text = WORKFLOW_PATH.read_text(encoding="utf-8")
        try:
            import yaml  # type: ignore

            parsed = yaml.safe_load(text)
        except ModuleNotFoundError:
            raw_json = subprocess.check_output(
                ["ruby", "-ryaml", "-rjson", "-e", "puts JSON.generate(YAML.load_file(ARGV[0]))", str(WORKFLOW_PATH)],
                text=True,
            )
            parsed = json.loads(raw_json)

        self.assertEqual(parsed["permissions"], {"contents": "read"})
        self.assertIn("inputs.release_tag", parsed["concurrency"]["group"])
        self.assertIs(parsed["concurrency"]["cancel-in-progress"], False)

        jobs = parsed["jobs"]
        # Read-only permissions on release-please & recover-artifacts; NO new write permissions
        self.assertEqual(jobs["release-please"]["permissions"], {"contents": "read", "actions": "read", "checks": "read"})
        self.assertEqual(jobs["recover-artifacts"]["permissions"], {"contents": "read", "actions": "read"})
        expected_write_jobs = {
            "publish-npm-binaries": {"contents": "read", "id-token": "write"},
            "publish-npm-base": {"contents": "read", "id-token": "write"},
            "publish-docker": {"contents": "read", "packages": "write"},
        }
        for job_name, job in jobs.items():
            self.assertNotIn("environment", job, f"job {job_name} must not define an environment")
            if job_name in expected_write_jobs:
                self.assertEqual(job.get("permissions"), expected_write_jobs[job_name])
            elif "permissions" in job:
                self.assertTrue(
                    all(val == "read" for val in job["permissions"].values()),
                    f"job {job_name} must not add write permissions: {job['permissions']}",
                )
            self.assertIn(
                job.get("runs-on"),
                {"ubuntu-latest", "macos-latest", "windows-latest", "${{ matrix.os }}"},
            )
            for step in job.get("steps", []):
                uses = step.get("uses")
                if uses:
                    self.assertRegex(uses, r"^[^@]+@[0-9a-f]{40}$")

        # All 5 publishing jobs must NEVER run on dry_run or historical recovery inputs
        publish_jobs = (
            "upload-assets",
            "publish-npm-binaries",
            "publish-npm-base",
            "publish-crates",
            "publish-docker",
        )
        for job_name in publish_jobs:
            cond = jobs[job_name].get("if", "")
            self.assertIn("new_release_created == 'true'", cond)
            self.assertIn("publish_requested == 'true'", cond)
            self.assertIn("inputs.release_tag != ''", cond)
            self.assertIn("inputs.source_run_id != ''", cond)
            self.assertNotIn("recover-artifacts", jobs[job_name].get("needs", []))

        # No weak version-only npm/crates skip checks
        self.assertNotIn("npm view", text)
        self.assertNotIn("crates.io/api/v1/crates/agentsync", text)

        # macOS --locked build + exact expected version smoke assertions for both archs
        self.assertIn('cargo build --release --locked --target "$target"', text)
        self.assertIn('actual_version="$("$bin" --version)"', text)
        self.assertIn('actual_version="$(arch -x86_64 "$bin" --version)"', text)
        self.assertIn('agentsync ${EXPECTED_CLI_VERSION}', text)
        self.assertIn("name: agentsync-aarch64-apple-darwin", text)
        self.assertIn("name: agentsync-x86_64-apple-darwin", text)

        # CodeQL-safe checkouts
        publish_checkout_jobs = {"publish-npm-binaries", "publish-npm-base", "publish-crates", "publish-docker"}
        for job_name, job in jobs.items():
            for step in job.get("steps", []):
                if step.get("uses", "").startswith("actions/checkout@"):
                    expected_ref = "refs/heads/main" if job_name in publish_checkout_jobs else "${{ github.workflow_sha }}"
                    self.assertEqual(step.get("with", {}).get("ref"), expected_ref)
        for job_name in ("build-binaries", *sorted(publish_checkout_jobs)):
            step_by_name = {step.get("name"): step for step in jobs[job_name].get("steps", [])}
            run_script = step_by_name["Checkout verified release commit"].get("run", "")
            self.assertIn("git merge-base --is-ancestor", run_script)
            self.assertIn('git checkout --detach "$EXPECTED_SHA"', run_script)
            self.assertIn('test "$(git rev-parse HEAD)" = "$EXPECTED_SHA"', run_script)

        # Pinned, cached, and matrix-gated cross installation on Linux cross targets only
        build_job = jobs["build-binaries"]
        cross_rev = build_job.get("env", {}).get("CROSS_REV", "")
        self.assertRegex(cross_rev, r"^[0-9a-f]{40}$")
        build_steps = {step.get("name"): step for step in build_job.get("steps", [])}

        cache_cross = build_steps["Cache cross"]
        self.assertEqual(cache_cross.get("id"), "cache-cross")
        self.assertEqual(cache_cross.get("if"), "runner.os == 'Linux' && matrix.use_cross == true")
        self.assertRegex(cache_cross.get("uses", ""), r"^actions/cache@[0-9a-f]{40}$")
        self.assertEqual(cache_cross.get("with", {}).get("path"), "~/.cargo/bin/cross")
        self.assertEqual(cache_cross.get("with", {}).get("key"), "${{ runner.os }}-cross-${{ env.CROSS_REV }}")

        install_cross = build_steps["Install cross"]
        self.assertEqual(
            install_cross.get("if"),
            "runner.os == 'Linux' && matrix.use_cross == true && steps.cache-cross.outputs.cache-hit != 'true'",
        )
        install_cross_run = install_cross.get("run", "")
        self.assertIn('--rev "$CROSS_REV"', install_cross_run)
        self.assertIn("--locked", install_cross_run)

        self.assertEqual(
            build_steps["Build binary (Linux native GNU)"].get("if"),
            "runner.os == 'Linux' && matrix.use_cross != true",
        )
        self.assertEqual(
            build_steps["Build binary (Linux with cross)"].get("if"),
            "runner.os == 'Linux' && matrix.use_cross == true",
        )

        # Fail-closed release-summary (including dry-run check that all publish jobs are skipped)
        summary_run = jobs["release-summary"]["steps"][0]["run"]
        self.assertIn("exit 1", summary_run)
        self.assertIn('if [ "$result" != "skipped" ]; then', summary_run)


if __name__ == "__main__":
    unittest.main()
