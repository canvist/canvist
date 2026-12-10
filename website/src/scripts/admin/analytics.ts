/**
 * The analytics tab: headline tiles against the period before, visitors
 * per day, and the top lists.
 */

import {
	columnPath,
	columns,
	type Count,
	type Day,
	formatChange,
	formatCount,
	formatDay,
	formatSeconds,
	formatShare,
	niceCeiling,
	type Report,
	type Summary,
} from "../../lib/admin.ts";
import { h, need, svg } from "./dom.ts";

/**
 * The chart's bar-plot geometry in SVG units. Y-axis ticks and X-axis date
 * labels live in HTML around the plot so they stay 13px on every viewport
 * instead of shrinking to 5px smudges on phones.
 */
const CHART = {
	width: 720,
	height: 184,
	top: 0,
} as const;

interface Tile {
	label: string;
	value: (summary: Summary) => number;
	format: (value: number) => string;
}

const TILES: Tile[] = [
	{
		label: "Visitors",
		value: (summary) => summary.visitors,
		format: formatCount,
	},
	{
		label: "Sessions",
		value: (summary) => summary.sessions,
		format: formatCount,
	},
	{
		label: "Page views",
		value: (summary) => summary.pageviews,
		format: formatCount,
	},
	{
		label: "Bounce rate",
		value: (summary) => summary.bounce_rate,
		format: formatShare,
	},
	{
		label: "Time per session",
		value: (summary) => summary.average_session_seconds,
		format: formatSeconds,
	},
];

type ListKey =
	| "pages"
	| "sources"
	| "devices"
	| "browsers"
	| "site_events"
	| "server_events";

const LISTS: { key: ListKey; title: string; empty: string }[] = [
	{ key: "pages", title: "Pages", empty: "No page views yet." },
	{ key: "sources", title: "Sources", empty: "No sessions yet." },
	{ key: "devices", title: "Devices", empty: "No page views yet." },
	{ key: "browsers", title: "Browsers", empty: "No page views yet." },
	{
		key: "site_events",
		title: "Clicks on the site",
		empty: "No tracked clicks yet.",
	},
	{
		key: "server_events",
		title: "Product events",
		empty: "No projects or checkouts yet.",
	},
];

/**
 * Render a comparison line. Negative deltas use U+2212 (`−`), which is not
 * in the Bricolage subset, so wrap it in `.admin-minus` (CSS mask matching
 * docs.css) while keeping the real character in the DOM for copying and SR.
 */
function comparisonNodes(change: string, days: number): (Node | string)[] {
	const span = `${days}\u00a0days`;
	if (change === "new") return [`None in the ${span} before`];
	if (change === "no change") return [`No change on the ${span} before`];
	if (change.startsWith("−")) {
		return [
			h("span", { class: "admin-minus" }, "−"),
			`${change.slice(1)} on the ${span} before`,
		];
	}
	return [`${change} on the ${span} before`];
}

function tiles(report: Report, days: number): HTMLElement {
	return h(
		"dl",
		{ class: "tiles" },
		...TILES.map((tile) => {
			const current = tile.value(report.summary);
			const previous = tile.value(report.previous);
			return h(
				"div",
				{ class: "tile" },
				h("dt", { class: "tile__label" }, tile.label),
				h("dd", { class: "tile__value" }, tile.format(current)),
				h(
					"dd",
					{ class: "tile__change" },
					...comparisonNodes(formatChange(current, previous), days),
				),
			);
		}),
	);
}

function gridlines(ceiling: number, plotHeight: number): SVGGElement {
	return svg(
		"g",
		{ class: "chart__axis", "aria-hidden": "true" },
		...[0, ceiling / 2, ceiling].map((tick) => {
			const y = CHART.top + plotHeight - (tick / ceiling) * plotHeight;
			return svg("line", {
				x1: 0,
				x2: CHART.width,
				y1: y,
				y2: y,
			});
		}),
	);
}

const PLOT_HEIGHT = CHART.height - CHART.top;

function plural(count: number, one: string, many: string): string {
	return `${formatCount(count)} ${count === 1 ? one : many}`;
}

/** Insert `<wbr>` after `/` and `.` so long domains/paths break cleanly on phones. */
function breakableText(text: string): (Node | string)[] {
	const parts = text.split(/(?<=[/.])/);
	const out: (Node | string)[] = [];
	for (let i = 0; i < parts.length; i += 1) {
		const part = parts[i];
		if (!part) continue;
		out.push(part);
		if (i < parts.length - 1) out.push(document.createElement("wbr"));
	}
	return out;
}

/**
 * Visitors per day as columns, with crisp HTML axis labels, an edge-clamped
 * tooltip, and full pointer, touch, and keyboard inspection.
 */
function chart(days: Day[]): HTMLElement {
	const rawCeiling = niceCeiling(
		Math.max(...days.map((day) => day.visitors), 0),
	);
	const ceiling = rawCeiling < 2
		? 2
		: rawCeiling % 2 === 0
		? rawCeiling
		: Math.ceil(rawCeiling / 2) * 2;
	const placed = columns(days, CHART.width, PLOT_HEIGHT, ceiling);
	const total = days.reduce((sum, day) => sum + day.visitors, 0);

	const tooltip = h("div", {
		class: "chart__tooltip",
		role: "presentation",
		hidden: true,
	});
	const live = h("p", { class: "visually-hidden", "aria-live": "polite" });

	const paths = placed.map((column) =>
		svg("path", {
			class: "chart__column",
			d: columnPath({
				...column,
				y: CHART.top + column.y,
			}),
		})
	);

	const label = `Visitors per day: ${
		formatCount(total)
	} in all. The table below lists each day.`;
	const drawing = svg(
		"svg",
		{
			viewBox: `0 0 ${CHART.width} ${CHART.height}`,
			preserveAspectRatio: "none",
			role: "img",
			"aria-label": label,
		},
		gridlines(ceiling, PLOT_HEIGHT),
		...paths,
	);

	const plot = h("div", { class: "chart__plot" });
	let activeIndex = -1;
	let dismissedOnDown = false;
	const lastIndex = Math.max(0, placed.length - 1);

	const summaryOf = (index: number): string => {
		const column = placed[index];
		if (!column) return "";
		return `${formatDay(column.day.day)}: ${
			plural(column.day.visitors, "visitor", "visitors")
		}, ${plural(column.day.pageviews, "page view", "page views")}`;
	};

	const overlay = placed.length > 0
		? h("div", {
			class: "chart__overlay",
			role: "slider",
			tabindex: 0,
			"aria-label": "Inspect daily visitors",
			"aria-valuemin": "1",
			"aria-valuemax": String(placed.length),
			"aria-valuenow": String(placed.length),
			"aria-valuetext": summaryOf(lastIndex),
		})
		: null;

	function clearActive(): void {
		if (activeIndex >= 0) {
			paths[activeIndex]?.removeAttribute("data-active");
		}
		activeIndex = -1;
		tooltip.hidden = true;
	}

	function showIndex(index: number, announceLive: boolean): void {
		const column = placed[index];
		if (!column) return;
		if (activeIndex >= 0 && activeIndex !== index) {
			paths[activeIndex]?.removeAttribute("data-active");
		}
		activeIndex = index;
		paths[index]?.setAttribute("data-active", "");

		const dayText = formatDay(column.day.day);
		const visitorsText = plural(column.day.visitors, "visitor", "visitors");
		const viewsText = plural(column.day.pageviews, "page view", "page views");
		const valueText = `${dayText}: ${visitorsText}, ${viewsText}`;
		overlay?.setAttribute("aria-valuenow", String(index + 1));
		overlay?.setAttribute("aria-valuetext", valueText);
		tooltip.replaceChildren(
			h("strong", {}, dayText),
			h("span", {}, visitorsText),
			h("span", {}, viewsText),
		);
		tooltip.hidden = false;

		const plotWidth = plot.clientWidth;
		const tipWidth = tooltip.offsetWidth;
		const ratio = (column.x + column.width / 2) / CHART.width;
		if (plotWidth > 0 && tipWidth > 0) {
			const half = tipWidth / 2;
			const pad = 4;
			const rawX = ratio * plotWidth;
			const clamped = Math.min(
				Math.max(rawX, half + pad),
				Math.max(half + pad, plotWidth - half - pad),
			);
			tooltip.style.left = `${clamped}px`;
		} else {
			tooltip.style.left = `${ratio * 100}%`;
		}

		if (announceLive) {
			live.textContent = valueText;
		}
	}

	if (overlay) {
		const indexFromClientX = (clientX: number): number => {
			const rect = overlay.getBoundingClientRect();
			if (rect.width <= 0 || placed.length === 0) return 0;
			const ratio = Math.min(
				0.9999,
				Math.max(0, (clientX - rect.left) / rect.width),
			);
			return Math.floor(ratio * placed.length);
		};

		overlay.addEventListener("pointermove", (event) => {
			if (dismissedOnDown) return;
			if (event.pointerType === "mouse" || event.buttons > 0) {
				const idx = indexFromClientX(event.clientX);
				if (idx !== activeIndex || tooltip.hidden) showIndex(idx, false);
			}
		});
		overlay.addEventListener("pointerdown", (event) => {
			if (event.pointerType === "mouse") return;
			const idx = indexFromClientX(event.clientX);
			if (activeIndex === idx && !tooltip.hidden) {
				dismissedOnDown = true;
				clearActive();
			} else {
				dismissedOnDown = false;
				showIndex(idx, true);
			}
		});
		overlay.addEventListener("pointerup", () => {
			dismissedOnDown = false;
		});
		overlay.addEventListener("pointercancel", () => {
			dismissedOnDown = false;
		});
		overlay.addEventListener("pointerleave", (event) => {
			if (event.pointerType === "mouse" && document.activeElement !== overlay) {
				clearActive();
			}
		});
		overlay.addEventListener("focus", () => {
			if (placed.length > 0) {
				showIndex(activeIndex >= 0 ? activeIndex : lastIndex, false);
			}
		});
		overlay.addEventListener("blur", clearActive);
		overlay.addEventListener("keydown", (event) => {
			if (placed.length === 0) return;
			if (event.key === "Escape") {
				event.preventDefault();
				clearActive();
				return;
			}
			const base = activeIndex >= 0 ? activeIndex : lastIndex;
			const target = event.key === "ArrowRight" || event.key === "ArrowUp"
				? Math.min(lastIndex, base + 1)
				: event.key === "ArrowLeft" || event.key === "ArrowDown"
				? Math.max(0, base - 1)
				: event.key === "PageUp"
				? Math.min(lastIndex, base + 7)
				: event.key === "PageDown"
				? Math.max(0, base - 7)
				: event.key === "Home"
				? 0
				: event.key === "End"
				? lastIndex
				: undefined;
			if (target === undefined) return;
			event.preventDefault();
			showIndex(target, false);
		});
	}

	plot.append(drawing, ...(overlay ? [overlay] : []), tooltip);

	// Dismiss touch-pinned or hovered tooltips on outside tap or Escape (WCAG 1.4.13).
	const onOutside = (event: PointerEvent) => {
		if (!plot.isConnected) {
			document.removeEventListener("pointerdown", onOutside);
			return;
		}
		if (!tooltip.hidden && !plot.contains(event.target as Node | null)) {
			clearActive();
		}
	};
	const onEscape = (event: KeyboardEvent) => {
		if (!plot.isConnected) {
			document.removeEventListener("keydown", onEscape);
			return;
		}
		if (event.key === "Escape" && !tooltip.hidden) {
			clearActive();
		}
	};
	document.addEventListener("pointerdown", onOutside);
	document.addEventListener("keydown", onEscape);

	const yAxis = h(
		"div",
		{ class: "chart__y code-label", "aria-hidden": "true" },
		h("span", {}, formatCount(ceiling)),
		h("span", {}, formatCount(ceiling / 2)),
		h("span", {}, "0"),
	);

	const midIndex = placed.length > 2 ? Math.floor((placed.length - 1) / 2) : -1;
	const firstCol = placed[0];
	const midCol = midIndex >= 0 ? placed[midIndex] : undefined;
	const lastCol = placed.length > 1 ? placed[placed.length - 1] : undefined;
	const padLeft = firstCol ? (firstCol.x / CHART.width) * 100 : 0;
	const padRight = lastCol
		? ((CHART.width - (lastCol.x + lastCol.width)) / CHART.width) * 100
		: 0;
	const xAxis = h(
		"div",
		{
			class: "chart__x code-label",
			"aria-hidden": "true",
			style: `padding-left: ${padLeft}%; padding-right: ${padRight}%`,
		},
		firstCol
			? h("span", { class: "chart__x-start" }, formatDay(firstCol.day.day))
			: null,
		midCol
			? h(
				"span",
				{
					class: "chart__x-mid",
					style: `left: ${
						((midCol.x + midCol.width / 2) / CHART.width) * 100
					}%`,
				},
				formatDay(midCol.day.day),
			)
			: null,
		lastCol
			? h("span", { class: "chart__x-end" }, formatDay(lastCol.day.day))
			: null,
	);

	const frame = h("div", { class: "chart__frame" }, yAxis, plot, xAxis);

	return h(
		"figure",
		{ class: "chart" },
		h("figcaption", { class: "panel-title" }, "Visitors per day"),
		frame,
		live,
		dayTable(days),
	);
}

function dayTable(days: Day[]): HTMLElement {
	return h(
		"details",
		{ class: "chart__table" },
		h("summary", {}, "Show each day"),
		h(
			"table",
			{},
			h(
				"thead",
				{},
				h(
					"tr",
					{},
					h("th", { scope: "col" }, "Day"),
					h("th", { scope: "col" }, "Visitors"),
					h("th", { scope: "col" }, "Page views"),
				),
			),
			h(
				"tbody",
				{},
				...days.map((day) =>
					h(
						"tr",
						{},
						h("th", { scope: "row" }, formatDay(day.day)),
						h("td", {}, formatCount(day.visitors)),
						h("td", {}, formatCount(day.pageviews)),
					)
				),
			),
		),
	);
}

/** One top list: each row's share of the leader on a calm pill track. */
function topList(title: string, rows: Count[], empty: string): HTMLElement {
	const most = Math.max(...rows.map((row) => row.count), 1);
	const body = rows.length === 0 ? h("p", { class: "empty" }, empty) : h(
		"table",
		{ class: "top" },
		h(
			"thead",
			{},
			h(
				"tr",
				{},
				h("th", { scope: "col" }, "Name"),
				h("th", { scope: "col" }, "Count"),
				h("th", { scope: "col" }, "Visitors"),
			),
		),
		h(
			"tbody",
			{},
			...rows.map((row) => {
				const share = Math.max(0, Math.min(1, row.count / most));
				return h(
					"tr",
					{ style: `--share: ${share}` },
					h(
						"th",
						{ scope: "row" },
						h(
							"span",
							{ class: "top__name" },
							...breakableText(row.key || "(none)"),
						),
						h(
							"span",
							{ class: "top__track", "aria-hidden": "true" },
							h("span", { class: "top__fill" }),
						),
					),
					h("td", {}, formatCount(row.count)),
					h("td", {}, formatCount(row.visitors)),
				);
			}),
		),
	);
	return h(
		"section",
		{ class: "panel" },
		h("h3", { class: "panel-title" }, title),
		body,
	);
}

/** Draw `report`, covering `days` days, into `root`. */
export function renderReport(
	root: HTMLElement,
	report: Report,
	days: number,
): void {
	const target = need<HTMLElement>(root, "[data-report]");
	const lists = LISTS.map(({ key, title, empty }) =>
		topList(title, report[key], empty)
	);
	const children: Node[] = [
		tiles(report, days),
		chart(report.days),
		h("div", { class: "lists" }, ...lists),
	];
	if (report.truncated) {
		children.push(
			h(
				"p",
				{ class: "note", role: "note" },
				"This period has more events than one report reads, so these counts are low.",
			),
		);
	}

	delete target.dataset["tone"];
	target.replaceChildren(...children);
}
