import { mountEverywhere } from "./everywhere.ts";
import { settleChips } from "./motion.ts";
import { mountPixelDemo } from "./pixel-demo.ts";

const pixel = document.querySelector<HTMLElement>("[data-pixel-demo]");
if (pixel) mountPixelDemo(pixel);

const everywhere = document.querySelector<HTMLElement>("[data-everywhere]");
if (everywhere) mountEverywhere(everywhere);

const together = document.querySelector<HTMLElement>("[data-together]");
if (together) {
	const observer = new IntersectionObserver(
		(entries) => {
			if (!entries.some((entry) => entry.isIntersecting)) return;
			observer.disconnect();
			void import("./together.ts").then(({ mountTogether }) =>
				mountTogether(together)
			);
		},
		{ rootMargin: "200px 0px" },
	);
	observer.observe(together);
}

settleChips(document.querySelectorAll<HTMLElement>("[data-settle]"));
