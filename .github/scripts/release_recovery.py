#!/usr/bin/env python3
"""Safe tag-scoped dry-run, partial-artifact recovery, and no-clobber release upload."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shlex
import stat
import subprocess
import sys
import tempfile
from urllib.parse import quote
import zipfile

CANONICAL_REPO = "dallay/agentsync"
CANONICAL_BRANCH_REF = "refs/heads/main"
RELEASE_WORKFLOW_PATH = ".github/workflows/release.yml"
TAG_PATTERN = re.compile(r"^v((0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*))$")
SHA_PATTERN = re.compile(r"^[0-9a-f]{40}$")
DIGEST_PATTERN = re.compile(r"^sha256:([0-9a-f]{64})$")
RUN_ID_PATTERN = re.compile(r"^[1-9][0-9]*$")

TARGET_SPECS: tuple[dict[str, str], ...] = (
    {"target": "x86_64-unknown-linux-gnu", "os": "ubuntu-latest", "archive": "tar.gz"},
    {"target": "x86_64-unknown-linux-musl", "os": "ubuntu-latest", "archive": "tar.gz"},
    {"target": "aarch64-unknown-linux-gnu", "os": "ubuntu-latest", "archive": "tar.gz"},
    {"target": "aarch64-unknown-linux-musl", "os": "ubuntu-latest", "archive": "tar.gz"},
    {"target": "aarch64-apple-darwin", "os": "macos-latest", "archive": "tar.gz"},
    {"target": "x86_64-apple-darwin", "os": "macos-latest", "archive": "tar.gz"},
    {"target": "x86_64-pc-windows-msvc", "os": "windows-latest", "archive": "zip"},
    {"target": "aarch64-pc-windows-msvc", "os": "windows-latest", "archive": "zip"},
)
TARGET_BY_NAME: dict[str, dict[str, str]] = {spec["target"]: spec for spec in TARGET_SPECS}
ALL_TARGETS: tuple[str, ...] = tuple(spec["target"] for spec in TARGET_SPECS)
MACOS_TARGETS: tuple[str, ...] = ("aarch64-apple-darwin", "x86_64-apple-darwin")


class ReleaseError(RuntimeError):
    """Fail-closed error for release validation, recovery, or upload."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ReleaseError(message)


def parse_bool(value: str | None) -> bool:
    return (value or "").strip().lower() == "true"


def run_cmd(command: list[str], *, cwd: Path | None = None, stdout_file=None) -> str:
    result = subprocess.run(
        command,
        cwd=str(cwd) if cwd else None,
        stdout=stdout_file if stdout_file is not None else subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=stdout_file is None,
        check=False,
        timeout=180,
    )
    if result.returncode != 0:
        stderr = result.stderr if isinstance(result.stderr, str) else result.stderr.decode("utf-8", "replace")
        stdout = result.stdout if isinstance(result.stdout, str) else ""
        detail = stderr.strip() or stdout.strip()
        raise ReleaseError(f"command failed ({result.returncode}): {' '.join(command)}: {detail}")
    return result.stdout if stdout_file is None else ""


def gh_api_json(endpoint: str, *, repo: str = CANONICAL_REPO) -> dict:
    raw = run_cmd(["gh", "api", "--method", "GET", f"repos/{repo}/{endpoint}"])
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as error:
        raise ReleaseError(f"invalid JSON from gh api {endpoint}: {error}") from error
    require(isinstance(data, dict), f"unexpected JSON payload from gh api {endpoint}")
    return data


def gh_api_download(endpoint: str, destination: Path, *, repo: str = CANONICAL_REPO) -> None:
    with destination.open("xb") as stream:
        run_cmd(["gh", "api", "--method", "GET", f"repos/{repo}/{endpoint}"], stdout_file=stream)


def sha256_file(path: Path) -> str:
    checksum = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            checksum.update(chunk)
    return checksum.hexdigest()


def parse_checksum_sidecar(sidecar_path: Path, expected_archive_name: str) -> str:
    contents = sidecar_path.read_text(encoding="utf-8").strip()
    match = re.fullmatch(r"([0-9a-fA-F]{64})(?:[ \t]+\*?([^\r\n]+))?", contents)
    require(match is not None, f"invalid SHA-256 sidecar: {sidecar_path.name}")
    filename = match.group(2)
    if filename:
        require(
            Path(filename.strip()).name == expected_archive_name,
            f"checksum sidecar {sidecar_path.name} references unexpected archive: {filename.strip()}",
        )
    return match.group(1).lower()


def verify_archive_checksum(archive_path: Path, sidecar_path: Path) -> str:
    expected = parse_checksum_sidecar(sidecar_path, archive_path.name)
    actual = sha256_file(archive_path)
    require(expected == actual, f"SHA-256 mismatch for {archive_path.name}: expected {expected}, got {actual}")
    return actual


def parse_cargo_package_version(cargo_toml_text: str) -> str:
    in_package = False
    for raw_line in cargo_toml_text.splitlines():
        line = raw_line.strip()
        if line.startswith("["):
            in_package = line == "[package]"
            continue
        if in_package:
            match = re.match(r'^version\s*=\s*"([^"]+)"', line)
            if match:
                return match.group(1)
    raise ReleaseError("could not find [package] version in Cargo.toml")


def validate_release_tag(tag: str) -> str:
    match = TAG_PATTERN.fullmatch(tag)
    require(
        match is not None,
        f"invalid release_tag '{tag}': expected vX.Y.Z matching {TAG_PATTERN.pattern}",
    )
    return match.group(1)


def sanitize_identifier(value: str, pattern: re.Pattern[str], label: str) -> str:
    require(pattern.fullmatch(value) is not None, f"invalid {label}: {value}")
    quoted = shlex.quote(value)
    require(quoted == value, f"unsafe {label}: {value}")
    return quoted


def sanitize_release_tag(tag: str) -> tuple[str, str]:
    version = validate_release_tag(tag)
    safe_tag = shlex.quote(tag)
    require(safe_tag == tag, f"unsafe release_tag: {tag}")
    safe_version = shlex.quote(version)
    require(safe_version == version, f"unsafe release version: {version}")
    return safe_tag, safe_version


def validate_release_metadata(release: dict, tag: str) -> str | None:
    require(release.get("tag_name") == tag, f"GitHub Release tag_name mismatch for {tag}")
    require(release.get("draft") is False, f"GitHub Release {tag} is a draft")
    require(release.get("prerelease") is False, f"GitHub Release {tag} is a prerelease")
    published_at = release.get("published_at")
    require(
        isinstance(published_at, str) and len(published_at.strip()) > 0,
        f"GitHub Release {tag} is not published",
    )
    recorded = release.get("target_commitish") or ""
    if isinstance(recorded, str) and SHA_PATTERN.fullmatch(recorded):
        return recorded
    return None


def resolve_verified_tag(
    tag: str,
    *,
    repo_dir: Path | None = None,
    fetch_release=None,
) -> dict[str, str]:
    safe_tag, version = sanitize_release_tag(tag)
    encoded_tag = quote(safe_tag, safe="")
    release = (
        fetch_release(safe_tag)
        if fetch_release is not None
        else gh_api_json(f"releases/tags/{encoded_tag}")
    )
    recorded_sha = validate_release_metadata(release, safe_tag)

    sha = run_cmd(["git", "rev-parse", "--verify", f"refs/tags/{safe_tag}^{{commit}}"], cwd=repo_dir).strip()
    safe_sha = sanitize_identifier(sha, SHA_PATTERN, "resolved tag commit SHA")
    if recorded_sha is not None:
        require(
            recorded_sha == safe_sha,
            f"release target_commitish ({recorded_sha}) does not match tag commit ({safe_sha})",
        )

    try:
        run_cmd(["git", "merge-base", "--is-ancestor", safe_sha, "refs/remotes/origin/main"], cwd=repo_dir)
    except ReleaseError as error:
        raise ReleaseError(f"release commit {safe_sha} for {safe_tag} is not reachable from origin/main") from error

    cargo_toml = run_cmd(["git", "show", f"{safe_sha}:Cargo.toml"], cwd=repo_dir)
    manifest_version = parse_cargo_package_version(cargo_toml)
    require(
        manifest_version == version,
        f"tag version ({version}) does not match Cargo.toml version ({manifest_version}) at {safe_sha}",
    )
    return {"tag": safe_tag, "version": version, "sha": safe_sha}


def parse_expected_digests(raw: str) -> dict[str, str]:
    text = (raw or "").strip()
    if not text:
        return {}
    digests: dict[str, str] = {}
    if text.startswith("{"):
        try:
            parsed = json.loads(text)
        except json.JSONDecodeError as error:
            raise ReleaseError(f"invalid expected_artifact_digests JSON: {error}") from error
        require(isinstance(parsed, dict), "expected_artifact_digests JSON must be an object")
        for key, value in parsed.items():
            require(isinstance(key, str) and isinstance(value, str), "expected_artifact_digests entries must be strings")
            digests[key.strip()] = value.strip().lower()
    else:
        for line in text.splitlines():
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            require("=" in stripped, f"invalid expected_artifact_digests line (expected name=sha256:...): {stripped}")
            name, value = stripped.split("=", 1)
            digests[name.strip()] = value.strip().lower()

    for name, value in digests.items():
        require(
            name.startswith("agentsync-") and name[len("agentsync-"):] in TARGET_BY_NAME,
            f"unknown artifact name in expected_artifact_digests: {name}",
        )
        require(
            DIGEST_PATTERN.fullmatch(value) is not None,
            f"invalid digest for {name} (expected sha256:<64-hex>): {value}",
        )
    return digests


def validate_source_run_artifacts(
    run_id: str,
    expected_sha: str,
    run_data: dict,
    artifacts_payload: dict,
    *,
    expected_digests: dict[str, str] | None = None,
    canonical_repo: str = CANONICAL_REPO,
) -> dict[str, dict]:
    require(RUN_ID_PATTERN.fullmatch(run_id) is not None, f"invalid source_run_id: {run_id}")
    require(str(run_data.get("id")) == run_id, "source run ID mismatch")
    require(run_data.get("path") == RELEASE_WORKFLOW_PATH, f"source run must be {RELEASE_WORKFLOW_PATH}")
    require(run_data.get("status") == "completed", "source run must be completed")
    require(
        run_data.get("repository", {}).get("full_name") == canonical_repo
        and run_data.get("head_repository", {}).get("full_name") == canonical_repo,
        f"source run must belong to {canonical_repo}",
    )
    require(
        run_data.get("head_sha") == expected_sha,
        f"source run head_sha ({run_data.get('head_sha')}) does not match verified tag SHA ({expected_sha})",
    )

    artifacts = artifacts_payload.get("artifacts")
    require(isinstance(artifacts, list), "source run artifacts payload missing artifacts list")
    total_count = artifacts_payload.get("total_count")
    if isinstance(total_count, int):
        require(total_count == len(artifacts), "incomplete source run artifact inventory")

    reusable: dict[str, dict] = {}
    for artifact in artifacts:
        name = artifact.get("name")
        if not isinstance(name, str) or not name.startswith("agentsync-"):
            continue
        target = name[len("agentsync-"):]
        if target not in TARGET_BY_NAME:
            continue
        require(target not in reusable, f"duplicate artifact in source run for target: {target}")
        require(artifact.get("expired") is False, f"source artifact is expired: {name}")
        artifact_id = artifact.get("id")
        size = artifact.get("size_in_bytes")
        digest = artifact.get("digest")
        require(isinstance(artifact_id, int) and artifact_id > 0, f"invalid artifact id for {name}")
        require(isinstance(size, int) and size > 0, f"invalid artifact size for {name}")
        require(
            isinstance(digest, str) and DIGEST_PATTERN.fullmatch(digest.lower()) is not None,
            f"missing or invalid SHA-256 digest for source artifact {name}",
        )
        normalized_digest = digest.lower()
        reusable[target] = {
            "id": artifact_id,
            "name": name,
            "target": target,
            "size_in_bytes": size,
            "digest": normalized_digest,
        }

    require(len(reusable) > 0, f"source run {run_id} has no reusable agentsync-* target artifacts")

    if expected_digests:
        for artifact_name, expected_digest in expected_digests.items():
            target = artifact_name[len("agentsync-"):]
            require(
                target in reusable,
                f"expected pinned artifact {artifact_name} not found in source run {run_id}",
            )
            actual_digest = reusable[target]["digest"]
            require(
                actual_digest == expected_digest,
                f"digest mismatch for {artifact_name}: expected {expected_digest}, got {actual_digest}",
            )

    return reusable


def build_matrix_for_targets(targets: list[str]) -> list[dict[str, str]]:
    target_set = set(targets)
    unknown = target_set - set(ALL_TARGETS)
    require(not unknown, f"unknown build target(s): {', '.join(sorted(unknown))}")

    matrix: list[dict[str, str]] = []
    macos_selected: list[str] = []
    for spec in TARGET_SPECS:
        target = spec["target"]
        if target not in target_set:
            continue
        if spec["os"] == "macos-latest":
            macos_selected.append(target)
        else:
            matrix.append(
                {
                    "name": target,
                    "target": target,
                    "targets": target,
                    "os": spec["os"],
                    "archive": spec["archive"],
                }
            )

    if macos_selected:
        macos_name = (
            "macos-arm64+x64"
            if len(macos_selected) == len(MACOS_TARGETS)
            else macos_selected[0]
        )
        matrix.append(
            {
                "name": macos_name,
                "target": macos_selected[0],
                "targets": ",".join(macos_selected),
                "os": "macos-latest",
                "archive": "tar.gz",
            }
        )

    return matrix


def extract_verified_artifact_zip(
    archive_zip: Path,
    dest_dir: Path,
    *,
    expected_size: int,
    expected_digest: str,
    version: str,
    target: str,
) -> list[Path]:
    require(archive_zip.stat().st_size == expected_size, f"artifact size mismatch for {target}")
    match = DIGEST_PATTERN.fullmatch(expected_digest.lower())
    require(match is not None, f"invalid expected digest for {target}: {expected_digest}")
    expected_hex = match.group(1)
    actual_hex = sha256_file(archive_zip)
    require(
        actual_hex == expected_hex,
        f"artifact zip SHA-256 mismatch for {target}: expected {expected_hex}, got {actual_hex}",
    )

    ext = TARGET_BY_NAME[target]["archive"]
    expected_archive_name = f"agentsync-{version}-{target}.{ext}"
    expected_sidecar_name = f"{expected_archive_name}.sha256"
    expected_names = {expected_archive_name, expected_sidecar_name}

    dest_dir.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive_zip) as zipped:
        entries = zipped.infolist()
        names = [entry.filename for entry in entries]
        require(
            len(entries) == len(expected_names) and set(names) == expected_names,
            f"unexpected files in artifact {target}: {sorted(names)}",
        )
        for entry in entries:
            member = PurePosixPath(entry.filename)
            require(
                not entry.is_dir()
                and not member.is_absolute()
                and ".." not in member.parts
                and len(member.parts) == 1
                and stat.S_IFMT(entry.external_attr >> 16) in (0, stat.S_IFREG),
                f"unsafe or non-regular entry in artifact {target}: {entry.filename}",
            )
            (dest_dir / member.name).write_bytes(zipped.read(entry))

    archive_file = dest_dir / expected_archive_name
    sidecar_file = dest_dir / expected_sidecar_name
    verify_archive_checksum(archive_file, sidecar_file)
    return [archive_file, sidecar_file]


def resolve_release_context(
    env: dict[str, str],
    *,
    repo_dir: Path | None = None,
    fetch_release=None,
    fetch_run=None,
    fetch_artifacts=None,
) -> dict[str, str]:
    event_name = env.get("EVENT_NAME", "")
    dry_run = parse_bool(env.get("DRY_RUN"))
    input_release_tag = (env.get("INPUT_RELEASE_TAG") or "").strip()
    source_run_id = (env.get("SOURCE_RUN_ID") or "").strip()
    expected_digests_raw = env.get("EXPECTED_ARTIFACT_DIGESTS") or ""
    repository = env.get("GITHUB_REPOSITORY", "")
    git_ref = env.get("GITHUB_REF", "")
    github_sha = env.get("GITHUB_SHA", "")

    if source_run_id:
        require(bool(input_release_tag), "source_run_id requires release_tag to be set")

    if event_name == "workflow_dispatch" and not input_release_tag:
        if dry_run:
            matrix = build_matrix_for_targets(list(ALL_TARGETS))
            return {
                "new_release_created": "false",
                "pipeline_requested": "true",
                "publish_requested": "false",
                "release_version": "dry-run",
                "release_git_tag": github_sha,
                "release_sha": github_sha,
                "source_run_id": "",
                "reused_targets": "[]",
                "has_reused_targets": "false",
                "missing_targets": json.dumps(list(ALL_TARGETS)),
                "has_missing_targets": "true",
                "build_matrix": json.dumps(matrix),
            }
        require(
            repository == CANONICAL_REPO and git_ref == CANONICAL_BRANCH_REF,
            "non-dry-run release dispatch is restricted to refs/heads/main in dallay/agentsync",
        )

    if event_name == "push" or (event_name == "workflow_dispatch" and not input_release_tag):
        created = parse_bool(env.get("RP_RELEASE_CREATED"))
        if not created:
            return {
                "new_release_created": "false",
                "pipeline_requested": "false",
                "publish_requested": "false",
                "release_version": "",
                "release_git_tag": "",
                "release_sha": "",
                "source_run_id": "",
                "reused_targets": "[]",
                "has_reused_targets": "false",
                "missing_targets": "[]",
                "has_missing_targets": "false",
                "build_matrix": "[]",
            }
        version = (env.get("RP_VERSION") or "").strip()
        tag = (env.get("RP_TAG_NAME") or "").strip()
        sha = (env.get("RP_SHA") or "").strip()
        require(bool(version) and bool(tag), "release-please outputs are incomplete")
        safe_tag, expected_version = sanitize_release_tag(tag)
        require(
            version == expected_version,
            f"release-please version ({version}) does not match tag ({safe_tag})",
        )
        if not sha:
            sha = run_cmd(["git", "rev-parse", "--verify", f"refs/tags/{safe_tag}^{{commit}}"], cwd=repo_dir).strip()
        if not sha:
            sha = github_sha
        safe_sha = sanitize_identifier(sha, SHA_PATTERN, "release SHA")
        matrix = build_matrix_for_targets(list(ALL_TARGETS))
        return {
            "new_release_created": "true",
            "pipeline_requested": "true",
            "publish_requested": "true",
            "release_version": expected_version,
            "release_git_tag": safe_tag,
            "release_sha": safe_sha,
            "source_run_id": "",
            "reused_targets": "[]",
            "has_reused_targets": "false",
            "missing_targets": json.dumps(list(ALL_TARGETS)),
            "has_missing_targets": "true",
            "build_matrix": json.dumps(matrix),
        }

    require(event_name == "workflow_dispatch", f"unsupported event for tag resolution: {event_name}")
    publish_requested = not dry_run
    if publish_requested:
        require(
            repository == CANONICAL_REPO and git_ref == CANONICAL_BRANCH_REF,
            "non-dry-run tag recovery is restricted to refs/heads/main in dallay/agentsync",
        )

    verified = resolve_verified_tag(input_release_tag, repo_dir=repo_dir, fetch_release=fetch_release)
    reused_targets: list[str] = []
    missing_targets: list[str] = list(ALL_TARGETS)

    safe_source_run_id = ""
    if source_run_id:
        safe_source_run_id = sanitize_identifier(source_run_id, RUN_ID_PATTERN, "source_run_id")
        expected_digests = parse_expected_digests(expected_digests_raw)
        run_data = (
            fetch_run(safe_source_run_id)
            if fetch_run is not None
            else gh_api_json(f"actions/runs/{safe_source_run_id}")
        )
        artifacts_payload = (
            fetch_artifacts(safe_source_run_id)
            if fetch_artifacts is not None
            else gh_api_json(f"actions/runs/{safe_source_run_id}/artifacts?per_page=100")
        )
        reusable = validate_source_run_artifacts(
            safe_source_run_id,
            verified["sha"],
            run_data,
            artifacts_payload,
            expected_digests=expected_digests,
        )
        reused_targets = [target for target in ALL_TARGETS if target in reusable]
        missing_targets = [target for target in ALL_TARGETS if target not in reusable]

    matrix = build_matrix_for_targets(missing_targets)
    return {
        "new_release_created": "true",
        "pipeline_requested": "true",
        "publish_requested": "true" if publish_requested else "false",
        "release_version": verified["version"],
        "release_git_tag": verified["tag"],
        "release_sha": verified["sha"],
        "source_run_id": safe_source_run_id,
        "reused_targets": json.dumps(reused_targets),
        "has_reused_targets": "true" if reused_targets else "false",
        "missing_targets": json.dumps(missing_targets),
        "has_missing_targets": "true" if missing_targets else "false",
        "build_matrix": json.dumps(matrix),
    }


def plan_no_clobber_release_upload(
    artifact_dir: Path,
    *,
    version: str,
    remote_asset_names: set[str],
    download_remote_asset,
) -> tuple[list[Path], list[str]]:
    expected_files: list[tuple[Path, Path]] = []
    for spec in TARGET_SPECS:
        archive_name = f"agentsync-{version}-{spec['target']}.{spec['archive']}"
        archive_path = artifact_dir / archive_name
        sidecar_path = artifact_dir / f"{archive_name}.sha256"
        require(archive_path.is_file(), f"missing release archive: {archive_name}")
        require(sidecar_path.is_file(), f"missing release checksum sidecar: {sidecar_path.name}")
        verify_archive_checksum(archive_path, sidecar_path)
        expected_files.append((archive_path, sidecar_path))

    to_upload: list[Path] = []
    already_present: list[str] = []

    with tempfile.TemporaryDirectory(prefix="agentsync-release-verify-") as temp_root:
        verify_dir = Path(temp_root)
        for archive_path, sidecar_path in expected_files:
            archive_exists = archive_path.name in remote_asset_names
            sidecar_exists = sidecar_path.name in remote_asset_names

            if not archive_exists and not sidecar_exists:
                to_upload.extend([archive_path, sidecar_path])
                continue

            require(
                archive_exists,
                f"release asset conflict: checksum sidecar {sidecar_path.name} exists without {archive_path.name}",
            )
            existing_archive = download_remote_asset(archive_path.name, verify_dir)
            local_digest = sha256_file(archive_path)
            remote_digest = sha256_file(existing_archive)
            require(
                remote_digest == local_digest,
                f"release asset conflict (no-clobber): existing {archive_path.name} digest "
                f"({remote_digest}) differs from candidate ({local_digest})",
            )
            already_present.append(archive_path.name)

            if sidecar_exists:
                existing_sidecar = download_remote_asset(sidecar_path.name, verify_dir)
                verify_archive_checksum(existing_archive, existing_sidecar)
                already_present.append(sidecar_path.name)
            else:
                to_upload.append(sidecar_path)

    return to_upload, already_present


def write_github_outputs(outputs: dict[str, str], output_file: Path | None) -> None:
    if output_file is None:
        print(json.dumps(outputs, indent=2, sort_keys=True))
        return
    with output_file.open("a", encoding="utf-8") as stream:
        for key, value in outputs.items():
            require("\n" not in value and "\r" not in value, f"multiline output not allowed for {key}")
            stream.write(f"{key}={value}\n")


def cmd_resolve(_args: argparse.Namespace) -> None:
    outputs = resolve_release_context(dict(os.environ))
    github_output = os.environ.get("GITHUB_OUTPUT")
    write_github_outputs(outputs, Path(github_output) if github_output else None)


def cmd_recover(args: argparse.Namespace) -> None:
    run_id = sanitize_identifier(args.source_run_id.strip(), RUN_ID_PATTERN, "source_run_id")
    release_sha = sanitize_identifier(args.release_sha.strip(), SHA_PATTERN, "release_sha")
    version = args.release_version.strip()
    expected_digests = parse_expected_digests(os.environ.get("EXPECTED_ARTIFACT_DIGESTS", ""))

    run_data = gh_api_json(f"actions/runs/{run_id}")
    artifacts_payload = gh_api_json(f"actions/runs/{run_id}/artifacts?per_page=100")
    reusable = validate_source_run_artifacts(
        run_id,
        release_sha,
        run_data,
        artifacts_payload,
        expected_digests=expected_digests,
    )

    output_root = Path(args.output_dir)
    output_root.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="agentsync-recover-zips-") as temp_root:
        temp_dir = Path(temp_root)
        for target in sorted(reusable):
            meta = reusable[target]
            artifact_id = sanitize_identifier(str(meta["id"]), RUN_ID_PATTERN, "artifact id")
            zip_path = temp_dir / f"{meta['name']}.zip"
            gh_api_download(f"actions/artifacts/{artifact_id}/zip", zip_path)
            extract_verified_artifact_zip(
                zip_path,
                output_root / target,
                expected_size=meta["size_in_bytes"],
                expected_digest=meta["digest"],
                version=version,
                target=target,
            )
            print(f"Verified recovered artifact {meta['name']} (id={meta['id']}, {meta['digest']})")


def cmd_upload_release_assets(args: argparse.Namespace) -> None:
    require(not parse_bool(os.environ.get("DRY_RUN")), "refusing to upload GitHub Release assets during dry_run")
    require(
        parse_bool(os.environ.get("PUBLISH_REQUESTED")),
        "refusing to upload GitHub Release assets when publish_requested is not true",
    )

    safe_tag, version = sanitize_release_tag(args.tag.strip())
    require(version == args.version.strip(), f"version ({args.version}) does not match tag ({safe_tag})")
    encoded_tag = quote(safe_tag, safe="")
    release = gh_api_json(f"releases/tags/{encoded_tag}")
    validate_release_metadata(release, safe_tag)
    assets = release.get("assets")
    require(isinstance(assets, list), "GitHub Release response missing assets list")
    remote_names = {asset["name"] for asset in assets if isinstance(asset, dict) and isinstance(asset.get("name"), str)}

    def download_remote(name: str, directory: Path) -> Path:
        safe_name = shlex.quote(name)
        require(safe_name == name, f"unsafe release asset name: {name}")
        run_cmd(
            [
                "gh",
                "release",
                "download",
                safe_tag,
                "--repo",
                CANONICAL_REPO,
                "--dir",
                str(directory),
                "--pattern",
                safe_name,
            ]
        )
        downloaded = directory / name
        require(downloaded.is_file(), f"failed to download existing release asset: {name}")
        return downloaded

    to_upload, already_present = plan_no_clobber_release_upload(
        Path(args.artifact_dir),
        version=version,
        remote_asset_names=remote_names,
        download_remote_asset=download_remote,
    )

    if already_present:
        print(f"Verified {len(already_present)} existing release asset(s) without overwriting: {', '.join(already_present)}")

    if not to_upload:
        print(f"All 16 release assets for {safe_tag} are already present and verified; nothing to upload.")
        return

    print(f"Uploading {len(to_upload)} missing release asset(s) to {safe_tag} (no-clobber)...")
    run_cmd(
        ["gh", "release", "upload", safe_tag, "--repo", CANONICAL_REPO, *[str(path) for path in to_upload]]
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)

    resolve_parser = subparsers.add_parser("resolve", help="Resolve release/recovery context and build matrix")
    resolve_parser.set_defaults(func=cmd_resolve)

    recover_parser = subparsers.add_parser("recover", help="Download and verify original artifacts from a prior run")
    recover_parser.add_argument("--source-run-id", required=True)
    recover_parser.add_argument("--release-sha", required=True)
    recover_parser.add_argument("--release-version", required=True)
    recover_parser.add_argument("--output-dir", required=True)
    recover_parser.set_defaults(func=cmd_recover)

    upload_parser = subparsers.add_parser("upload-release-assets", help="Upload missing GitHub Release assets without clobbering")
    upload_parser.add_argument("--tag", required=True)
    upload_parser.add_argument("--version", required=True)
    upload_parser.add_argument("--artifact-dir", required=True)
    upload_parser.set_defaults(func=cmd_upload_release_assets)

    args = parser.parse_args(argv)
    try:
        args.func(args)
    except ReleaseError as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
