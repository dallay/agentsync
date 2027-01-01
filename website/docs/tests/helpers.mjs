/**
 * Block external analytics requests so Playwright tests remain deterministic
 * offline and in CI without sending traffic to third-party endpoints.
 *
 * @param {import("@playwright/test").Page} page
 */
export async function blockExternalAnalytics(page) {
	await page.route("https://analytics.ahrefs.com/**", (route) =>
		route.request().method() === "GET"
			? route.fulfill({ contentType: "text/javascript", body: "" })
			: route.abort(),
	);
}
