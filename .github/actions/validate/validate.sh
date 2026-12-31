#!/usr/bin/env bash
set -euo pipefail

fail() {
    echo "::error::$1" >&2
    exit 1
}

export AGENTSYNC_NO_UPDATE_CHECK=1
AS_CHECKS=${AS_CHECKS:-none}
AS_FAIL_ON=${AS_FAIL_ON:-error}
AS_SARIF=${AS_SARIF:-false}
AS_OFFLINE=${AS_OFFLINE:-false}
[[ $AS_CHECKS =~ ^(none|(audit|plugins|status)(,(audit|plugins|status))*)$ ]] || fail "Invalid checks."
[[ $AS_FAIL_ON =~ ^(warning|error)$ ]] || fail "Invalid audit threshold."
[[ $AS_SARIF =~ ^(true|false)$ && $AS_OFFLINE =~ ^(true|false)$ ]] || fail "Expected boolean inputs."
[[ $AS_SARIF == false || $AS_CHECKS == *audit* ]] || fail "SARIF requires audit."
[[ $AS_OFFLINE == false || -n $AS_ARCHIVE ]] || fail "Offline mode requires an archive."
[[ $RUNNER_OS == Linux && $RUNNER_ARCH == X64 ]] || fail "Expected a Linux x64 runner."
[[ $AS_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Expected an exact release version."
[[ $AS_AGENT =~ ^[a-zA-Z0-9_][a-zA-Z0-9_-]*$ ]] || fail "Invalid agent ID."
workspace=$(realpath "$GITHUB_WORKSPACE")
project=$(realpath "$workspace/$AS_PROJECT" 2>/dev/null) || fail "Invalid project path."
[[ -d $project && ( $project == "$workspace" || $project == "$workspace/"* ) ]] || fail "Project outside workspace."
[[ -f $project/.agents/agentsync.toml || -f $project/agentsync.toml ]] || fail "No configuration in selected project."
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

if [[ $AS_CHECKS == *audit* ]]; then
    result=0
    ./agentsync audit --all --project-root "$project" --format json --fail-on "$AS_FAIL_ON" \
        > audit.json 2> errors.log || result=$?
    if (( result > 1 )); then
        echo "::error::AgentSync audit did not complete." >&2
        exit "$result"
    fi
    jq -es 'length == 1 and (.[0] | .schema_version == 2 and .status == "complete"
        and .scan_errors == [] and (.findings | type == "array")
        and all(.findings[]; .severity | IN("info","warning","error")))' \
        audit.json >/dev/null 2>&1 || fail "Incomplete or incompatible audit report."

    # Only emit fixed rule names and severities. Never copy free text or evidence.
    jq '[.findings[] | {
        rule: (.rule_id | if IN("fetch-and-execute","credential-literal","mcp-approval-pending","mcp-privilege")
            then . else "other" end),
        severity
    }] | group_by([.rule,.severity]) | map(.[0] + {count:length})' audit.json > groups.json
    jq -r '.[] | (if .severity == "info" then "notice" else .severity end) as $level |
        "::\($level)::AgentSync audit: \(.rule) (\(.count))"' groups.json
    if [[ $AS_SARIF == true ]]; then
        # Aggregate results at the project configuration rather than exporting skill paths.
        config=agentsync.toml
        if [[ -f $project/.agents/agentsync.toml ]]; then config=.agents/agentsync.toml; fi
        relative=${project#"$workspace"}
        jq --arg file "${relative#/}/$config" '
        ($file | split("/") | map(select(length > 0) | @uri) | join("/")) as $uri |
        {
            version:"2.1.0",
            runs:[{
                tool:{driver:{name:"AgentSync",rules:([.[].rule] | unique | map({id:.}))}},
                results:map({
                    ruleId:.rule,
                    level:(if .severity == "info" then "note" else .severity end),
                    locations:[{physicalLocation:{artifactLocation:{uri:$uri}}}],
                    message:{text:"AgentSync project audit: \(.rule) (\(.count))"}
                })
            }]
        }' groups.json > report.sarif
        report=$(mktemp "$RUNNER_TEMP/agentsync.XXXXXXXX.sarif")
        cp report.sarif "$report"
        echo "sarif-file=$report" >> "$GITHUB_OUTPUT"
    fi
    if (( result != 0 )); then exit "$result"; fi
fi

if [[ $AS_CHECKS == *plugins* ]]; then
    result=0
    ./agentsync plugin --project-root "$project" status --json > plugins.json 2> errors.log || result=$?
    if (( result != 0 )); then
        echo "::error::AgentSync plugin status failed. Check locks and local snapshots." >&2
        exit "$result"
    fi
    jq -es 'length == 1 and (.[0] | .status == "ok" and (.skills | type == "number")
        and (.servers | type == "array"))' plugins.json >/dev/null 2>&1 || fail "Invalid plugin status report."
fi

if [[ $AS_CHECKS == *status* ]]; then
    result=0
    ./agentsync status --project-root "$project" --json > status.json 2> errors.log || result=$?
    if (( result != 0 )); then
        echo "::error::AgentSync materialized status failed. Check managed destinations." >&2
        exit "$result"
    fi
    jq -es 'length == 1 and (.[0] | type == "array" and all(.[]; .issues == []))' \
        status.json >/dev/null 2>&1 || fail "Invalid materialized status report."
fi
