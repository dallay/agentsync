import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("Pagefind search returns matching documentation results", async ({
	page,
}) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/guides/getting-started/");

	await page.getByRole("button", { name: /Search/i }).click();

	const dialog = page.locator("site-search dialog");
	await expect(dialog).toBeVisible();

	const searchInput = dialog.locator("input").first();
	await searchInput.fill("symlink");

	const resultLink = dialog
		.getByRole("link", { name: /Windows Symlink Setup|Sync Types/i })
		.first();
	await expect(resultLink).toBeVisible();
	await resultLink.click();

	await expect(page).toHaveURL(/\/agentsync\/(guides|concepts)\//);
});
