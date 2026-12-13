/**
 * Docs "On this page" scroll-spy and lazy narrow-screen inline TOC cloning.
 *
 * The current section is the last heading whose top has passed a reading line
 * just below the sticky docs bar. On narrow screens, opening the inline
 * `<details data-docs-toc-inline>` clones the aside list on demand so the
 * heading list is only emitted once in the HTML.
 */
export function mountDocsToc(): void {
	const sourceList = document.querySelector<HTMLUListElement>(
		"[data-docs-toc]",
	);
	const links = sourceList
		? [...sourceList.querySelectorAll<HTMLAnchorElement>("a")]
		: [];
	const headings = [
		...new Set(links.map((link) => decodeURIComponent(link.hash.slice(1)))),
	]
		.map((id) => document.getElementById(id))
		.filter((heading): heading is HTMLElement => heading !== null);

	let current: string | undefined;
	let queued = false;
	let tops: number[] = [];
	let maxScroll = 0;

	const inlineToc = document.querySelector<HTMLDetailsElement>(
		"[data-docs-toc-inline]",
	);
	if (inlineToc && sourceList) {
		let cloned = false;
		inlineToc.addEventListener("toggle", () => {
			if (cloned || !inlineToc.open) return;
			cloned = true;
			const clone = sourceList.cloneNode(true) as HTMLUListElement;
			inlineToc.append(clone);
			for (const link of clone.querySelectorAll<HTMLAnchorElement>("a")) {
				if (decodeURIComponent(link.hash.slice(1)) === current) {
					link.setAttribute("aria-current", "true");
				} else {
					link.removeAttribute("aria-current");
				}
				links.push(link);
			}
		});
	}

	function measure(): void {
		const scroll = scrollY;
		tops = headings.map((heading) =>
			heading.getBoundingClientRect().top + scroll
		);
		maxScroll = document.documentElement.scrollHeight - innerHeight - 2;
	}

	function activeId(): string | undefined {
		const y = scrollY;
		// At the bottom the last section is current, but only once the reader has
		// scrolled: a page that opens at the top is on its first section.
		if (y > 0 && y >= maxScroll) return headings.at(-1)?.id;
		const threshold = y + Math.min(innerHeight * 0.3, 160);
		// Above the first heading, the reader is still headed into it.
		let active = headings[0]?.id;
		for (let i = 0; i < headings.length; i++) {
			if (tops[i]! > threshold) break;
			active = headings[i]!.id;
		}
		return active;
	}

	function update(): void {
		queued = false;
		const next = activeId();
		if (next === current) return;
		current = next;
		for (const link of links) {
			if (decodeURIComponent(link.hash.slice(1)) === next) {
				link.setAttribute("aria-current", "true");
			} else {
				link.removeAttribute("aria-current");
			}
		}
	}

	function schedule(): void {
		if (queued) return;
		queued = true;
		requestAnimationFrame(update);
	}

	if (headings.length > 0) {
		const remeasure = () => {
			measure();
			schedule();
		};
		measure();
		addEventListener("scroll", schedule, { passive: true });
		addEventListener("resize", remeasure, { passive: true });
		const article = document.querySelector(".docs-article");
		if (article && typeof ResizeObserver !== "undefined") {
			new ResizeObserver(remeasure).observe(article);
		}
		void document.fonts.ready.then(remeasure);
		update();
	}
}
