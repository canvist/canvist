import { prefersReducedMotion, trackVisibility } from "./motion.ts";

const AUTO_ADVANCE_MS = 2800;

/**
 * "Everywhere": the platform pills are an ARIA tab list over one device
 * frame whose shape changes per host. Selecting a host animates the incoming
 * frame (opacity and transform only). With motion allowed, the hosts advance
 * on a timer once round, back to the first, while the stage is on screen and
 * nobody is pointing at or focused in the section. A visible button pauses
 * or replays the tour (WCAG 2.2.2), and picking a host ends it.
 */
export function mountEverywhere(root: HTMLElement): void {
	const tabs = [...root.querySelectorAll<HTMLButtonElement>("[data-host]")];
	const frame = root.querySelector<HTMLElement>("[data-device]");
	const label = root.querySelector<HTMLElement>("[data-device-label]");
	if (tabs.length === 0 || !frame) {
		throw new Error("Everywhere section markup is incomplete");
	}

	let current = 0;
	let userChose = false;
	let timer: number | undefined;
	let kickoff: number | undefined;
	let transition: Animation | undefined;
	const toggle = root.querySelector<HTMLButtonElement>("[data-tour-toggle]");
	const toggleLabel = toggle?.querySelector<HTMLElement>("[data-tour-label]");

	function select(index: number, focus = false): void {
		const tab = tabs[index];
		if (!tab || !frame) return;
		const changed = index !== current;
		current = index;
		for (const [i, other] of tabs.entries()) {
			other.setAttribute("aria-selected", String(i === index));
			other.tabIndex = i === index ? 0 : -1;
		}
		const host = tab.dataset["host"] ?? "web";
		const name = tab.dataset["hostName"] ?? host;
		frame.dataset["device"] = host;
		frame.toggleAttribute("data-phone", tab.hasAttribute("data-phone"));
		frame.setAttribute("aria-labelledby", tab.id);
		if (label) {
			label.textContent = `The same note, painted by canvist on ${name}.`;
		}
		if (
			changed && !prefersReducedMotion() && typeof frame.animate === "function"
		) {
			transition?.cancel();
			transition = frame.animate(
				[
					{ opacity: 0, transform: "translateY(0.75rem) scale(0.97)" },
					{ opacity: 1, transform: "none" },
				],
				{
					duration: 280,
					easing: "cubic-bezier(0.22, 1, 0.36, 1)",
				},
			);
		}
		if (focus) tab.focus();
	}

	function choose(index: number, focus = false): void {
		userChose = true;
		clearTimeout(kickoff);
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

	function advance(): void {
		steps += 1;
		select((current + 1) % tabs.length);
		if (steps >= tabs.length) {
			stopped = true;
			run();
		}
	}

	function run(prompt = false): void {
		clearTimeout(kickoff);
		clearInterval(timer);
		showRunning(!stopped && !userChose);
		if (!onScreen || held || stopped || userChose) return;
		if (prompt) {
			kickoff = window.setTimeout(() => {
				if (!onScreen || held || stopped || userChose) return;
				advance();
				if (!stopped && !userChose) {
					timer = window.setInterval(advance, AUTO_ADVANCE_MS);
				}
			}, 250);
			return;
		}
		timer = window.setInterval(advance, AUTO_ADVANCE_MS);
	}

	if (toggle) {
		toggle.hidden = false;
		toggle.addEventListener("click", () => {
			if (stopped || userChose) {
				// Play: advance right away so the click gives visible feedback, then step round once.
				stopped = false;
				userChose = false;
				steps = 0;
				run(true);
				return;
			}
			stopped = true;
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
