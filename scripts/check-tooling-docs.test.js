const test = require("node:test");
const assert = require("node:assert/strict");
const {
	validateMakefile,
	validatePnpmCommands,
	validateNodeVersions,
	validateCargoInstallSection,
	runChecks,
} = require("./check-tooling-docs");

test("repository passes all tooling and documentation drift checks", () => {
	const errors = runChecks();
	assert.deepEqual(errors, []);
});

test("validateMakefile rejects unscoped agentsync filter", () => {
	const makefile = "JS_WORKSPACE := $(PNPM) --filter agentsync\n";
	const errors = validateMakefile(makefile, "@dallay/agentsync");
	assert.ok(errors.length > 0);
	assert.match(errors[0], /@dallay\/agentsync/);
});

test("validatePnpmCommands rejects missing root scripts and invalid filters", () => {
	const manifests = {
		rootScripts: { "biome:check": "pnpm exec biome check" },
		workspaceScripts: {
			"@dallay/agentsync": { build: "tsc", typecheck: "tsc --noEmit" },
		},
	};

	const rootErrors = validatePnpmCommands(
		"development.mdx",
		"pnpm run typecheck\npnpm run test",
		manifests,
	);
	assert.equal(rootErrors.length, 2);

	const filterErrors = validatePnpmCommands(
		"development.mdx",
		"pnpm --filter agentsync run build",
		manifests,
	);
	assert.equal(filterErrors.length, 1);
	assert.match(filterErrors[0], /unknown pnpm workspace filter/);

	const validErrors = validatePnpmCommands(
		"development.mdx",
		"pnpm run biome:check\npnpm --filter @dallay/agentsync run typecheck",
		manifests,
	);
	assert.deepEqual(validErrors, []);
});

test("validateNodeVersions rejects missing .nvmrc or stale Node versions", () => {
	const staleErrors = validateNodeVersions(
		"README.md",
		"Node.js v22.22.0+ recommended",
		"26.15.1",
	);
	assert.ok(staleErrors.length >= 2);

	const driftedErrors = validateNodeVersions(
		"development.mdx",
		"Node.js v24.14.0+ (see `.nvmrc`)",
		"26.15.1",
	);
	assert.ok(driftedErrors.length >= 1);

	const validErrors = validateNodeVersions(
		"development.mdx",
		"Match `.nvmrc` (`26.15.1`)",
		"26.15.1",
	);
	assert.deepEqual(validErrors, []);
});

test("validateCargoInstallSection rejects false Node.js prerequisite", () => {
	const badReadme =
		"Install from Git (requires Node.js 22.22.0+ and Rust 1.89+):\ncargo install --git https://github.com/dallay/agentsync";
	assert.ok(validateCargoInstallSection("README.md", badReadme).length > 0);

	const badGettingStarted =
		"To install from the repository, install Rust 1.89+ and Node.js 22.22.0+ first:\ncargo install --git https://github.com/dallay/agentsync\nInstalling from the Git repository also requires Node.js 22.22.0+.";
	assert.ok(
		validateCargoInstallSection("getting-started.mdx", badGettingStarted)
			.length > 0,
	);

	const good =
		"Install from Git (requires only Rust 1.89+; Node.js is not required):\ncargo install --git https://github.com/dallay/agentsync\nThe npm wrapper requires Node.js `>=18`.";
	assert.deepEqual(
		validateCargoInstallSection("getting-started.mdx", good),
		[],
	);
});
