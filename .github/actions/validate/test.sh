#!/usr/bin/env bash
# Run with a trusted package archive, exact version and SHA-512 SRI.
set -euo pipefail
script=$(realpath "$(dirname "$0")/validate.sh")
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
export GITHUB_WORKSPACE="$root/work" RUNNER_TEMP="$root" RUNNER_OS=Linux RUNNER_ARCH=X64
export AS_PROJECT="example project" AS_AGENT=opencode AS_ARCHIVE="$1" AS_VERSION="$2" AS_INTEGRITY="$3"
project="$GITHUB_WORKSPACE/$AS_PROJECT"
mkdir -p "$project/.agents"
config="$project/.agents/agentsync.toml"
cat > "$config" <<'TOML'
source_dir = "."
[agents.opencode]
enabled = true
[agents.opencode.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
TOML
echo instructions > "$project/.agents/AGENTS.md"
cp -R "$project" "$root/before"
bash "$script"
diff -r "$root/before" "$project"
[[ ! -L "$project/AGENTS.md" ]]

reject() {
    if bash "$script" > "$root/log" 2>&1; then
        echo "Unexpected success for $1" >&2
        exit 1
    fi
    grep -Fq "$1" "$root/log"
    if grep -Fq CANARY "$root/log"; then exit 1; fi
}
AS_AGENT=codex reject "No managed targets"
AS_AGENT=unknown reject "configured, enabled"
sed 's/enabled = true/enabled = false/' "$root/before/.agents/agentsync.toml" > "$config"
reject "configured, enabled"
cp "$root/before/.agents/agentsync.toml" "$config"
AS_INTEGRITY=invalid reject "integrity mismatch"
AS_PROJECT=.. reject "outside workspace"
AS_VERSION=latest reject "exact release"
mv "$project/.agents/AGENTS.md" "$root/source"
reject "missing-source"
echo 'bad = "CANARY' > "$config"
reject "Cannot inspect"
echo "Validation fixtures passed."
