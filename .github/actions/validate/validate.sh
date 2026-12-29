#!/usr/bin/env bash
set -euo pipefail

fail() {
    echo "::error::$1" >&2
    exit 1
}

[[ $RUNNER_OS == Linux && $RUNNER_ARCH == X64 ]] || fail "Expected a Linux x64 runner."
[[ $AS_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Expected an exact release version."
[[ $AS_AGENT =~ ^[a-zA-Z0-9_][a-zA-Z0-9_-]*$ ]] || fail "Invalid agent ID."
workspace=$(realpath "$GITHUB_WORKSPACE")
project=$(realpath "$workspace/$AS_PROJECT" 2>/dev/null) || fail "Invalid project path."
[[ -d $project && ( $project == "$workspace" || $project == "$workspace/"* ) ]] || fail "Project outside workspace."
tmp=$(mktemp -d "$RUNNER_TEMP/agentsync.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
if [[ -n $AS_ARCHIVE ]]; then
    [[ $AS_ARCHIVE == /* && -f $AS_ARCHIVE ]] || fail "Expected an absolute archive path."
    cp "$AS_ARCHIVE" cli.tgz 2>/dev/null || fail "Cannot read archive."
else
    curl -q --fail --silent --max-time 60 --max-filesize 104857600 \
        "https://registry.npmjs.org/@dallay/agentsync-linux-x64/-/agentsync-linux-x64-$AS_VERSION.tgz" \
        -o cli.tgz || fail "AgentSync package download failed."
fi
digest=$(openssl dgst -sha512 -binary cli.tgz | openssl base64 -A)
[[ -n $digest && "sha512-$digest" == "$AS_INTEGRITY" ]] || fail "AgentSync integrity mismatch."
tar -xzOf cli.tgz package/bin/agentsync > agentsync || fail "Missing AgentSync executable."
chmod 700 agentsync
version=$(./agentsync --version 2>/dev/null) || fail "Cannot run AgentSync."
[[ $version == "agentsync $AS_VERSION" ]] || fail "Unexpected AgentSync version."

# Keep raw diagnostics, paths and parse errors out of runner logs.
result=0
./agentsync inspect --project-root "$project" --agent "$AS_AGENT" --strict --json \
    > report.json 2> errors.log || result=$?
jq -es --arg agent "$AS_AGENT" '
    length == 1 and (.[0] |
    .scope == "agentsync-managed" and (.agent | ascii_downcase) == ($agent | ascii_downcase) and
    (.schema_version | IN(1,2,3,4)) and (.diagnostics | type == "array"))
' report.json >/dev/null 2>&1 || fail "Cannot inspect configuration. Check TOML and CLI compatibility."
jq -e 'all(.diagnostics[]; .code != "agent-not-configured" and .code != "disabled-agent")' \
    report.json >/dev/null || fail "Select a configured, enabled agent."
if (( result != 0 )); then
    jq -r '[.diagnostics[] | select(.severity == "error") | .code] | unique[] |
        select(IN("missing-source","destination-collision","mcp-name-collision","unsupported-target")) |
        "::error::AgentSync diagnostic: " + .' report.json
    exit "$result"
fi
jq -e '(.items | length) > 0 or (.mcp.enabled and (.mcp.servers | length) > 0)' \
    report.json >/dev/null || fail "No managed targets or MCP servers to inspect."
echo "AgentSync configuration passed inspection."
