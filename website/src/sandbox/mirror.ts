const RELEVANT_SELECTOR = "h1,h2,h3,h4,h5,h6,.cv-check";

function isTaskItem(node: Node | null): boolean {
	const el = node instanceof Element ? node : node?.parentElement ?? null;
	const item = el?.closest("li");
	return item != null && item.querySelector(".cv-check") !== null;
}

function nodeIsRelevant(node: Node): boolean {
	return node instanceof Element &&
		(node.matches(RELEVANT_SELECTOR) ||
			node.querySelector(RELEVANT_SELECTOR) !== null);
}

function isRelevant(records: readonly MutationRecord[]): boolean {
	for (const record of records) {
		if (record.type === "characterData") {
			if (isTaskItem(record.target)) return true;
			continue;
		}
		if (isTaskItem(record.target)) return true;
		for (const node of record.addedNodes) {
			if (nodeIsRelevant(node)) return true;
		}
		for (const node of record.removedNodes) {
			if (nodeIsRelevant(node)) return true;
		}
	}
	return false;
}

/**
 * The editor's screen-reader copy of the document sits under the page's own
 * headings (the preview and the Browser frame are under an h3), and its task
 * checkboxes carry no name. Until the engine's mirror does both itself, the
 * copy's top heading level nests one under the page's (h4) and each checkbox
 * is named by its task's text, again whenever relevant nodes change.
 *
 * Returns a cleanup function that disconnects the observer and cancels any
 * queued update.
 */
export function fitMirror(host: HTMLElement): () => void {
	let mirror = host.querySelector<HTMLElement>(".cv-mirror");
	let scheduled = 0;

	const apply = () => {
		scheduled = 0;
		const scope = mirror ?? host.querySelector<HTMLElement>(".cv-mirror");
		if (!scope) return;
		const headings = [
			...scope.querySelectorAll("h1,h2,h3,h4,h5,h6"),
		];
		// The document's top level becomes h4, one under the page's h3; the
		// levels below it keep their steps.
		if (headings.length > 0) {
			const top = Math.min(
				...headings.map((heading) => Number(heading.tagName.slice(1))),
			);
			for (const heading of headings) {
				const level = Math.min(6, Number(heading.tagName.slice(1)) - top + 4);
				if (heading.getAttribute("aria-level") !== String(level)) {
					heading.setAttribute("aria-level", String(level));
				}
			}
		}
		for (const check of scope.querySelectorAll<HTMLInputElement>(".cv-check")) {
			const item = check.closest("li");
			const text =
				(item?.querySelector(":scope > p") ?? item)?.textContent?.trim() ?? "";
			const name = text === "" ? "Task" : text;
			if (check.getAttribute("aria-label") !== name) {
				check.setAttribute("aria-label", name);
			}
		}
	};

	const schedule = () => {
		if (scheduled !== 0) return;
		scheduled = requestAnimationFrame(apply);
	};

	const observeMirror = (target: HTMLElement) => {
		mirror = target;
		observer.disconnect();
		// Child and text changes only: the attributes set here don't wake it again.
		observer.observe(target, {
			childList: true,
			subtree: true,
			characterData: true,
		});
	};

	const observer = new MutationObserver((records) => {
		if (!mirror) {
			const found = host.querySelector<HTMLElement>(".cv-mirror");
			if (!found) return;
			observeMirror(found);
			apply();
			return;
		}
		if (isRelevant(records)) schedule();
	});

	if (mirror) {
		apply();
		observeMirror(mirror);
	} else {
		observer.observe(host, { childList: true });
	}

	return () => {
		observer.disconnect();
		if (scheduled !== 0) {
			cancelAnimationFrame(scheduled);
			scheduled = 0;
		}
	};
}
