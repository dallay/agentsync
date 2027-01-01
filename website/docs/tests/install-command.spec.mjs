import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

const expectedCommand = "npx @dallay/agentsync init";

test("InstallCommand copies the CLI command and updates status in EN and ES", async ({
	context,
	page,
}) => {
	await context.grantPermissions(["clipboard-read", "clipboard-write"]);
	await blockExternalAnalytics(page);

	// English home page
	await page.goto("/agentsync/");
	const enButton = page.getByRole("button", { name: "Copy install command" });
	await expect(enButton).toContainText("Copy");
	await enButton.click();
	await expect(enButton).toContainText("Copied");
	await expect(enButton).toHaveClass(/is-copied/);
	expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
		expectedCommand,
	);

	// Spanish home page
	await page.goto("/agentsync/es/");
	const esButton = page.getByRole("button", {
		name: "Copiar comando de instalación",
	});
	await expect(esButton).toContainText("Copiar");
	await esButton.click();
	await expect(esButton).toContainText("Copiado");
	await expect(esButton).toHaveClass(/is-copied/);
	expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
		expectedCommand,
	);
});
