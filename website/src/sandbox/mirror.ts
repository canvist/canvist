/**
 * The editor's screen-reader copy of the document sits under the page's own
 * headings (the preview and the Browser frame are under an h3), and its task
 * checkboxes carry no name. Until the engine's mirror does both itself, the
 * copy's top heading level nests one under the page's (h4) and each checkbox
 * is named by its task's text, again whenever the copy changes.
 */
export function fitMirror(host: HTMLElement): void {
	const apply = () => {
		const headings = [
			...host.querySelectorAll(".cv-mirror :is(h1, h2, h3, h4, h5, h6)"),
		];
		// The document's top level becomes h4, one under the page's h3; the
		// levels below it keep their steps.
		const top = Math.min(
			...headings.map((heading) => Number(heading.tagName.slice(1))),
		);
		for (const heading of headings) {
			const level = Math.min(6, Number(heading.tagName.slice(1)) - top + 4);
			if (heading.getAttribute("aria-level") !== String(level)) {
				heading.setAttribute("aria-level", String(level));
			}
		}
		for (
			const check of host.querySelectorAll<HTMLInputElement>(
				".cv-mirror .cv-check",
			)
		) {
			const item = check.closest("li");
			const text =
				(item?.querySelector(":scope > p") ?? item)?.textContent?.trim() ?? "";
			const name = text === "" ? "Task" : text;
			if (check.getAttribute("aria-label") !== name) {
				check.setAttribute("aria-label", name);
			}
		}
	};
	apply();
	// Child and text changes only: the attributes set here don't wake it again.
	new MutationObserver(apply).observe(host, {
		childList: true,
		subtree: true,
		characterData: true,
	});
}
