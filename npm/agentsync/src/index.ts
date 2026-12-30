import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";

/**
 * Error thrown when executing the agentsync binary fails.
 */
export class AgentSyncError extends Error {
	readonly exitCode: number;
	readonly signal: NodeJS.Signals | null;

	constructor(
		message: string,
		exitCode = 1,
		signal: NodeJS.Signals | null = null,
		options?: ErrorOptions,
	) {
		super(message, options);
		this.name = "AgentSyncError";
		this.exitCode = exitCode;
		this.signal = signal;
	}
}

/**
 * Supported platforms and their npm package mappings
 */
const PLATFORMS: Record<string, string> = {
	"darwin-x64": "@dallay/agentsync-darwin-x64",
	"darwin-arm64": "@dallay/agentsync-darwin-arm64",
	"linux-x64": "@dallay/agentsync-linux-x64",
	"linux-arm64": "@dallay/agentsync-linux-arm64",
	"win32-x64": "@dallay/agentsync-windows-x64",
	"win32-arm64": "@dallay/agentsync-windows-arm64",
	"cygwin-x64": "@dallay/agentsync-windows-x64",
	"cygwin-arm64": "@dallay/agentsync-windows-arm64",
};

/**
 * Returns the executable path which is located inside `node_modules`
 * The naming convention is agentsync-${os}-${arch}
 * If the platform is `win32` or `cygwin`, executable will include a `.exe` extension.
 *
 * @see https://nodejs.org/api/os.html#osarch
 * @see https://nodejs.org/api/os.html#osplatform
 * @example "/path/to/node_modules/agentsync-darwin-arm64/bin/agentsync"
 */
export function getExePath(): string {
	const platform = process.platform;
	const arch = process.arch;

	const platformKey = `${platform}-${arch}`;
	const packageName = PLATFORMS[platformKey];

	if (!packageName) {
		const supportedPlatforms = Object.keys(PLATFORMS)
			.map((p) => `  - ${p}`)
			.join("\n");
		throw new Error(
			`Unsupported platform: ${platformKey}\n\nSupported platforms:\n${supportedPlatforms}\n\nPlease open an issue at https://github.com/dallay/agentsync/issues`,
		);
	}

	// Determine binary name (with .exe on Windows and Cygwin)
	const binaryName =
		platform === "win32" || platform === "cygwin"
			? "agentsync.exe"
			: "agentsync";

	// Try to resolve the binary from the platform-specific package
	let binaryPath: string;

	try {
		// This works when the package is installed in node_modules
		const packagePath = require.resolve(`${packageName}/package.json`);
		binaryPath = join(packagePath, "..", "bin", binaryName);
	} catch {
		// Fallback: try to find it relative to this package
		binaryPath = join(
			__dirname,
			"..",
			"node_modules",
			packageName,
			"bin",
			binaryName,
		);
	}

	if (!existsSync(binaryPath)) {
		throw new Error(
			`Could not find agentsync binary at: ${binaryPath}\n\n` +
				`This usually means the platform-specific package (${packageName}) was not installed.\n` +
				`Try reinstalling with: npm install @dallay/agentsync\n\n` +
				`If the problem persists, please open an issue at https://github.com/dallay/agentsync/issues`,
		);
	}

	return binaryPath;
}

/**
 * Runs the agentsync binary with the provided arguments.
 *
 * Rejects with an `AgentSyncError` if the binary fails to spawn, is terminated
 * by a signal, or exits with a non-zero exit code.
 */
export function main(args: string[] = process.argv.slice(2)): Promise<void> {
	try {
		const binaryPath = getExePath();

		const result = spawnSync(binaryPath, args, {
			stdio: "inherit",
			env: process.env,
		});

		if (result.error) {
			return Promise.reject(
				new AgentSyncError(
					`Failed to execute agentsync: ${result.error.message}`,
					1,
					null,
					{ cause: result.error },
				),
			);
		}

		if (result.status === null) {
			const signalDetail = result.signal
				? `signal ${result.signal}`
				: "an unknown signal";
			return Promise.reject(
				new AgentSyncError(
					`agentsync terminated by ${signalDetail}`,
					1,
					result.signal,
				),
			);
		}

		if (result.status !== 0) {
			return Promise.reject(
				new AgentSyncError(
					`agentsync exited with code ${result.status}`,
					result.status,
				),
			);
		}

		return Promise.resolve();
	} catch (error) {
		return Promise.reject(error);
	}
}
