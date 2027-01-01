import { expect, test } from "@playwright/test";
import { blockExternalAnalytics } from "./helpers.mjs";

test("Custom 404 page renders heading and recovers to documentation home", async ({
	page,
}) => {
	await blockExternalAnalytics(page);
	const response = await page.goto("/agentsync/this-route-does-not-exist/");
	expect(response?.status()).toBe(404);

	await expect(
		page.getByRole("heading", { level: 1, name: "Page not found" }),
	).toBeVisible();
	await expect(
		page.getByText(
			"The page you requested does not exist. Check the URL or return to the documentation home page.",
		),
	).toBeVisible();

	const homeLink = page.getByRole("link", {
		name: "Go to the documentation",
		exact: true,
	});
	await expect(homeLink).toHaveAttribute("href", "/agentsync/");
	await homeLink.click();

	await expect(page).toHaveURL(/\/agentsync\/$/);
	await expect(
		page.getByRole("heading", {
			level: 1,
			name: "Configure once. Sync every AI coding assistant.",
		}),
	).toBeVisible();
});
