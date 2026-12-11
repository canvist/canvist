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
