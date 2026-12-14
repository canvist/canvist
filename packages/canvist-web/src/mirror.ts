/**
 * The accessibility mirror: the document as semantic HTML, visually hidden
 * beside the canvas, so screen readers and find-in-page tools can read
 * what the canvas paints.
 *
 * @module
 */

const IDLE_TIMEOUT_MS = 500;

/** A visually hidden copy of the document for assistive technology. */
export class AccessibilityMirror {
	readonly #element: HTMLDivElement;
	readonly #render: () => string;
	#pending = 0;
	#lastHtml = "";

	constructor(parent: HTMLElement, label: string, render: () => string) {
		this.#render = render;
		this.#element = parent.ownerDocument.createElement("div");
		this.#element.className = "cv-mirror";
		this.#element.setAttribute("role", "document");
		this.#element.setAttribute("aria-label", label);
		Object.assign(this.#element.style, {
			position: "absolute",
			width: "1px",
			height: "1px",
			margin: "-1px",
			padding: "0",
			border: "0",
			overflow: "hidden",
			clipPath: "inset(50%)",
			whiteSpace: "nowrap",
		});
		parent.append(this.#element);
		this.schedule();
	}

	/** The document changed: refresh when the browser is next idle. */
	schedule(): void {
		if (this.#pending !== 0) return;

		this.#pending = typeof requestIdleCallback === "function"
			? requestIdleCallback(() => this.refresh(), { timeout: IDLE_TIMEOUT_MS })
			: window.setTimeout(() => this.refresh(), IDLE_TIMEOUT_MS);
	}

	/** Refresh now, patching only changed top-level blocks when possible. */
	refresh(): void {
		this.#cancel();
		const html = this.#render();

		if (html === this.#lastHtml) return;
		this.#lastHtml = html;

		const live = this.#element.firstElementChild;

		if (live?.className === "cv-doc") {
			const tpl = this.#element.ownerDocument.createElement("template");
			tpl.innerHTML = html;
			const next = tpl.content.firstElementChild;

			if (next?.className === "cv-doc") {
				patchChildren(live, next);

				return;
			}
		}

		this.#element.innerHTML = html;
	}

	dispose(): void {
		this.#cancel();
		this.#element.remove();
	}

	#cancel(): void {
		if (this.#pending === 0) return;

		if (typeof cancelIdleCallback === "function") {
			cancelIdleCallback(this.#pending);
		} else {
			clearTimeout(this.#pending);
		}

		this.#pending = 0;
	}
}

function patchChildren(live: Element, next: Element): void {
	const oldNodes = live.childNodes;
	const newNodes = Array.from(next.childNodes);
	const start = sharedPrefix(oldNodes, newNodes);
	const suffix = sharedSuffix(oldNodes, newNodes, start);
	const oldEnd = oldNodes.length - suffix;
	const newEnd = newNodes.length - suffix;
	const overlap = Math.min(oldEnd - start, newEnd - start);

	for (let i = 0; i < overlap; i += 1) {
		live.replaceChild(newNodes[start + i]!, oldNodes[start + i]!);
	}

	for (let remove = oldEnd - start - overlap; remove > 0; remove -= 1) {
		live.removeChild(oldNodes[start + overlap]!);
	}

	const anchor = oldNodes[start + overlap] ?? null;

	for (let i = start + overlap; i < newEnd; i += 1) {
		live.insertBefore(newNodes[i]!, anchor);
	}
}

function sharedPrefix(
	oldNodes: NodeListOf<ChildNode>,
	newNodes: ChildNode[],
): number {
	let i = 0;

	while (
		i < oldNodes.length && i < newNodes.length &&
		oldNodes[i]!.isEqualNode(newNodes[i]!)
	) {
		i += 1;
	}

	return i;
}

function sharedSuffix(
	oldNodes: NodeListOf<ChildNode>,
	newNodes: ChildNode[],
	start: number,
): number {
	let n = 0;
	const max = Math.min(oldNodes.length, newNodes.length) - start;

	while (
		n < max &&
		oldNodes[oldNodes.length - 1 - n]!.isEqualNode(
			newNodes[newNodes.length - 1 - n]!,
		)
	) {
		n += 1;
	}

	return n;
}
