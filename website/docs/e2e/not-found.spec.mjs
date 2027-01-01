import { expect, test } from "@playwright/test";

test("custom 404 page renders recovery guidance and links back to docs home", async ({
	page,
}) => {
	await test.step("Open the custom 404 route directly", async () => {
		await page.goto("404");
		await expect(
			page.getByRole("heading", { name: "Page not found" }),
		).toBeVisible();
		await expect(
			page.getByText(
				"The page you requested does not exist. Check the URL or return to the documentation home page.",
			),
		).toBeVisible();
	});

	await test.step("Verify the recovery link returns to the documentation home page", async () => {
		const homeLink = page.getByRole("link", {
			name: "Go to the documentation",
		});
		await expect(homeLink).toHaveAttribute("href", "/agentsync/");
		await homeLink.click();
		await expect(page).toHaveURL(/\/agentsync\/$/);
		await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
	});
});
