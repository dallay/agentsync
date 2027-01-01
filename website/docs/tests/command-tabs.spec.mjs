import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("CommandTabs switches package managers and persists syncKey=pkg", async ({
	page,
}) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/guides/getting-started/");

	const firstTabs = page.locator("starlight-tabs").first();
	const secondTabs = page.locator("starlight-tabs").nth(1);

	await expect(
		firstTabs.getByRole("tab", { name: "npm", exact: true }),
	).toHaveAttribute("aria-selected", "true");
	await expect(firstTabs.getByRole("tabpanel")).toContainText(
		"npx @dallay/agentsync init",
	);

	const runners = [
		{ label: "pnpm", expected: "pnpm dlx @dallay/agentsync init" },
		{ label: "Yarn", expected: "yarn dlx @dallay/agentsync init" },
		{ label: "Bun", expected: "bunx @dallay/agentsync init" },
	];

	for (const { label, expected } of runners) {
		const tab = firstTabs.getByRole("tab", { name: label, exact: true });
		await tab.click();
		await expect(tab).toHaveAttribute("aria-selected", "true");
		await expect(firstTabs.getByRole("tabpanel")).toContainText(expected);
	}

	// Verify syncKey="pkg" synchronized the second CommandTabs group on the page
	await expect(
		secondTabs.getByRole("tab", { name: "Bun", exact: true }),
	).toHaveAttribute("aria-selected", "true");
	await expect(secondTabs.getByRole("tabpanel")).toContainText(
		"bunx @dallay/agentsync init --template ~/my-template.toml",
	);

	// Verify persistence across page reload
	await page.reload();
	await expect(
		firstTabs.getByRole("tab", { name: "Bun", exact: true }),
	).toHaveAttribute("aria-selected", "true");
	await expect(firstTabs.getByRole("tabpanel")).toContainText(
		"bunx @dallay/agentsync init",
	);
});
