import { expect, test } from "@playwright/test";

test("primary documentation routes render and allow navigation to getting started", async ({
	page,
}) => {
	await test.step("Open the AgentSync documentation home page", async () => {
		const response = await page.goto("./");
		expect(response?.status()).toBe(200);
		await expect(page).toHaveTitle(/AgentSync/i);
		await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
	});

	await test.step("Navigate to the Getting Started guide", async () => {
		const response = await page.goto("guides/getting-started/");
		expect(response?.status()).toBe(200);
		await expect(
			page.getByRole("heading", { level: 1, name: /Getting Started/i }),
		).toBeVisible();
	});

	await test.step("Navigate to the CLI Reference page", async () => {
		const response = await page.goto("reference/cli/");
		expect(response?.status()).toBe(200);
		await expect(
			page.getByRole("heading", { level: 1, name: /CLI Reference/i }),
		).toBeVisible();
	});
});
