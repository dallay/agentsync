const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { after, before, describe, it } = require("node:test");

const PACKAGE_ROOT = path.resolve(__dirname, "..");
const INDEX_PATH = path.join(PACKAGE_ROOT, "lib", "index.js");
const CLI_PATH = path.join(PACKAGE_ROOT, "lib", "cli.js");

const PLATFORMS = {
	"darwin-x64": "@dallay/agentsync-darwin-x64",
	"darwin-arm64": "@dallay/agentsync-darwin-arm64",
	"linux-x64": "@dallay/agentsync-linux-x64",
	"linux-arm64": "@dallay/agentsync-linux-arm64",
	"win32-x64": "@dallay/agentsync-windows-x64",
	"win32-arm64": "@dallay/agentsync-windows-arm64",
	"cygwin-x64": "@dallay/agentsync-windows-x64",
	"cygwin-arm64": "@dallay/agentsync-windows-arm64",
};

const platformKey = `${process.platform}-${process.arch}`;
const platformPackage = PLATFORMS[platformKey];
const isWindows = process.platform === "win32" || process.platform === "cygwin";

function createMockPlatformBinary(baseDir, scriptBody) {
	const pkgDir = path.join(baseDir, ...platformPackage.split("/"));
	const binDir = path.join(pkgDir, "bin");
	fs.mkdirSync(binDir, { recursive: true });
	fs.writeFileSync(
		path.join(pkgDir, "package.json"),
		JSON.stringify({ name: platformPackage, version: "0.0.0-test" }),
	);

	const binaryName = isWindows ? "agentsync.exe" : "agentsync";
	const binaryPath = path.join(binDir, binaryName);
	fs.writeFileSync(binaryPath, `#!/usr/bin/env node\n${scriptBody}\n`);
	fs.chmodSync(binaryPath, 0o755);
	return binaryPath;
}

function runNodeScript(code, extraEnv = {}) {
	return spawnSync(process.execPath, ["-e", code], {
		encoding: "utf8",
		env: { ...process.env, ...extraEnv },
	});
}

describe("@dallay/agentsync programmatic and CLI entry points", () => {
	let tempRoot;

	before(() => {
		tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "agentsync-npm-test-"));
	});

	after(() => {
		fs.rmSync(tempRoot, { recursive: true, force: true });
	});

	it("exports main, getExePath, and AgentSyncError without exiting on require", () => {
		const pkg = require(INDEX_PATH);
		assert.equal(typeof pkg.main, "function");
		assert.equal(typeof pkg.getExePath, "function");
		assert.equal(typeof pkg.AgentSyncError, "function");
	});

	it("builds lib/cli.js with a node shebang and executable permissions", () => {
		const content = fs.readFileSync(CLI_PATH, "utf8");
		assert.ok(content.startsWith("#!/usr/bin/env node\n"));

		if (!isWindows) {
			const stat = fs.statSync(CLI_PATH);
			assert.notEqual(stat.mode & 0o111, 0, "lib/cli.js should be executable");
		}
	});

	it("resolves main(['--help']) and forwards args and env", {
		skip: isWindows || !platformPackage,
	}, () => {
		const mockDir = fs.mkdtempSync(path.join(tempRoot, "help-"));
		createMockPlatformBinary(
			mockDir,
			`
			if (process.argv.slice(2).join(" ") === "--help") {
				process.stdout.write("MOCK_HELP:" + (process.env.AGENTSYNC_TEST_VAR || ""));
				process.exit(0);
			}
			process.exit(99);
			`,
		);

		const result = runNodeScript(
			`
			const { main } = require(${JSON.stringify(INDEX_PATH)});
			main(["--help"]).then(
				() => { process.stdout.write(":RESOLVED"); },
				(err) => { process.stderr.write(String(err)); process.exit(1); }
			);
			`,
			{ NODE_PATH: mockDir, AGENTSYNC_TEST_VAR: "forwarded" },
		);

		assert.equal(result.status, 0, result.stderr);
		assert.equal(result.stdout, "MOCK_HELP:forwarded:RESOLVED");
	});

	it("rejects cleanly with AgentSyncError on non-zero exit code", {
		skip: isWindows || !platformPackage,
	}, () => {
		const mockDir = fs.mkdtempSync(path.join(tempRoot, "nonzero-"));
		createMockPlatformBinary(mockDir, "process.exit(7);");

		const result = runNodeScript(
			`
			const assert = require("node:assert/strict");
			const { AgentSyncError, main } = require(${JSON.stringify(INDEX_PATH)});
			main(["status"]).then(
				() => { process.exit(99); },
				(err) => {
					assert.ok(err instanceof Error);
					assert.ok(err instanceof AgentSyncError);
					assert.equal(err.exitCode, 7);
					assert.equal(err.signal, null);
					process.stdout.write("REJECTED_WITH_7");
				}
			);
			`,
			{ NODE_PATH: mockDir },
		);

		assert.equal(result.status, 0, result.stderr);
		assert.equal(result.stdout, "REJECTED_WITH_7");
	});

	it("rejects cleanly when the binary is terminated by a signal", {
		skip: isWindows || !platformPackage,
	}, () => {
		const mockDir = fs.mkdtempSync(path.join(tempRoot, "signal-"));
		createMockPlatformBinary(mockDir, 'process.kill(process.pid, "SIGTERM");');

		const result = runNodeScript(
			`
			const assert = require("node:assert/strict");
			const { AgentSyncError, main } = require(${JSON.stringify(INDEX_PATH)});
			main([]).then(
				() => { process.exit(99); },
				(err) => {
					assert.ok(err instanceof AgentSyncError);
					assert.equal(err.exitCode, 1);
					assert.equal(err.signal, "SIGTERM");
					assert.match(err.message, /SIGTERM/);
					process.stdout.write("REJECTED_BY_SIGNAL");
				}
			);
			`,
			{ NODE_PATH: mockDir },
		);

		assert.equal(result.status, 0, result.stderr);
		assert.equal(result.stdout, "REJECTED_BY_SIGNAL");
	});

	it("rejects cleanly with AgentSyncError when spawning the binary fails", {
		skip: isWindows || !platformPackage,
	}, () => {
		const mockDir = fs.mkdtempSync(path.join(tempRoot, "spawn-err-"));
		const binaryPath = createMockPlatformBinary(mockDir, "process.exit(0);");
		fs.chmodSync(binaryPath, 0o644);

		const result = runNodeScript(
			`
			const assert = require("node:assert/strict");
			const { AgentSyncError, main } = require(${JSON.stringify(INDEX_PATH)});
			main([]).then(
				() => { process.exit(99); },
				(err) => {
					assert.ok(err instanceof AgentSyncError);
					assert.equal(err.exitCode, 1);
					assert.equal(err.signal, null);
					assert.ok(err.cause instanceof Error);
					assert.match(err.message, /Failed to execute agentsync/);
					process.stdout.write("REJECTED_SPAWN_ERROR");
				}
			);
			`,
			{ NODE_PATH: mockDir },
		);

		assert.equal(result.status, 0, result.stderr);
		assert.equal(result.stdout, "REJECTED_SPAWN_ERROR");
	});

	it("CLI entry point forwards exit codes and handles missing binary", {
		skip: isWindows || !platformPackage,
	}, () => {
		const mockDir = fs.mkdtempSync(path.join(tempRoot, "cli-"));
		createMockPlatformBinary(
			mockDir,
			`
			const args = process.argv.slice(2);
			if (args[0] === "--ok") {
				process.stdout.write("CLI_OK");
				process.exit(0);
			}
			if (args[0] === "--fail") {
				process.stderr.write("CLI_FAIL");
				process.exit(3);
			}
			if (args[0] === "--signal") {
				process.kill(process.pid, "SIGTERM");
			}
			`,
		);

		const okResult = spawnSync(process.execPath, [CLI_PATH, "--ok"], {
			encoding: "utf8",
			env: { ...process.env, NODE_PATH: mockDir },
		});
		assert.equal(okResult.status, 0, okResult.stderr);
		assert.equal(okResult.stdout, "CLI_OK");

		const failResult = spawnSync(process.execPath, [CLI_PATH, "--fail"], {
			encoding: "utf8",
			env: { ...process.env, NODE_PATH: mockDir },
		});
		assert.equal(failResult.status, 3);
		assert.equal(failResult.stderr, "CLI_FAIL");

		const signalResult = spawnSync(process.execPath, [CLI_PATH, "--signal"], {
			encoding: "utf8",
			env: { ...process.env, NODE_PATH: mockDir },
		});
		assert.equal(signalResult.status, 1);
		assert.match(signalResult.stderr, /SIGTERM/);

		const missingResult = spawnSync(process.execPath, [CLI_PATH, "--help"], {
			encoding: "utf8",
			env: { ...process.env, NODE_PATH: "" },
		});
		assert.equal(missingResult.status, 1);
		assert.match(missingResult.stderr, /Could not find agentsync binary/);
	});
});
