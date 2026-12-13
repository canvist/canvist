/**
 * Shared clipboard helper with selection fallback when the Clipboard API is
 * unavailable or blocked.
 */
export async function copyWithFallback(
	text: string,
	fallbackTarget?: Node | null,
): Promise<"copied" | "selected"> {
	try {
		await navigator.clipboard.writeText(text);
		return "copied";
	} catch {
		if (fallbackTarget) {
			const range = document.createRange();
			range.selectNodeContents(fallbackTarget);
			const selection = getSelection();
			selection?.removeAllRanges();
			selection?.addRange(range);
		}
		return "selected";
	}
}

/**
 * Reveals any hidden `[data-copy-button]` pills and handles clicks site-wide
 * via one delegated listener, eliminating per-page copy scripts and shared
 * micro-chunks across `/`, `/services/*`, and `/docs/*`.
 */
export function mountCopyButtons(): void {
	for (
		const button of document.querySelectorAll<HTMLButtonElement>(
			"[data-copy-button][hidden]",
		)
	) {
		button.hidden = false;
	}
	const buttonTimers = new WeakMap<HTMLButtonElement, number>();
	const statusTimers = new WeakMap<HTMLElement, number>();
	document.addEventListener("click", async (event) => {
		const targetEl = event.target as HTMLElement | null;
		const button = targetEl?.closest<HTMLButtonElement>("[data-copy-button]");
		if (!button) return;
		const selector = button.dataset["copyTarget"];
		const source = selector
			? document.querySelector<HTMLElement>(selector)
			: button.closest(".docs-code, figure")?.querySelector<HTMLElement>(
				"pre",
			) ??
				null;
		if (!source) return;
		const label = button.querySelector<HTMLElement>("[data-copy-word]");
		const statusSelector = button.dataset["copyStatus"];
		const status = statusSelector
			? document.querySelector<HTMLElement>(statusSelector)
			: button.parentElement?.querySelector<HTMLElement>(
				"[data-copy-status]",
			) ??
				null;
		const outcome = await copyWithFallback(
			(source.innerText ?? source.textContent ?? "").replace(/\n$/, ""),
			source,
		);
		if (label) label.textContent = outcome === "copied" ? "Copied" : "Selected";
		if (status) {
			const message = outcome === "copied"
				? (button.dataset["copyCopied"] ?? "Code copied to clipboard")
				: (button.dataset["copySelected"] ??
					"Code selected — press Ctrl+C or Cmd+C to copy");
			status.textContent = "";
			requestAnimationFrame(() => {
				status.textContent = message;
			});
			clearTimeout(statusTimers.get(status));
			statusTimers.set(
				status,
				window.setTimeout(() => {
					status.textContent = "";
				}, 1800),
			);
		}
		clearTimeout(buttonTimers.get(button));
		buttonTimers.set(
			button,
			window.setTimeout(() => {
				if (label) label.textContent = "Copy";
			}, 1600),
		);
	});
}
