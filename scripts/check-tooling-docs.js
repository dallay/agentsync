const fs = require("node:fs");
const path = require("node:path");

const ROOT_DIR = path.resolve(__dirname, "..");

const DOC_FILES_FOR_PNPM_COMMANDS = [
	"README.md",
	"npm/agentsync/README.md",
	"website/docs/src/content/docs/contributing/development.mdx",
	"website/docs/src/content/docs/contributing/workspaces.mdx",
	"website/docs/src/content/docs/es/contributing/development.mdx",
	"website/docs/src/content/docs/es/contributing/workspaces.mdx",
];

const CONTRIBUTOR_DOCS_FOR_NODE_VERSION = [
	"README.md",
	"npm/agentsync/README.md",
	"website/docs/src/content/docs/contributing/development.mdx",
	"website/docs/src/content/docs/es/contributing/development.mdx",
];

const STALE_NODE_VERSIONS = ["22.22.0", "24.14.0"];

function readText(rootDir, relPath) {
	return fs.readFileSync(path.join(rootDir, relPath), "utf8");
}

function readJson(rootDir, relPath) {
	return JSON.parse(readText(rootDir, relPath));
}

function validateMakefile(makefileContent, npmPkgName) {
	const errors = [];
	const match = makefileContent.match(/^JS_WORKSPACE\s*:?=\s*(.+)$/m);
	if (!match) {
		errors.push("Makefile: missing JS_WORKSPACE definition");
		return errors;
	}

	const expected = `$(PNPM) --filter ${npmPkgName}`;
	const actual = match[1].trim();
	if (actual !== expected) {
		errors.push(
			`Makefile: JS_WORKSPACE is "${actual}", expected "${expected}" (matching npm/agentsync/package.json name)`,
		);
	}

	if (/--filter\s+agentsync(?:\s|$)/.test(makefileContent)) {
		errors.push(
			`Makefile: found unscoped "--filter agentsync"; use "--filter ${npmPkgName}"`,
		);
	}

	return errors;
}

function validatePnpmCommands(filePath, content, manifests) {
	const errors = [];
	const rootScripts = manifests.rootScripts;
	const workspaceScripts = manifests.workspaceScripts;

	// Check scoped commands: pnpm --filter <pkg> run [--if-present] <script>
	const scopedRe =
		/\bpnpm\s+--filter\s+([^\s`"'#]+)\s+run\s+(?:--if-present\s+)?([A-Za-z0-9:_-]+)/g;
	for (const match of content.matchAll(scopedRe)) {
		const pkgName = match[1];
		const scriptName = match[2];
		const pkgScripts = workspaceScripts[pkgName];
		if (!pkgScripts) {
			errors.push(
				`${filePath}: unknown pnpm workspace filter "${pkgName}" in "${match[0]}"`,
			);
		} else if (!Object.hasOwn(pkgScripts, scriptName)) {
			errors.push(
				`${filePath}: missing script "${scriptName}" in workspace "${pkgName}" (command: "${match[0]}")`,
			);
		}
	}

	// Check root commands: pnpm run <script> (excluding scoped commands already matched)
	const rootRe = /\bpnpm\s+run\s+([A-Za-z0-9:_-]+)/g;
	for (const match of content.matchAll(rootRe)) {
		const scriptName = match[1];
		if (!Object.hasOwn(rootScripts, scriptName)) {
			errors.push(
				`${filePath}: missing root package.json script "${scriptName}" (command: "${match[0]}")`,
			);
		}
	}

	return errors;
}

function validateNodeVersions(filePath, content, nvmrcVersion) {
	const errors = [];

	if (!content.includes(".nvmrc")) {
		errors.push(
			`${filePath}: contributor doc must reference ".nvmrc" for the development Node.js version`,
		);
	}

	if (!content.includes(nvmrcVersion)) {
		errors.push(
			`${filePath}: contributor doc must align with .nvmrc version "${nvmrcVersion}"`,
		);
	}

	for (const stale of STALE_NODE_VERSIONS) {
		if (stale !== nvmrcVersion && content.includes(stale)) {
			errors.push(
				`${filePath}: contains stale Node.js version "${stale}" (expected .nvmrc "${nvmrcVersion}")`,
			);
		}
	}

	return errors;
}

function validateCargoInstallSection(filePath, content) {
	const errors = [];
	const idx = content.indexOf("cargo install --git");
	if (idx === -1) {
		errors.push(`${filePath}: expected "cargo install --git" instructions`);
		return errors;
	}

	const start = Math.max(0, idx - 300);
	const end = Math.min(content.length, idx + 350);
	const snippet = content.slice(start, end);

	if (
		/\(requires\s+Node\.js/i.test(snippet) ||
		/(?:Git repository|from source|cargo install)[^.\n]*\brequires\b[^.\n]*Node\.js/i.test(
			snippet,
		) ||
		/install\s+Rust\s+1\.89\+\s+and\s+Node\.js/i.test(snippet) ||
		/also\s+requires\s+Node\.js/i.test(snippet)
	) {
		errors.push(
			`${filePath}: "cargo install --git" section must not require Node.js (only Rust 1.89+ is required)`,
		);
	}

	for (const stale of STALE_NODE_VERSIONS) {
		if (snippet.includes(stale)) {
			errors.push(
				`${filePath}: "cargo install --git" section contains stale Node.js version "${stale}"`,
			);
		}
	}

	return errors;
}

function validateDocInvariants(docs, npmPkg) {
	const errors = [];

	if (npmPkg.engines?.node !== ">=18") {
		errors.push(
			`npm/agentsync/package.json: expected engines.node ">=18", got "${npmPkg.engines?.node}"`,
		);
	}

	const readme = docs["README.md"];
	if (/semantic-release/i.test(readme)) {
		errors.push("README.md: must not reference retired semantic-release");
	}
	if (/release:dry-run/.test(readme)) {
		errors.push("README.md: must not reference retired release:dry-run script");
	}
	if (
		!readme.includes("release-please") ||
		!readme.includes("workflow_dispatch")
	) {
		errors.push(
			"README.md: Release Process must document release-please and workflow_dispatch dry run",
		);
	}

	const devMdx =
		docs["website/docs/src/content/docs/contributing/development.mdx"];
	if (/vitest/i.test(devMdx)) {
		errors.push(
			"website/docs/src/content/docs/contributing/development.mdx: must not claim Vitest is used",
		);
	}

	const npmReadme = docs["npm/agentsync/README.md"];
	if (/Bun.*1\.4\.4/i.test(npmReadme)) {
		errors.push(
			"npm/agentsync/README.md: must not reference retired Bun 1.4.4 type checking",
		);
	}

	errors.push(
		...validateCargoInstallSection("README.md", readme),
		...validateCargoInstallSection(
			"website/docs/src/content/docs/guides/getting-started.mdx",
			docs["website/docs/src/content/docs/guides/getting-started.mdx"],
		),
	);

	return errors;
}

function runChecks(rootDir = ROOT_DIR) {
	const rootPkg = readJson(rootDir, "package.json");
	const npmPkg = readJson(rootDir, "npm/agentsync/package.json");
	const docsPkg = readJson(rootDir, "website/docs/package.json");
	const nvmrcVersion = readText(rootDir, ".nvmrc").trim();
	const makefile = readText(rootDir, "Makefile");

	const manifests = {
		rootScripts: rootPkg.scripts || {},
		workspaceScripts: {
			[npmPkg.name]: npmPkg.scripts || {},
			[docsPkg.name]: docsPkg.scripts || {},
		},
	};

	const errors = [];
	errors.push(...validateMakefile(makefile, npmPkg.name));

	const allDocPaths = new Set([
		...DOC_FILES_FOR_PNPM_COMMANDS,
		...CONTRIBUTOR_DOCS_FOR_NODE_VERSION,
		"website/docs/src/content/docs/guides/getting-started.mdx",
	]);
	const docs = {};
	for (const relPath of allDocPaths) {
		docs[relPath] = readText(rootDir, relPath);
	}

	for (const relPath of DOC_FILES_FOR_PNPM_COMMANDS) {
		errors.push(...validatePnpmCommands(relPath, docs[relPath], manifests));
	}

	for (const relPath of CONTRIBUTOR_DOCS_FOR_NODE_VERSION) {
		errors.push(...validateNodeVersions(relPath, docs[relPath], nvmrcVersion));
	}

	errors.push(...validateDocInvariants(docs, npmPkg));

	return errors;
}

if (require.main === module) {
	const errors = runChecks(ROOT_DIR);
	if (errors.length > 0) {
		console.error("Tooling & documentation drift detected:");
		for (const err of errors) {
			console.error(`  - ${err}`);
		}
		process.exit(1);
	}
	console.log("Tooling & documentation drift checks passed.");
}

module.exports = {
	validateMakefile,
	validatePnpmCommands,
	validateNodeVersions,
	validateCargoInstallSection,
	validateDocInvariants,
	runChecks,
};
