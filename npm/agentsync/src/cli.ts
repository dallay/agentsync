#!/usr/bin/env node

import { AgentSyncError, main } from "./index.js";

main(process.argv.slice(2)).catch((error: unknown) => {
	if (error instanceof AgentSyncError) {
		if (error.cause !== undefined || error.signal !== null) {
			console.error(error.message);
		}
		process.exit(error.exitCode);
	}

	const message = error instanceof Error ? error.message : String(error);
	console.error(`Error: ${message}`);
	process.exit(1);
});
