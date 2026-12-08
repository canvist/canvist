import {
	colorScheme,
	prefersReducedMotion,
	trackVisibility,
} from "./motion.ts";
import { type NetworkHints, riveWorthLoading } from "./network.ts";

/**
 * The hero's Wet Caret. The static lockup is in the HTML; under
 * `motion-ok` it starts unpainted with the caret waiting at the left.
 *
 * - When Rive loads within `RIVE_DEADLINE_MS`, its canvas takes over and the
 *   caret paints the wordmark, lets the drip fall and blinks a few times.
 *   Then the still lockup, caret solid, replaces it, so nothing blinks past
 *   five seconds.
 * - Otherwise the CSS stroke in Hero.astro paints it (it also starts on its
 *   own after a delay, so the page never depends on this script).
 * - On a slow or metered connection, or a low-memory device, Rive's 300 KB
 *   (its runtime, WebAssembly and scene) is never fetched: the CSS stroke
 *   paints at once. `riveWorthLoading` decides; browsers that report nothing
 *   about the connection (Safari, Firefox) still get Rive.
 * - Under reduced motion nothing animates: the lockup is simply there.
 */

/** Names inside website/public/rive/wet-caret.riv (see website/rive/). */
const RIVE_SRC = "/rive/wet-caret.riv";
const STATE_MACHINE = "Lockup";
const ARTBOARDS = { light: "Light", dark: "Dark" } as const;
const RIVE_DEADLINE_MS = 2200;
/**
 * How long Rive plays after it paints before the still lockup, caret solid,
 * takes over. The stroke and drip land in about 1.5 s, and the caret has to
 * stop blinking within five seconds of the page loading (WCAG 2.2.2).
 */
const RIVE_MIN_PLAY_MS = 2600;
const BLINK_LIMIT_MS = 5000;
/** The canvas's fade out over the still lockup (Hero.astro). */
const HANDOFF_MS = 280;

type StageState = "waiting" | "rive" | "css" | "static";

function idle(callback: () => void): void {
	if ("requestIdleCallback" in window) {
		requestIdleCallback(callback, { timeout: 400 });
	} else setTimeout(callback, 1);
}

export function mountHero(stage: HTMLElement): void {
	const canvas = stage.querySelector<HTMLCanvasElement>("[data-hero-rive]");
	if (!canvas) throw new Error("Hero stage has no Rive canvas");
	const surface = canvas;

	// The hero section mirrors the state, so the fan behind the film can wait
	// for the paint.
	const hero = stage.closest<HTMLElement>(".hero");
	const setState = (state: StageState) => {
		stage.dataset["state"] = state;
		if (hero) hero.dataset["paint"] = state;
	};

	if (prefersReducedMotion()) {
		setState("static");
		return;
	}

	if (!riveWorthLoading(navigator as NetworkHints)) {
		setState("css");
		return;
	}

	let settled = false;
	const startedAt = performance.now();
	const deadline = setTimeout(() => {
		if (settled) return;
		settled = true;
		setState("css");
	}, RIVE_DEADLINE_MS);

	const start = async () => {
		const [
			{ Rive, Layout, Fit, Alignment, RuntimeLoader },
			{ default: wasmUrl },
		] = await Promise.all([
			import("@rive-app/canvas-lite"),
			import("@rive-app/canvas-lite/rive.wasm?url"),
		]);
		RuntimeLoader.setWasmUrl(wasmUrl);
		if (settled) return;

		const rive = new Rive({
			src: RIVE_SRC,
			canvas: surface,
			artboard: ARTBOARDS[colorScheme()],
			stateMachine: STATE_MACHINE,
			layout: new Layout({ fit: Fit.Contain, alignment: Alignment.CenterLeft }),
			autoplay: true,
			shouldDisableRiveListeners: true,
			isTouchScrollEnabled: true,
			onLoad: () => {
				if (settled) {
					rive.cleanup();
					return;
				}
				settled = true;
				clearTimeout(deadline);
				fitSurface();
				setState("rive");
				const rest = Math.max(
					RIVE_MIN_PLAY_MS,
					BLINK_LIMIT_MS - performance.now(),
				);
				setTimeout(() => {
					if (stage.dataset["state"] !== "rive") return;
					// Only the stage changes: the fan behind the film keeps
					// following the Rive paint it started with. The canvas fades
					// out over the still master (Hero.astro), then goes.
					stage.dataset["state"] = "static";
					setTimeout(() => {
						observer.disconnect();
						rive.cleanup();
					}, HANDOFF_MS);
				}, rest);
				stage.dataset["riveMs"] = String(
					Math.round(performance.now() - startedAt),
				);
			},
			onLoadError: () => {
				if (settled) return;
				settled = true;
				clearTimeout(deadline);
				setState("css");
			},
		});

		trackVisibility(stage, (visible) => {
			if (stage.dataset["state"] !== "rive") return;
			if (visible) rive.play();
			else rive.pause();
		});
		/*
		 * Size the drawing surface to the canvas's own box, rounding up. Rive's
		 * resizer floors the height (215.9 px becomes 215), which paints the
		 * wordmark 0.4% narrower than the still master and makes it grow a few
		 * pixels at the handover. Rounding both sides up keeps the two within a
		 * fraction of a pixel.
		 */
		function fitSurface(): void {
			const box = surface.getBoundingClientRect();
			const dpr = Math.min(devicePixelRatio || 1, 3);
			surface.width = Math.ceil(box.width * dpr);
			surface.height = Math.ceil(box.height * dpr);
			rive.resizeToCanvas();
		}
		const observer = new ResizeObserver(() => fitSurface());
		observer.observe(surface);
		// The painted artboard is per theme. After a switch, the static master
		// (already themed by CSS) is the honest, instant answer.
		document.addEventListener("canvist:theme", () => {
			observer.disconnect();
			rive.cleanup();
			stage.dataset["state"] = "static";
		}, { once: true });
	};

	const begin = () => idle(() => void start().catch(() => setState("css")));
	if (document.readyState === "complete") begin();
	else addEventListener("load", begin, { once: true });
}
