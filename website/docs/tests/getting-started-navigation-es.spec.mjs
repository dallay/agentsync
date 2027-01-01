import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("Spanish home page navigates to Getting Started", async ({ page }) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/es/");

	await page
		.getByRole("link", { name: "Leer la documentación", exact: true })
		.click();

	await expect(page).toHaveURL(/\/agentsync\/es\/guides\/getting-started\/$/);
	await expect(
		page.getByRole("heading", { level: 1, name: "Primeros pasos" }),
	).toBeVisible();
});
