// @ts-check
import { fileURLToPath } from "node:url";

const HEADING_TAGS = ["h1", "h2", "h3", "h4", "h5", "h6"];

/**
 * @typedef {{
 *   type: string;
 *   tagName?: string;
 *   value?: string;
 *   properties?: Record<string, unknown>;
 *   children?: HastNode[];
 * }} HastNode
 *
 * @typedef {{
 *   parent: (node: HastNode) => HastNode | undefined;
 *   textContent: (node: HastNode) => string;
 * }} SatteriContext
 */

/**
 * Check whether an element has a given CSS class name.
 * @param {HastNode} node
 * @param {string} targetClass
 * @returns {boolean}
 */
function hasClass(node, targetClass) {
	const rawClass = node.properties?.class ?? node.properties?.className;
	if (Array.isArray(rawClass)) {
		return rawClass.includes(targetClass);
	}
	if (typeof rawClass === "string") {
		return rawClass.split(/\s+/).includes(targetClass);
	}
	return false;
}

/**
 * Normalize whitespace in extracted text.
 * @param {string} text
 * @returns {string}
 */
function normalizeText(text) {
	return text.replace(/\s+/g, " ").trim();
}

/**
 * Extract optional <caption> text from a <table> element.
 * @param {HastNode} tableNode
 * @param {SatteriContext} ctx
 * @returns {string}
 */
function extractTableCaption(tableNode, ctx) {
	if (!Array.isArray(tableNode.children)) {
		return "";
	}
	for (const child of tableNode.children) {
		if (child.type === "element" && child.tagName === "caption") {
			return normalizeText(ctx.textContent(child));
		}
	}
	return "";
}

/**
 * Build a concise, localized accessible label for a scrollable table wrapper.
 * @param {string} contextText
 * @param {boolean} isSpanish
 * @param {Map<string, number>} labelCounts
 * @returns {string}
 */
function buildTableLabel(contextText, isSpanish, labelCounts) {
	let baseLabel;
	if (contextText) {
		if (isSpanish) {
			baseLabel = /^tabla\b/i.test(contextText)
				? contextText
				: `Tabla: ${contextText}`;
		} else {
			baseLabel = /\btable$/i.test(contextText)
				? contextText
				: `${contextText} table`;
		}
	} else {
		baseLabel = isSpanish ? "Tabla de datos" : "Data table";
	}

	const seen = (labelCounts.get(baseLabel) ?? 0) + 1;
	labelCounts.set(baseLabel, seen);
	return seen > 1 ? `${baseLabel} (${seen})` : baseLabel;
}

/**
 * Detect whether a file URL corresponds to Spanish documentation.
 * @param {URL | string | undefined} fileURL
 * @returns {boolean}
 */
function isSpanishFile(fileURL) {
	if (!fileURL) {
		return false;
	}
	const rawPath =
		fileURL instanceof URL ? fileURLToPath(fileURL) : String(fileURL);
	const normalized = rawPath.replace(/\\/g, "/");
	return /(?:^|\/)docs\/es\//.test(normalized);
}

/**
 * Sätteri HAST plugin entry that wraps every Markdown/MDX <table> in a
 * keyboard-focusable, labeled scroll container:
 *   <div class="as-table-scroll" tabindex="0" role="region" aria-label="...">
 *
 * Restores keyboard operability (WCAG 2.2 SC 2.1.1, 1.3.1, 4.1.2) without
 * client-side JavaScript while letting the nested <table> keep display: table.
 *
 * @param {{ fileURL?: URL }} [opts]
 */
export function satteriTableWrapperPlugin(opts) {
	const isSpanish = isSpanishFile(opts?.fileURL);
	/** @type {Map<string, number>} */
	const labelCounts = new Map();
	let currentHeading = "";

	return {
		name: "agentsync-table-wrapper",
		element: [
			{
				filter: HEADING_TAGS,
				/**
				 * @param {HastNode} node
				 * @param {SatteriContext} ctx
				 */
				visit(node, ctx) {
					const headingText = normalizeText(ctx.textContent(node));
					if (headingText) {
						currentHeading = headingText;
					}
				},
			},
			{
				filter: ["table"],
				/**
				 * @param {HastNode} node
				 * @param {SatteriContext} ctx
				 */
				visit(node, ctx) {
					const parent = ctx.parent(node);
					if (
						parent?.type === "element" &&
						parent.tagName === "div" &&
						hasClass(parent, "as-table-scroll")
					) {
						return;
					}

					const caption = extractTableCaption(node, ctx);
					const label = buildTableLabel(
						caption || currentHeading,
						isSpanish,
						labelCounts,
					);

					return {
						type: "element",
						tagName: "div",
						properties: {
							class: "as-table-scroll",
							tabindex: "0",
							role: "region",
							"aria-label": label,
						},
						children: [node],
					};
				},
			},
		],
	};
}

/**
 * Astro integration that registers the Sätteri table-wrapper HAST plugin on
 * Astro 7's default Markdown/MDX processor with zero external dependencies.
 * @returns {import("astro").AstroIntegration}
 */
export default function tableWrapperIntegration() {
	return {
		name: "agentsync-table-wrapper",
		hooks: {
			"astro:config:setup"({ config }) {
				const processor = /** @type {{
					name?: string;
					options?: { hastPlugins?: unknown[] };
				} | undefined} */ (config.markdown?.processor);
				if (
					processor?.name === "satteri" &&
					Array.isArray(processor.options?.hastPlugins)
				) {
					processor.options.hastPlugins.push(satteriTableWrapperPlugin);
				}
			},
		},
	};
}
