#!/usr/bin/env python3
"""Unit tests for .github/scripts/release_recovery.py and .github/workflows/release.yml."""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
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


def make_test_git_repo(root: Path, version: str = "1.57.0", tag: str = "v1.57.0") -> tuple[Path, str]:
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
    archive_digest = hashlib.sha256(archive_bytes).hexdigest()
    if corrupt_sidecar:
        archive_digest = "0" * 64
    sidecar_bytes = f"{archive_digest}  {archive_name}\n".encode("utf-8")

    with zipfile.ZipFile(dest_zip, "w", compression=zipfile.ZIP_DEFLATED) as zipped:
        zipped.writestr(archive_name, archive_bytes)
        zipped.writestr(sidecar_name, sidecar_bytes)
        if extra_entry is not None:
            zipped.writestr(extra_entry[0], extra_entry[1])

    size = dest_zip.stat().st_size
    digest = f"sha256:{rr.sha256_file(dest_zip)}"
    return size, digest


class TestTagValidationAndResolution(unittest.TestCase):
    def test_valid_release_tags(self) -> None:
        self.assertEqual(rr.validate_release_tag("v0.0.1"), "0.0.1")
        self.assertEqual(rr.validate_release_tag("v1.57.0"), "1.57.0")
        self.assertEqual(rr.validate_release_tag("v10.20.30"), "10.20.30")

    def test_invalid_release_tags_rejected(self) -> None:
        invalid_tags = [
            "",
            "1.57.0",
            "v01.57.0",
            "v1.57.0-rc.1",
            "v1.57",
            "v1.57.0+meta",
            "v1.57.0;rm -rf /",
            "refs/tags/v1.57.0",
        ]
        for bad_tag in invalid_tags:
            with self.subTest(tag=bad_tag):
                with self.assertRaises(rr.ReleaseError):
                    rr.validate_release_tag(bad_tag)

    def test_release_metadata_rejects_draft_prerelease_and_unpublished(self) -> None:
        base = {
            "tag_name": "v1.57.0",
            "draft": False,
            "prerelease": False,
            "published_at": "2026-12-29T16:37:00Z",
            "target_commitish": "main",
        }
        self.assertIsNone(rr.validate_release_metadata(base, "v1.57.0"))

        for field, bad_value in [
            ("draft", True),
            ("prerelease", True),
            ("published_at", None),
            ("published_at", ""),
            ("tag_name", "v1.56.0"),
        ]:
            mutated = dict(base)
            mutated[field] = bad_value
            with self.subTest(field=field, bad_value=bad_value):
                with self.assertRaises(rr.ReleaseError):
                    rr.validate_release_metadata(mutated, "v1.57.0")

    def test_resolve_verified_tag_checks_ancestry_and_cargo_version(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo, sha = make_test_git_repo(Path(tmp), version="1.57.0", tag="v1.57.0")
            release = {
                "tag_name": "v1.57.0",
                "draft": False,
                "prerelease": False,
                "published_at": "2026-12-29T16:37:00Z",
                "target_commitish": sha,
            }
            resolved = rr.resolve_verified_tag("v1.57.0", repo_dir=repo, fetch_release=lambda _t: release)
            self.assertEqual(resolved, {"tag": "v1.57.0", "version": "1.57.0", "sha": sha})

            # Reject target_commitish SHA mismatch
            bad_release = dict(release, target_commitish="a" * 40)
            with self.assertRaisesRegex(rr.ReleaseError, "target_commitish"):
                rr.resolve_verified_tag("v1.57.0", repo_dir=repo, fetch_release=lambda _t: bad_release)

            # Reject commit not reachable from origin/main
            git(repo, "checkout", "-b", "side-branch")
            (repo / "Cargo.toml").write_text(
                '[package]\nname = "agentsync"\nversion = "1.58.0"\nedition = "2024"\n',
                encoding="utf-8",
            )
            git(repo, "commit", "-am", "side commit")
            side_sha = git(repo, "rev-parse", "HEAD")
            git(repo, "tag", "v1.58.0", side_sha)
            side_release = dict(release, tag_name="v1.58.0", target_commitish=side_sha)
            with self.assertRaisesRegex(rr.ReleaseError, "not reachable from origin/main"):
                rr.resolve_verified_tag("v1.58.0", repo_dir=repo, fetch_release=lambda _t: side_release)

            # Reject Cargo.toml version mismatch on main
            git(repo, "checkout", "main")
            git(repo, "tag", "v1.59.0", sha)
            mismatch_release = dict(release, tag_name="v1.59.0", target_commitish=sha)
            with self.assertRaisesRegex(rr.ReleaseError, "Cargo.toml version"):
                rr.resolve_verified_tag("v1.59.0", repo_dir=repo, fetch_release=lambda _t: mismatch_release)

    def test_release_please_push_validates_tag_and_resolves_sha(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo, sha = make_test_git_repo(Path(tmp), version="1.57.0", tag="v1.57.0")
            outputs = rr.resolve_release_context(
                {
                    "EVENT_NAME": "push",
                    "RP_RELEASE_CREATED": "true",
                    "RP_VERSION": "1.57.0",
                    "RP_TAG_NAME": "v1.57.0",
                    "RP_SHA": "",
                    "GITHUB_REPOSITORY": "dallay/agentsync",
                    "GITHUB_REF": "refs/heads/main",
                    "GITHUB_SHA": sha,
                },
                repo_dir=repo,
            )
            self.assertEqual(outputs["publish_requested"], "true")
            self.assertEqual(outputs["release_git_tag"], "v1.57.0")
            self.assertEqual(outputs["release_version"], "1.57.0")
            self.assertEqual(outputs["release_sha"], sha)

            # Reject tainted / invalid RP_TAG_NAME before running git rev-parse
            with self.assertRaisesRegex(rr.ReleaseError, "invalid release_tag"):
                rr.resolve_release_context(
                    {
                        "EVENT_NAME": "push",
                        "RP_RELEASE_CREATED": "true",
                        "RP_VERSION": "1.57.0",
                        "RP_TAG_NAME": "v1.57.0;echo pwned",
                        "RP_SHA": "",
                        "GITHUB_REPOSITORY": "dallay/agentsync",
                        "GITHUB_REF": "refs/heads/main",
                        "GITHUB_SHA": sha,
                    },
                    repo_dir=repo,
                )

    def test_sanitize_identifier_and_release_tag(self) -> None:
        self.assertEqual(rr.sanitize_release_tag("v1.57.0"), ("v1.57.0", "1.57.0"))
        self.assertEqual(rr.sanitize_identifier("52565359934", rr.RUN_ID_PATTERN, "source_run_id"), "52565359934")
        self.assertEqual(rr.sanitize_identifier("a" * 40, rr.SHA_PATTERN, "release_sha"), "a" * 40)
        with self.assertRaises(rr.ReleaseError):
            rr.sanitize_identifier("52565359934;id", rr.RUN_ID_PATTERN, "source_run_id")
        with self.assertRaises(rr.ReleaseError):
            rr.sanitize_identifier("not-a-sha", rr.SHA_PATTERN, "release_sha")


class TestPartialArtifactRecoveryAndMatrix(unittest.TestCase):
    def test_full_build_matrix_consolidates_macos_to_one_runner(self) -> None:
        matrix = rr.build_matrix_for_targets(list(rr.ALL_TARGETS))
        self.assertEqual(len(matrix), 7)
        macos_jobs = [job for job in matrix if job["os"] == "macos-latest"]
        self.assertEqual(len(macos_jobs), 1)
        self.assertEqual(macos_jobs[0]["targets"], "aarch64-apple-darwin,x86_64-apple-darwin")
        self.assertEqual(macos_jobs[0]["name"], "macos-arm64+x64")

    def test_v157_run_52565359934_partial_artifact_recovery(self) -> None:
        """Simulate v1.57.0 run 52565359934: 7 original artifacts present, only aarch64-apple-darwin missing."""
        with tempfile.TemporaryDirectory() as tmp:
            repo, sha = make_test_git_repo(Path(tmp), version="1.57.0", tag="v1.57.0")
            present_targets = [t for t in rr.ALL_TARGETS if t != "aarch64-apple-darwin"]
            artifacts = []
            pinned_digests = {}
            for idx, target in enumerate(present_targets, start=1001):
                digest = f"sha256:{hashlib.sha256(target.encode()).hexdigest()}"
                name = f"agentsync-{target}"
                artifacts.append(
                    {
                        "id": idx,
                        "name": name,
                        "size_in_bytes": 12345 + idx,
                        "digest": digest,
                        "expired": False,
                    }
                )
                pinned_digests[name] = digest

            run_data = {
                "id": 52565359934,
                "path": ".github/workflows/release.yml",
                "status": "completed",
                "head_sha": sha,
                "repository": {"full_name": "dallay/agentsync"},
                "head_repository": {"full_name": "dallay/agentsync"},
            }
            artifacts_payload = {"total_count": len(artifacts), "artifacts": artifacts}
            release_meta = {
                "tag_name": "v1.57.0",
                "draft": False,
                "prerelease": False,
                "published_at": "2026-12-29T16:37:00Z",
                "target_commitish": sha,
            }

            # 1. Dry-run allowed on a feature branch
            dry_outputs = rr.resolve_release_context(
                {
                    "EVENT_NAME": "workflow_dispatch",
                    "DRY_RUN": "true",
                    "INPUT_RELEASE_TAG": "v1.57.0",
                    "SOURCE_RUN_ID": "52565359934",
                    "EXPECTED_ARTIFACT_DIGESTS": json.dumps(pinned_digests),
                    "GITHUB_REPOSITORY": "dallay/agentsync",
                    "GITHUB_REF": "refs/heads/ci/test-branch",
                    "GITHUB_SHA": sha,
                },
                repo_dir=repo,
                fetch_release=lambda _t: release_meta,
                fetch_run=lambda _r: run_data,
                fetch_artifacts=lambda _r: artifacts_payload,
            )
            self.assertEqual(dry_outputs["publish_requested"], "false")
            self.assertEqual(dry_outputs["has_reused_targets"], "true")
            self.assertEqual(dry_outputs["has_missing_targets"], "true")
            self.assertEqual(json.loads(dry_outputs["reused_targets"]), present_targets)
            self.assertEqual(json.loads(dry_outputs["missing_targets"]), ["aarch64-apple-darwin"])
            matrix = json.loads(dry_outputs["build_matrix"])
            self.assertEqual(
                matrix,
                [
                    {
                        "name": "aarch64-apple-darwin",
                        "target": "aarch64-apple-darwin",
                        "targets": "aarch64-apple-darwin",
                        "os": "macos-latest",
                        "archive": "tar.gz",
                    }
                ],
            )

            # 2. Non-dry-run rejected outside canonical refs/heads/main
            with self.assertRaisesRegex(rr.ReleaseError, "refs/heads/main"):
                rr.resolve_release_context(
                    {
                        "EVENT_NAME": "workflow_dispatch",
                        "DRY_RUN": "false",
                        "INPUT_RELEASE_TAG": "v1.57.0",
                        "SOURCE_RUN_ID": "52565359934",
                        "GITHUB_REPOSITORY": "dallay/agentsync",
                        "GITHUB_REF": "refs/heads/feature",
                        "GITHUB_SHA": sha,
                    },
                    repo_dir=repo,
                    fetch_release=lambda _t: release_meta,
                    fetch_run=lambda _r: run_data,
                    fetch_artifacts=lambda _r: artifacts_payload,
                )

            # 3. Non-dry-run allowed on canonical refs/heads/main
            pub_outputs = rr.resolve_release_context(
                {
                    "EVENT_NAME": "workflow_dispatch",
                    "DRY_RUN": "false",
                    "INPUT_RELEASE_TAG": "v1.57.0",
                    "SOURCE_RUN_ID": "52565359934",
                    "GITHUB_REPOSITORY": "dallay/agentsync",
                    "GITHUB_REF": "refs/heads/main",
                    "GITHUB_SHA": sha,
                },
                repo_dir=repo,
                fetch_release=lambda _t: release_meta,
                fetch_run=lambda _r: run_data,
                fetch_artifacts=lambda _r: artifacts_payload,
            )
            self.assertEqual(pub_outputs["publish_requested"], "true")
            self.assertEqual(json.loads(pub_outputs["missing_targets"]), ["aarch64-apple-darwin"])

            # 4. Digest pin mismatch fails closed
            bad_pins = dict(pinned_digests)
            bad_pins["agentsync-x86_64-apple-darwin"] = "sha256:" + ("f" * 64)
            with self.assertRaisesRegex(rr.ReleaseError, "digest mismatch"):
                rr.validate_source_run_artifacts(
                    "52565359934",
                    sha,
                    run_data,
                    artifacts_payload,
                    expected_digests=bad_pins,
                )

    def test_extract_verified_artifact_zip_enforces_digest_size_entries_and_sidecar(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            valid_zip = root / "valid.zip"
            size, digest = make_artifact_zip(valid_zip, version="1.57.0", target="x86_64-apple-darwin")
            extracted = rr.extract_verified_artifact_zip(
                valid_zip,
                root / "out_valid",
                expected_size=size,
                expected_digest=digest,
                version="1.57.0",
                target="x86_64-apple-darwin",
            )
            self.assertEqual(len(extracted), 2)

            # Tampered digest fails closed
            with self.assertRaisesRegex(rr.ReleaseError, "SHA-256 mismatch"):
                rr.extract_verified_artifact_zip(
                    valid_zip,
                    root / "out_bad_digest",
                    expected_size=size,
                    expected_digest="sha256:" + ("0" * 64),
                    version="1.57.0",
                    target="x86_64-apple-darwin",
                )

            # Corrupted inner sidecar fails closed
            bad_sidecar_zip = root / "bad_sidecar.zip"
            s2, d2 = make_artifact_zip(
                bad_sidecar_zip, version="1.57.0", target="x86_64-apple-darwin", corrupt_sidecar=True
            )
            with self.assertRaisesRegex(rr.ReleaseError, "SHA-256 mismatch"):
                rr.extract_verified_artifact_zip(
                    bad_sidecar_zip,
                    root / "out_bad_sidecar",
                    expected_size=s2,
                    expected_digest=d2,
                    version="1.57.0",
                    target="x86_64-apple-darwin",
                )

            # Extra unexpected / path traversal entry fails closed
            extra_zip = root / "extra.zip"
            s3, d3 = make_artifact_zip(
                extra_zip,
                version="1.57.0",
                target="x86_64-apple-darwin",
                extra_entry=("../evil.txt", b"nope"),
            )
            with self.assertRaisesRegex(rr.ReleaseError, "unexpected files"):
                rr.extract_verified_artifact_zip(
                    extra_zip,
                    root / "out_extra",
                    expected_size=s3,
                    expected_digest=d3,
                    version="1.57.0",
                    target="x86_64-apple-darwin",
                )

    def test_source_run_id_without_release_tag_fails_closed(self) -> None:
        with self.assertRaisesRegex(rr.ReleaseError, "requires release_tag"):
            rr.resolve_release_context(
                {
                    "EVENT_NAME": "workflow_dispatch",
                    "DRY_RUN": "true",
                    "INPUT_RELEASE_TAG": "",
                    "SOURCE_RUN_ID": "52565359934",
                    "GITHUB_REPOSITORY": "dallay/agentsync",
                    "GITHUB_REF": "refs/heads/main",
                    "GITHUB_SHA": "a" * 40,
                }
            )


class TestNoClobberUploadAndDryRunGuards(unittest.TestCase):
    def _populate_all_16_assets(self, directory: Path, version: str = "1.57.0") -> None:
        for spec in rr.TARGET_SPECS:
            archive_name = f"agentsync-{version}-{spec['target']}.{spec['archive']}"
            archive_path = directory / archive_name
            payload = f"binary-for-{spec['target']}".encode("utf-8")
            archive_path.write_bytes(payload)
            digest = hashlib.sha256(payload).hexdigest()
            (directory / f"{archive_name}.sha256").write_text(
                f"{digest}  {archive_name}\n", encoding="utf-8"
            )

    def test_uploads_all_16_when_release_has_zero_assets(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            art_dir = Path(tmp) / "artifacts"
            art_dir.mkdir()
            self._populate_all_16_assets(art_dir)
            to_upload, already = rr.plan_no_clobber_release_upload(
                art_dir,
                version="1.57.0",
                remote_asset_names=set(),
                download_remote_asset=lambda *_args: self.fail("should not download"),
            )
            self.assertEqual(len(to_upload), 16)
            self.assertEqual(already, [])

    def test_skips_identical_existing_assets_and_fails_on_conflict(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            art_dir = root / "artifacts"
            remote_dir = root / "remote"
            art_dir.mkdir()
            remote_dir.mkdir()
            self._populate_all_16_assets(art_dir)

            existing_archive = "agentsync-1.57.0-x86_64-apple-darwin.tar.gz"
            existing_sidecar = f"{existing_archive}.sha256"
            (remote_dir / existing_archive).write_bytes((art_dir / existing_archive).read_bytes())
            (remote_dir / existing_sidecar).write_bytes((art_dir / existing_sidecar).read_bytes())

            def fetch_remote(name: str, out_dir: Path) -> Path:
                dest = out_dir / name
                dest.write_bytes((remote_dir / name).read_bytes())
                return dest

            to_upload, already = rr.plan_no_clobber_release_upload(
                art_dir,
                version="1.57.0",
                remote_asset_names={existing_archive, existing_sidecar},
                download_remote_asset=fetch_remote,
            )
            self.assertEqual(len(to_upload), 14)
            self.assertEqual(already, [existing_archive, existing_sidecar])

            # Conflict on existing asset fails closed (never clobber)
            (remote_dir / existing_archive).write_bytes(b"different-existing-content")
            with self.assertRaisesRegex(rr.ReleaseError, "no-clobber"):
                rr.plan_no_clobber_release_upload(
                    art_dir,
                    version="1.57.0",
                    remote_asset_names={existing_archive, existing_sidecar},
                    download_remote_asset=fetch_remote,
                )

    def test_upload_command_refuses_dry_run(self) -> None:
        old_dry = os.environ.get("DRY_RUN")
        old_pub = os.environ.get("PUBLISH_REQUESTED")
        try:
            os.environ["DRY_RUN"] = "true"
            os.environ["PUBLISH_REQUESTED"] = "false"
            rc = rr.main(["upload-release-assets", "--tag", "v1.57.0", "--version", "1.57.0", "--artifact-dir", "."])
            self.assertEqual(rc, 1)
        finally:
            if old_dry is None:
                os.environ.pop("DRY_RUN", None)
            else:
                os.environ["DRY_RUN"] = old_dry
            if old_pub is None:
                os.environ.pop("PUBLISH_REQUESTED", None)
            else:
                os.environ["PUBLISH_REQUESTED"] = old_pub


class TestReleaseWorkflowInvariants(unittest.TestCase):
    def test_workflow_yaml_syntax_pinned_shas_and_guardrails(self) -> None:
        text = WORKFLOW_PATH.read_text(encoding="utf-8")

        # Validate YAML via PyYAML if installed, else ruby -ryaml
        try:
            import yaml  # type: ignore

            parsed = yaml.safe_load(text)
        except ModuleNotFoundError:
            raw_json = subprocess.check_output(
                ["ruby", "-ryaml", "-rjson", "-e", "puts JSON.generate(YAML.load_file(ARGV[0]))", str(WORKFLOW_PATH)],
                text=True,
            )
            parsed = json.loads(raw_json)

        self.assertEqual(parsed["permissions"], {"contents": read_val} if (read_val := "read") else {})
        self.assertIn("inputs.release_tag", parsed["concurrency"]["group"])
        self.assertIs(parsed["concurrency"]["cancel-in-progress"], False)

        jobs = parsed["jobs"]
        # No GitHub environments added
        for job_name, job in jobs.items():
            self.assertNotIn("environment", job, f"job {job_name} must not define an environment")
            runs_on = job.get("runs-on")
            self.assertIn(
                runs_on,
                {"ubuntu-latest", "macos-latest", "windows-latest", "${{ matrix.os }}"},
                f"unexpected runner for {job_name}: {runs_on}",
            )
            for step in job.get("steps", []):
                uses = step.get("uses")
                if uses:
                    self.assertRegex(
                        uses,
                        r"^[^@]+@[0-9a-f]{40}$",
                        f"third-party action must be pinned to a full 40-char SHA: {uses}",
                    )

        # Real execution smoke tests for both macOS targets (including fail-closed Rosetta)
        self.assertIn('uname -m', text)
        self.assertIn('arch -x86_64 "$bin" --version', text)
        self.assertIn('arch -x86_64 "$bin" --help', text)
        self.assertIn('"$bin" --version', text)
        self.assertIn('"$bin" --help', text)
        # Separate immutable macOS artifacts preserved
        self.assertIn("name: agentsync-aarch64-apple-darwin", text)
        self.assertIn("name: agentsync-x86_64-apple-darwin", text)
        # Checkout steps must never pass untrusted release_sha into actions/checkout ref
        publish_checkout_jobs = {
            "publish-npm-binaries",
            "publish-npm-base",
            "publish-crates",
            "publish-docker",
        }
        for job_name, job in jobs.items():
            for step in job.get("steps", []):
                uses = step.get("uses", "")
                if uses.startswith("actions/checkout@"):
                    expected_ref = "refs/heads/main" if job_name in publish_checkout_jobs else "${{ github.workflow_sha }}"
                    self.assertEqual(
                        step.get("with", {}).get("ref"),
                        expected_ref,
                        f"job {job_name} checkout must pin {expected_ref}",
                    )
        # Build and publish jobs must verify origin/main ancestry and HEAD == EXPECTED_SHA
        for job_name in ("build-binaries", *sorted(publish_checkout_jobs)):
            step_by_name = {step.get("name"): step for step in jobs[job_name].get("steps", [])}
            self.assertIn("Checkout verified release commit", step_by_name)
            run_script = step_by_name["Checkout verified release commit"].get("run", "")
            self.assertIn("git merge-base --is-ancestor", run_script)
            self.assertIn('git checkout --detach "$EXPECTED_SHA"', run_script)
            self.assertIn('test "$(git rev-parse HEAD)" = "$EXPECTED_SHA"', run_script)
        # No softprops/action-gh-release overwriting assets
        self.assertNotIn("softprops/action-gh-release", text)
        self.assertNotIn("--clobber", text)
        # Fail-closed release-summary
        summary_steps = jobs["release-summary"]["steps"]
        self.assertTrue(any("exit 1" in step.get("run", "") for step in summary_steps))


if __name__ == "__main__":
    unittest.main()
