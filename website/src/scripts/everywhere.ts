import type { Platform } from "../data/platforms.ts";
import { prefersReducedMotion, trackVisibility } from "./motion.ts";

const AUTO_ADVANCE_MS = 2800;

/**
 * "Everywhere": the platform pills are an ARIA tab list over a stack of
 * device frames. Selecting a host crossfades its frame in (opacity and
 * transform only, in CSS). With motion allowed, the hosts advance on a timer
 * once round, back to the first, while the stage is on screen and nobody is
 * pointing at or focused in the section. A visible button pauses or replays
 * the tour (WCAG 2.2.2), and picking a host ends it.
 */
export function mountEverywhere(
	root: HTMLElement,
	platforms: Platform[],
): void {
	const tabs = [...root.querySelectorAll<HTMLButtonElement>("[data-host]")];
	const frames = [...root.querySelectorAll<HTMLElement>("[data-device]")];
	if (tabs.length !== platforms.length || frames.length !== platforms.length) {
		throw new Error("Everywhere section markup is incomplete");
	}

	let current = 0;
	let userChose = false;
	let timer: number | undefined;
	const toggle = root.querySelector<HTMLButtonElement>("[data-tour-toggle]");
	const toggleLabel = toggle?.querySelector<HTMLElement>("[data-tour-label]");

	function select(index: number, focus = false): void {
		const tab = tabs[index];
		if (!tab) return;
		current = index;
		for (const [i, other] of tabs.entries()) {
			other.setAttribute("aria-selected", String(i === index));
			other.tabIndex = i === index ? 0 : -1;
		}
		for (const [i, frame] of frames.entries()) frame.hidden = i !== index;
		if (focus) tab.focus();
	}

	function choose(index: number, focus = false): void {
		userChose = true;
		clearInterval(timer);
		showRunning(false);
		select(index, focus);
	}

	function showRunning(running: boolean): void {
		if (!toggle || !toggleLabel) return;
		toggle.toggleAttribute("data-running", running);
		toggleLabel.textContent = running ? "Pause the tour" : "Play the tour";
	}

	for (const [index, tab] of tabs.entries()) {
		tab.addEventListener("click", () => choose(index));
		tab.addEventListener("keydown", (event) => {
			const last = tabs.length - 1;
			const next = {
				ArrowRight: current === last ? 0 : current + 1,
				ArrowDown: current === last ? 0 : current + 1,
				ArrowLeft: current === 0 ? last : current - 1,
				ArrowUp: current === 0 ? last : current - 1,
				Home: 0,
				End: last,
			}[event.key];
			if (next === undefined) return;
			event.preventDefault();
			choose(next, true);
		});
	}

	if (prefersReducedMotion()) return;

	// The tour pauses while a pointer or keyboard focus is on the section, so
	// nothing moves under someone reading it. It goes round once and rests on
	// the first host; the button pauses it or plays it again.
	let onScreen = false;
	let held = false;
	let stopped = false;
	let steps = 0;

	function run(): void {
		clearInterval(timer);
		showRunning(!stopped && !userChose);
		if (!onScreen || held || stopped || userChose) return;
		timer = window.setInterval(() => {
			steps += 1;
			select((current + 1) % platforms.length);
			if (steps >= platforms.length) {
				stopped = true;
				run();
			}
		}, AUTO_ADVANCE_MS);
	}

	if (toggle) {
		toggle.hidden = false;
		toggle.addEventListener("click", () => {
			if (stopped || userChose) {
				// Play: from the next host, once round again.
				stopped = false;
				userChose = false;
				steps = 0;
			} else {
				stopped = true;
			}
			run();
		});
	}

	// Held while a pointer is over the frames, or focus is on the host tabs.
	const stage = root.querySelector<HTMLElement>(".stage") ?? root;
	const list = root.querySelector<HTMLElement>("[role=tablist]") ?? root;
	const update = () => {
		held = stage.matches(":hover") || list.contains(document.activeElement);
		run();
	};
	stage.addEventListener("pointerenter", update);
	stage.addEventListener("pointerleave", update);
	list.addEventListener("focusin", update);
	list.addEventListener("focusout", () => requestAnimationFrame(update));

	trackVisibility(stage, (visible) => {
		onScreen = visible;
		run();
	});
}
