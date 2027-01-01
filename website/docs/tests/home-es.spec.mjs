import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("Spanish home page renders localized custom Hero and Footer", async ({
	page,
}) => {
	await blockExternalAnalytics(page);
	await page.goto("/agentsync/es/");

	await expect(page.locator("html")).toHaveAttribute("lang", "es");
	await expect(
		page.getByRole("heading", {
			level: 1,
			name: "Configura una vez. Sincroniza todos tus asistentes de IA.",
		}),
	).toBeVisible();
	await expect(
		page.getByText(
			"Mantén sincronizados AGENTS.md, las skills, los comandos y los servidores MCP",
		),
	).toBeVisible();
	await expect(
		page.getByRole("button", { name: "Copiar comando de instalación" }),
	).toBeVisible();
	await expect(
		page.getByRole("region", { name: "Comando de instalación" }),
	).toHaveText("npx @dallay/agentsync init");

	const footer = page.locator('footer[aria-label="Enlaces del pie de página"]');
	await expect(footer).toBeVisible();
	await expect(
		footer.getByRole("link", { name: "Documentación", exact: true }),
	).toHaveAttribute("href", "/agentsync/es/guides/getting-started/");
	await expect(
		footer.getByRole("link", { name: "Contribuir", exact: true }),
	).toHaveAttribute("href", "/agentsync/es/contributing/contributing/");
	await expect(
		footer.getByRole("link", { name: "GitHub", exact: true }),
	).toHaveAttribute("href", "https://github.com/dallay/agentsync");
});
