import { defineConfig } from "@playwright/test";

const previewPort = 4321;
const baseURL = `http://127.0.0.1:${previewPort}`;

export default defineConfig({
	testDir: "./tests",
	forbidOnly: !!process.env.CI,
	reporter: [["list"], ["html", { open: "never" }]],
	use: {
		baseURL,
		reducedMotion: "reduce",
		trace: "retain-on-failure",
		screenshot: "only-on-failure",
		launchOptions: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
			? {
					executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
					args: ["--no-sandbox"],
				}
			: undefined,
	},
	projects: [
		{
			name: "chromium",
			use: {
				viewport: { width: 1440, height: 900 },
			},
		},
	],
	webServer: {
		command: `astro preview --host 127.0.0.1 --port ${previewPort}`,
		env: { ASTRO_PREVIEW_BACKGROUND: "0" },
		url: `${baseURL}/agentsync/`,
		reuseExistingServer: false,
	},
});
