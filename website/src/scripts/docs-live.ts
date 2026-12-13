import type { Realm } from "../sandbox/modules.ts";

/**
 * Delegated activation for the build-time Run buttons on the docs' live
 * samples (`<pre data-live>`). The sandbox, its editor, and canvist's
 * WebAssembly load only when a reader hovers, focuses, or clicks a Run button,
 * so pages cost nothing extra until then.
 */

const loadSandbox = () => import("../sandbox/live-sample.ts");

export function enhanceLiveSamples(): void {
	const article = document.querySelector<HTMLElement>(".docs-article");
	if (!article) return;

	let warmed = false;
	const warm = (event: Event) => {
		if (warmed) return;
		const target = event.target as HTMLElement | null;
		if (!target?.closest(".docs-run")) return;
		warmed = true;
		article.removeEventListener("pointerover", warm);
		article.removeEventListener("focusin", warm);
		void loadSandbox();
	};
	article.addEventListener("pointerover", warm);
	article.addEventListener("focusin", warm);

	article.addEventListener("click", async (event) => {
		const target = event.target as HTMLElement | null;
		const run = target?.closest<HTMLButtonElement>(".docs-run");
		if (!run || run.disabled) return;
		const frame = run.closest<HTMLElement>(".docs-code");
		const pre = frame?.querySelector<HTMLPreElement>("pre[data-live]");
		const realm = realmOf(pre?.dataset["live"]);
		if (!frame || !pre || realm === undefined) return;
		const runWord = run.firstElementChild as HTMLElement | null;

		run.disabled = true;
		run.setAttribute("aria-busy", "true");
		if (runWord) runWord.textContent = "Loading…";
		try {
			const { mountLiveSample } = await loadSandbox();
			run.remove();
			mountLiveSample({ frame, pre, realm, html: markupBefore(frame) });
		} catch (error) {
			console.error(error);
			run.disabled = false;
			run.removeAttribute("aria-busy");
			if (runWord) runWord.textContent = "Retry";
		}
	});
}

function realmOf(value: string | undefined): Realm | undefined {
	return value === "server" || value === "browser" ? value : undefined;
}

/** The `html` sample a browser sample runs against: the nearest one before it in its section. */
function markupBefore(frame: HTMLElement): string | undefined {
	for (
		let node = frame.previousElementSibling;
		node !== null;
		node = node.previousElementSibling
	) {
		if (/^H[1-4]$/.test(node.tagName) || node.matches(".docs-h")) {
			return undefined;
		}
		const html = node.matches(".docs-code")
			? node.querySelector<HTMLElement>('pre[data-language="html"]')
			: null;
		if (html) return html.innerText.replace(/\n$/, "");
	}
	return undefined;
}
