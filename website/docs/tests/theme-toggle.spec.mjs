import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("Theme toggle updates html data-theme and persists across reload", async ({
	page,
}) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/");

	const themeSelect = page.getByLabel("Select theme").first();
	await expect(themeSelect).toBeVisible();

	await themeSelect.selectOption("light");
	await expect(page.locator("html")).toHaveAttribute("data-theme", "light");

	await page.reload();
	await expect(page.locator("html")).toHaveAttribute("data-theme", "light");

	await page.getByLabel("Select theme").first().selectOption("dark");
	await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});
