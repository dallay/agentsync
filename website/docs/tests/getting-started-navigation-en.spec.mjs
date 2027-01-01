import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("English home page navigates to Getting Started", async ({ page }) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/");

	await page.getByRole("link", { name: "Read the docs", exact: true }).click();

	await expect(page).toHaveURL(/\/agentsync\/guides\/getting-started\/$/);
	await expect(
		page.getByRole("heading", { level: 1, name: "Getting started" }),
	).toBeVisible();
});
