import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("Locale switcher transitions between English and Spanish", async ({
	page,
}) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/guides/getting-started/");

	await expect(page.locator("html")).toHaveAttribute("lang", "en");

	await page
		.getByLabel("Select language")
		.first()
		.selectOption({ label: "Español" });

	await expect(page).toHaveURL(/\/agentsync\/es\/guides\/getting-started\/$/);
	await expect(page.locator("html")).toHaveAttribute("lang", "es");
	await expect(
		page.getByRole("heading", { level: 1, name: "Primeros pasos" }),
	).toBeVisible();

	await page
		.getByLabel("Seleccionar idioma")
		.first()
		.selectOption({ label: "English" });

	await expect(page).toHaveURL(/\/agentsync\/guides\/getting-started\/$/);
	await expect(page.locator("html")).toHaveAttribute("lang", "en");
	await expect(
		page.getByRole("heading", { level: 1, name: "Getting started" }),
	).toBeVisible();
});
