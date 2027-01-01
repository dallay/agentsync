import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("English home page renders custom Hero and Footer", async ({ page }) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/");

	await expect(page.locator("html")).toHaveAttribute("lang", "en");
	await expect(
		page.getByRole("heading", {
			level: 1,
			name: "Configure once. Sync every AI coding assistant.",
		}),
	).toBeVisible();
	await expect(
		page.getByText(
			"Keep AGENTS.md, skills, commands and MCP servers synchronized",
		),
	).toBeVisible();
	await expect(
		page.getByRole("button", { name: "Copy install command" }),
	).toBeVisible();
	await expect(
		page.getByRole("region", { name: "Install command" }),
	).toHaveText("npx @dallay/agentsync init");

	const footer = page.locator('footer[aria-label="Footer links"]');
	await expect(footer).toBeVisible();
	await expect(
		footer.getByRole("link", { name: "Docs", exact: true }),
	).toHaveAttribute("href", "/agentsync/guides/getting-started/");
	await expect(
		footer.getByRole("link", { name: "Contributing", exact: true }),
	).toHaveAttribute("href", "/agentsync/contributing/contributing/");
	await expect(
		footer.getByRole("link", { name: "GitHub", exact: true }),
	).toHaveAttribute("href", "https://github.com/dallay/agentsync");
});
