/**
 * Building the dashboard's DOM from data. Text always goes in as text
 * nodes, never as HTML, so nothing a visitor or Stripe sends can run.
 */

type Child = Node | string | number | null | undefined | false;
type Attributes = Record<string, string | number | boolean | undefined>;

function apply(
	element: Element,
	attributes: Attributes,
	children: Child[],
): void {
	for (const [name, value] of Object.entries(attributes)) {
		if (value === undefined || value === false) continue;
		element.setAttribute(name, value === true ? "" : String(value));
	}
	for (const child of children) {
		if (child === null || child === undefined || child === false) continue;
		element.append(typeof child === "number" ? String(child) : child);
	}
}

/** An HTML element with `attributes` and `children`. */
export function h<K extends keyof HTMLElementTagNameMap>(
	tag: K,
	attributes: Attributes = {},
	...children: Child[]
): HTMLElementTagNameMap[K] {
	const element = document.createElement(tag);
	apply(element, attributes, children);
	return element;
}

/** An SVG element with `attributes` and `children`. */
export function svg<K extends keyof SVGElementTagNameMap>(
	tag: K,
	attributes: Attributes = {},
	...children: Child[]
): SVGElementTagNameMap[K] {
	const element = document.createElementNS("http://www.w3.org/2000/svg", tag);
	apply(element, attributes, children);
	return element;
}

/** The element matching `selector` under `root`; missing markup is a bug. */
export function need<T extends Element>(root: ParentNode, selector: string): T {
	const element = root.querySelector<T>(selector);
	if (!element) throw new Error(`admin markup is missing ${selector}`);
	return element;
}

/**
 * Show `message` in a live region, as an error or a confirmation.
 * Keeps `role` static (avoiding AT role-mutation glitches) and varies an
 * invisible suffix on repeated errors so screen readers re-announce without
 * ever clearing `aria-describedby` text before `.focus()`.
 */
export function announce(
	region: HTMLElement,
	message: string,
	tone: "info" | "error" = "info",
): void {
	region.dataset["tone"] = tone;
	if (region.textContent === message && message !== "") {
		region.textContent = `${message}\u00a0`;
		return;
	}
	region.textContent = message;
}

/** Clear a live message region without leaving a stale banner behind. */
export function clearAnnouncement(region: HTMLElement): void {
	delete region.dataset["tone"];
	region.textContent = "";
}

/** Show an error message inside a data container with an inline retry action. */
export function showRetryError(
	target: HTMLElement,
	message: string,
	retry: () => void | Promise<void>,
): void {
	const hadFocus = target.contains(document.activeElement);
	const button = h(
		"button",
		{ type: "button", class: "admin-retry" },
		"Try again",
	);
	button.addEventListener("click", () => {
		button.disabled = true;
		button.setAttribute("aria-busy", "true");
		button.textContent = "Retrying…";
		void retry();
	});
	delete target.dataset["tone"];
	const isLiveRegion = target.getAttribute("role") === "status" ||
		target.getAttribute("role") === "alert" ||
		target.hasAttribute("aria-live");
	target.replaceChildren(
		h(
			"div",
			{ class: "admin-error", role: isLiveRegion ? undefined : "alert" },
			h("p", {}, message),
			button,
		),
	);
	if (hadFocus) button.focus();
}
