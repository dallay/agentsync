import playwright from "eslint-plugin-playwright";

const STEP_COMMENT_PATTERN =
	/^\s*(?:step\s+\d+|step\b|\d+\.\s+|arrange\b|act\b|assert\b)/i;

function isTestCall(node) {
	return (
		node.type === "CallExpression" &&
		node.callee.type === "Identifier" &&
		node.callee.name === "test"
	);
}

function containsTestStep(node) {
	if (!node || typeof node !== "object") {
		return false;
	}
	if (
		node.type === "CallExpression" &&
		node.callee.type === "MemberExpression" &&
		!node.callee.computed &&
		node.callee.object.type === "Identifier" &&
		node.callee.object.name === "test" &&
		node.callee.property.type === "Identifier" &&
		node.callee.property.name === "step"
	) {
		return true;
	}
	for (const key of Object.keys(node)) {
		if (key === "parent") {
			continue;
		}
		const value = node[key];
		if (Array.isArray(value)) {
			if (value.some((item) => containsTestStep(item))) {
				return true;
			}
		} else if (value && typeof value.type === "string") {
			if (containsTestStep(value)) {
				return true;
			}
		}
	}
	return false;
}

const dallayPlaywrightPlugin = {
	rules: {
		"no-raw-set-timeout": {
			meta: {
				type: "problem",
				docs: {
					description:
						"Disallow raw setTimeout() delays in Playwright specs and helpers.",
				},
				schema: [],
			},
			create(context) {
				return {
					CallExpression(node) {
						if (
							node.callee.type === "Identifier" &&
							node.callee.name === "setTimeout"
						) {
							context.report({
								node,
								message:
									"Avoid raw setTimeout() delays in Playwright tests; use web-first assertions or explicit condition waits.",
							});
							return;
						}
						if (
							node.callee.type === "MemberExpression" &&
							!node.callee.computed &&
							node.callee.property.type === "Identifier" &&
							node.callee.property.name === "setTimeout" &&
							!(
								node.callee.object.type === "Identifier" &&
								node.callee.object.name === "test"
							)
						) {
							context.report({
								node,
								message:
									"Avoid raw setTimeout() delays in Playwright tests; use web-first assertions or explicit condition waits.",
							});
						}
					},
				};
			},
		},
		"require-conditional-skip": {
			meta: {
				type: "problem",
				docs: {
					description:
						"Require test.skip(condition, reason) to provide a boolean condition and a non-empty reason string.",
				},
				schema: [],
			},
			create(context) {
				return {
					CallExpression(node) {
						if (
							node.callee.type === "MemberExpression" &&
							!node.callee.computed &&
							node.callee.object.type === "Identifier" &&
							node.callee.object.name === "test" &&
							node.callee.property.type === "Identifier" &&
							node.callee.property.name === "skip"
						) {
							if (node.arguments.length < 2) {
								context.report({
									node,
									message:
										"test.skip() must receive a boolean guard and a clear reason string: test.skip(condition, reason).",
								});
								return;
							}
							const [condition, reason] = node.arguments;
							if (condition.type === "Literal" && condition.value === true) {
								context.report({
									node: condition,
									message:
										"test.skip() must use a real runtime boolean guard instead of literal true.",
								});
							}
							const hasNonEmptyReason =
								(reason.type === "Literal" &&
									typeof reason.value === "string" &&
									reason.value.trim().length > 0) ||
								(reason.type === "TemplateLiteral" &&
									reason.quasis.some((q) => q.value.raw.trim().length > 0));
							if (!hasNonEmptyReason) {
								context.report({
									node: reason,
									message:
										"test.skip(condition, reason) must include a non-empty reason string.",
								});
							}
						}
					},
				};
			},
		},
		"single-test-per-file": {
			meta: {
				type: "suggestion",
				docs: {
					description:
						"Enforce isolated single-test Playwright spec files to prevent multi-test bloat.",
				},
				schema: [],
			},
			create(context) {
				let testCount = 0;
				return {
					CallExpression(node) {
						if (!isTestCall(node)) {
							return;
						}
						testCount += 1;
						if (testCount > 1) {
							context.report({
								node,
								message:
									"Each Playwright spec file should isolate one focused journey (1 test() per spec file).",
							});
						}
					},
				};
			},
		},
		"require-test-steps": {
			meta: {
				type: "suggestion",
				docs: {
					description:
						"Require explicit test.step() blocks or step comments inside Playwright tests.",
				},
				schema: [],
			},
			create(context) {
				const sourceCode = context.sourceCode;
				return {
					CallExpression(node) {
						if (!isTestCall(node) || node.arguments.length < 2) {
							return;
						}
						const testFn = node.arguments[node.arguments.length - 1];
						if (
							(testFn.type !== "ArrowFunctionExpression" &&
								testFn.type !== "FunctionExpression") ||
							testFn.body.type !== "BlockStatement"
						) {
							return;
						}
						if (containsTestStep(testFn.body)) {
							return;
						}
						const comments = sourceCode.getCommentsInside(testFn.body);
						const hasStepComment = comments.some((comment) =>
							STEP_COMMENT_PATTERN.test(comment.value),
						);
						if (!hasStepComment) {
							context.report({
								node,
								message:
									"Structure Playwright tests with test.step() blocks or explicit step comments (e.g. // Step 1: ...).",
							});
						}
					},
				};
			},
		},
	},
};

export default [
	{
		files: ["tests/**/*.{js,mjs,ts}", "playwright.config.mjs"],
		languageOptions: {
			ecmaVersion: "latest",
			sourceType: "module",
		},
		plugins: {
			playwright,
			"dallay-playwright": dallayPlaywrightPlugin,
		},
		rules: {
			"playwright/missing-playwright-await": "error",
			"playwright/no-eval": "error",
			"playwright/no-focused-test": "error",
			"playwright/no-networkidle": "error",
			"playwright/no-page-pause": "error",
			"playwright/no-skipped-test": ["error", { allowConditional: true }],
			"playwright/no-wait-for-selector": "error",
			"playwright/no-wait-for-timeout": "error",
			"dallay-playwright/no-raw-set-timeout": "error",
			"dallay-playwright/require-conditional-skip": "error",
		},
	},
	{
		files: ["tests/**/*.spec.{js,mjs,ts}"],
		rules: {
			"dallay-playwright/single-test-per-file": "error",
			"dallay-playwright/require-test-steps": "error",
		},
	},
	{
		// Legacy baseline for specs landed in #917 before step-structure linting was enabled;
		// new specs under tests/ must satisfy dallay-playwright/require-test-steps.
		files: [
			"tests/command-tabs.spec.mjs",
			"tests/getting-started-navigation-en.spec.mjs",
			"tests/getting-started-navigation-es.spec.mjs",
			"tests/home-en.spec.mjs",
			"tests/home-es.spec.mjs",
			"tests/install-command.spec.mjs",
			"tests/locale-switcher.spec.mjs",
			"tests/not-found.spec.mjs",
			"tests/search.spec.mjs",
			"tests/theme-toggle.spec.mjs",
		],
		rules: {
			"dallay-playwright/require-test-steps": "off",
		},
	},
];
