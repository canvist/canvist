import {
	onColorSchemeChange,
	prefersReducedMotion,
	resolveColor,
	trackVisibility,
} from "./motion.ts";

/**
 * "Together": a simulated room where four carets converge on one sentence
 * and type into it at once. Each insertion maps every other caret through
 * it, the way canvist maps selections through remote steps, so carets after
 * an insertion shift right and nobody's cursor jumps.
 *
 * Painted on a canvas, like the editor itself. When the room first comes
 * into view the carets appear where they will type (a fade and a 4 px
 * settle, never a flight across the page), then type on a clock; the loop
 * runs only while the room is visible and repaints only when something
 * changed. The sentence plays `PASSES` times (once: under six seconds),
 * fading out between passes. Shortly after the edits merge, the name flags
 * and carets fade out and the space held for the flags closes, so the room
 * rests as a plain paragraph and nothing moves for long (WCAG 2.2.2). The
 * layout hangs from the top: the title and the lines above the shared line
 * never move, and only the lines below it close up.
 *
 * Name flags never cover text: they fade in once each caret has landed, the
 * shared line has two flags' height of clear space above it while they
 * show, and a flag that would collide with another flips to the caret's
 * left before it rises one level. Flag labels are Ink on the three light
 * presence colours and white on Paint, all at least 4.5:1.
 */

interface Actor {
	name: string;
	color: string;
	/** Where in BASE this actor's edit lands; ties resolve in actor order. */
	anchor: number;
	insert: string;
	/** Typing starts this long after the carets have met. */
	delayMs: number;
	msPerChar: number;
	/** The flag label's colour on `color` (at least 4.5:1). */
	label: string;
}

const BASE = "Meet at the canvas.";
const FINAL = "Meet me at the big blue canvas tonight.";

const ACTORS: Actor[] = [
	{
		name: "You",
		color: "#3B2CF5",
		anchor: 5,
		insert: "me ",
		delayMs: 200,
		msPerChar: 130,
		label: "#FFFFFF",
	},
	{
		name: "Ada",
		color: "#E5484D",
		anchor: 12,
		insert: "big ",
		delayMs: 500,
		msPerChar: 150,
		label: "#17141F",
	},
	{
		name: "Mei",
		color: "#0E9384",
		anchor: 12,
		insert: "blue ",
		delayMs: 900,
		msPerChar: 120,
		label: "#17141F",
	},
	{
		name: "Kofi",
		color: "#C07A00",
		anchor: 18,
		insert: " tonight",
		delayMs: 1400,
		msPerChar: 110,
		label: "#17141F",
	},
];

const FILLER_BEFORE = [
	"Saturday at the studio",
	"Bring brushes, rollers and the big sheets.",
];
const FILLER_AFTER = ["Nobody leaves until the drips are dry."];
const HOLD_MS = 2600;
/** The carets fade in and settle 4 px onto the line over this long. */
const APPROACH_MS = 420;
const PASSES = 1;
/** Matches `--dur-2`, the canvas's opacity transition (Together.astro). */
const FADE_MS = 280;
/** Flags fade in over this long once the carets have landed. */
const FLAG_FADE_MS = 220;
/** After the edits merge, the room waits this long, then comes to rest. */
const REST_DELAY_MS = 1500;
/** The rest: flags and carets fade out, the flag space closes. */
const REST_MS = 520;
const RESTING_CARET = 0;

interface Caret {
	actor: Actor;
	offset: number;
	typed: number;
}

interface Room {
	text: string;
	carets: Caret[];
}

function freshRoom(): Room {
	return {
		text: BASE,
		carets: ACTORS.map((actor) => ({ actor, offset: actor.anchor, typed: 0 })),
	};
}

/** Inserts one character for `caret` and maps every other caret through it. */
function typeOne(room: Room, caret: Caret): void {
	const char = caret.actor.insert[caret.typed];
	if (char === undefined) return;
	const at = caret.offset;
	room.text = room.text.slice(0, at) + char + room.text.slice(at);
	const order = room.carets.indexOf(caret);
	for (const [index, other] of room.carets.entries()) {
		if (other === caret) continue;
		// Carets after the insertion point move right. At the same point, the
		// later actor in the tie order moves too, so concurrent text keeps a
		// stable order instead of interleaving letter by letter.
		if (other.offset > at || (other.offset === at && index > order)) {
			other.offset += 1;
		}
	}
	caret.offset += 1;
	caret.typed += 1;
}

function finishedRoom(): Room {
	const room = freshRoom();
	let progressed = true;
	while (progressed) {
		progressed = false;
		for (const caret of room.carets) {
			if (caret.typed < caret.actor.insert.length) {
				typeOne(room, caret);
				progressed = true;
			}
		}
	}
	return room;
}

if (finishedRoom().text !== FINAL) {
	throw new Error(
		`Together demo converges to "${finishedRoom().text}", expected "${FINAL}"`,
	);
}

const ease = (t: number): number => 1 - (1 - t) ** 3;

export function mountTogether(root: HTMLElement): void {
	const canvas = root.querySelector<HTMLCanvasElement>(
		"[data-together-canvas]",
	);
	const log = root.querySelector<HTMLElement>("[data-together-log]");
	const replay = root.querySelector<HTMLButtonElement>(
		"[data-together-replay]",
	);
	const context = canvas?.getContext("2d");
	if (!canvas || !log || !context) {
		throw new Error("Together section markup is incomplete");
	}
	const ctx = context;
	const surface = canvas;

	const LINES = [...FILLER_BEFORE, "", ...FILLER_AFTER];
	const SHARED_INDEX = FILLER_BEFORE.length;
	const FINISHED_AT = Math.max(
		...ACTORS.map((actor) =>
			actor.delayMs + actor.msPerChar * actor.insert.length
		),
	);

	let width = 0;
	let height = 0;
	let ink = "";
	let muted = "";
	let sheet = "";
	let cachedSize = 16;
	let cachedPad = 18;
	let cachedFlagWidths = new Map<string, number>();
	let room = prefersReducedMotion() ? finishedRoom() : freshRoom();
	/** 0 while the demo plays, easing to 1 as the room comes to rest. */
	let rest = prefersReducedMotion() ? 1 : 0;
	let mergedAt: number | undefined;
	let approach = prefersReducedMotion() ? 1 : 0;
	let approachStartedAt: number | undefined;
	let painted = "";
	let typingStartedAt: number | undefined;
	let visible = false;
	let frame = 0;
	let lastLog = "";
	let passes = 1;
	let fading = false;
	let resting = false;
	let landedAt: number | undefined;
	let lastNow: number | undefined;

	function refreshColors(): void {
		const scope = canvas?.parentElement ?? canvas;
		if (!scope) return;
		ink = resolveColor(scope, "var(--text)");
		muted = resolveColor(scope, "var(--text-muted)");
		sheet = resolveColor(scope, "var(--raised)");
		// "You" is the brand's own caret, so it follows the theme: Paint
		// in light, the lighter Paint in dark (Paint itself is under 3:1
		// on the dark sheet).
		const you = ACTORS[0];
		if (you) {
			you.color = resolveColor(scope, "var(--accent)") || you.color;
			you.label = resolveColor(scope, "var(--accent-text)") || you.label;
		}
	}

	/** The largest size at which every line, title included, fits the canvas. */
	function computeMetrics(): void {
		cachedPad = Math.max(18, width * 0.06);
		if (width === 0) return;
		ctx.font = "560 100px Bricolage, system-ui, sans-serif";
		const widest = Math.max(
			...[FINAL, ...FILLER_AFTER, ...FILLER_BEFORE.slice(1)].map((line) =>
				ctx.measureText(line).width
			),
			ctx.measureText(FILLER_BEFORE[0] ?? "").width * 1.25,
		);
		const fit = ((width - 2 * cachedPad) / widest) * 100;
		cachedSize = Math.max(10, Math.min(26, fit));
		ctx.font = `650 ${
			Math.max(10, cachedSize * 0.52)
		}px Bricolage, system-ui, sans-serif`;
		cachedFlagWidths = new Map(
			ACTORS.map((
				actor,
			) => [actor.name, ctx.measureText(actor.name).width + 10]),
		);
	}

	function resize(): void {
		if (!canvas) return;
		const rect = canvas.getBoundingClientRect();
		const dpr = Math.min(devicePixelRatio, 2);
		width = rect.width;
		height = rect.height;
		canvas.width = Math.round(width * dpr);
		canvas.height = Math.round(height * dpr);
		ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
		computeMetrics();
		draw();
	}

	function draw(): void {
		if (!canvas || width === 0) return;
		if (!ink) refreshColors();
		const size = cachedSize;
		const lineHeight = size * 1.9;
		const left = cachedPad;
		const flagHeight = Math.max(14, size * 0.78);
		// Clear space above the shared line for two levels of flags, so even a
		// flag that rises above another sits between lines, never on text. It
		// closes as the room comes to rest and the flags are gone.
		const fullFlagRoom = 2 * flagHeight + 7;
		const flagRoom = fullFlagRoom * (1 - ease(rest));
		// Centred on the room at rest, the frame people see longest, and then
		// fixed: the flag space opens and closes below the title, moving only
		// the lines under the shared one. If the open room would not fit at
		// that position, it starts just high enough to.
		// The painted block runs from the title's cap height (about 0.9 of the
		// body size above the first baseline) to the last line's descenders
		// (about 0.22 below the last baseline).
		const span = (LINES.length - 1) * lineHeight;
		const restTop = (height - span - 1.12 * size) / 2 - 0.1 * size;
		const openTop = height - 0.4 * size - 1.22 * size - span - fullFlagRoom;
		const top = Math.max(0, Math.min(restTop, openTop)) + size;
		const lineY = (index: number) =>
			top + index * lineHeight + (index >= SHARED_INDEX ? flagRoom : 0);

		ctx.clearRect(0, 0, width, height);
		ctx.textBaseline = "alphabetic";

		for (const [index, line] of LINES.entries()) {
			if (index === SHARED_INDEX) continue;
			const isTitle = index === 0;
			ctx.font = `${isTitle ? 750 : 400} ${
				isTitle ? size * 1.25 : size
			}px Bricolage, system-ui, sans-serif`;
			ctx.fillStyle = isTitle ? ink : muted;
			ctx.fillText(line, left, lineY(index));
		}

		const baseline = lineY(SHARED_INDEX);
		const sharedFont = `560 ${size}px Bricolage, system-ui, sans-serif`;
		const flagFont = `650 ${
			Math.max(10, size * 0.52)
		}px Bricolage, system-ui, sans-serif`;
		ctx.font = sharedFont;
		ctx.fillStyle = ink;
		ctx.fillText(room.text, left, baseline);

		// Carets appear in place: a fade and a 4 px settle onto the line.
		const t = ease(Math.min(1, Math.max(0, approach)));
		const caretAlpha = t * (1 - (1 - RESTING_CARET) * ease(rest));
		const targetXs = room.carets.map((caret) =>
			left + ctx.measureText(room.text.slice(0, caret.offset)).width
		);
		ctx.font = flagFont;
		const flagAlpha = flagOpacity() * (1 - ease(rest));
		// A flag that would overlap one already placed flips to the caret's
		// left; only if that overlaps too does it rise above the other.
		const placed: { left: number; right: number; level: number; y: number }[] =
			[];
		const overlaps = (from: number, to: number, level: number, y: number) =>
			placed.some((other) =>
				other.level === level && Math.abs(other.y - y) < flagHeight * 2 &&
				from < other.right + 3 && to > other.left - 3
			);
		const marks: {
			actor: Actor;
			x: number;
			y: number;
			lift: number;
			flagLeft: number;
			flipped: boolean;
		}[] = [];
		const order = room.carets
			.map((caret, index) => ({
				caret,
				x: targetXs[index] ?? left,
				y: baseline + (1 - t) * 4,
			}))
			.sort((a, b) => a.x - b.x);
		for (const { caret, x, y } of order) {
			const flagWidth = cachedFlagWidths.get(caret.actor.name) ??
				(ctx.measureText(caret.actor.name).width + 10);
			const right = Math.min(Math.round(x) - 1, width - flagWidth - 2);
			const leftSide = Math.max(2, Math.round(x) + 1 - flagWidth);
			// A flag that would run into the room's text inset at the right
			// edge flips to the caret's left first, so it keeps the same margin
			// from the border as the text does.
			const fitsRight = Math.round(x) - 1 + flagWidth <= width - left;
			const sides = fitsRight
				? [{ at: right, flipped: false }, { at: leftSide, flipped: true }]
				: [{ at: leftSide, flipped: true }, { at: right, flipped: false }];
			let level = 0;
			let flagLeft = right;
			let flipped = false;
			search: for (;;) {
				for (const side of sides) {
					if (!overlaps(side.at, side.at + flagWidth, level, y)) {
						flagLeft = side.at;
						flipped = side.flipped;
						break search;
					}
				}
				level += 1;
			}
			placed.push({ left: flagLeft, right: flagLeft + flagWidth, level, y });
			marks.push({
				actor: caret.actor,
				x,
				y,
				lift: level * (flagHeight + 3),
				flagLeft,
				flipped,
			});
		}
		// Every stalk first, then every flag, so a stalk that rises past a
		// neighbour's flag passes behind it. A raised stalk grows up to its
		// flag as the flag fades in (and shrinks as the room comes to rest).
		const grow = ease(flagOpacity()) * (1 - ease(rest));
		for (const mark of marks) {
			drawStalk(mark.actor, mark.x, mark.y, size, mark.lift * grow, caretAlpha);
		}
		if (flagAlpha > 0) {
			for (const mark of marks) {
				drawFlag(
					mark.actor,
					mark.y - size * 0.95 - mark.lift,
					size,
					mark.flagLeft,
					mark.flipped,
					flagAlpha,
				);
			}
		}
	}

	function drawStalk(
		actor: Actor,
		x: number,
		baseline: number,
		size: number,
		lift: number,
		caretAlpha: number,
	): void {
		const caretTop = baseline - size * 0.95 - lift;
		const caretHeight = size * 1.25 + lift;
		ctx.fillStyle = actor.color;
		ctx.globalAlpha = caretAlpha;
		ctx.fillRect(Math.round(x) - 1, caretTop, 2, caretHeight);
		ctx.globalAlpha = 1;
	}

	function drawFlag(
		actor: Actor,
		caretTop: number,
		size: number,
		flagX: number,
		flipped: boolean,
		flagAlpha: number,
	): void {
		ctx.globalAlpha = flagAlpha;
		// Name flag (`ctx.font` is already set to `flagFont` by `draw`).
		const label = actor.name;
		const labelWidth = cachedFlagWidths.get(label) ??
			(ctx.measureText(label).width + 10);
		const flagHeight = Math.max(14, size * 0.78);
		// The corner that meets the caret is square.
		const radii = flipped ? [4, 4, 0, 4] : [4, 4, 4, 0];
		// A 1 px ring in the sheet colour, so a stalk behind reads as passing
		// under the label rather than through it.
		if (sheet) {
			ctx.fillStyle = sheet;
			ctx.beginPath();
			ctx.roundRect(
				flagX - 1,
				caretTop - flagHeight - 1,
				labelWidth + 2,
				flagHeight + 2,
				radii.map((r) => (r === 0 ? 0 : r + 1)),
			);
			ctx.fill();
		}
		ctx.fillStyle = actor.color;
		ctx.beginPath();
		ctx.roundRect(flagX, caretTop - flagHeight, labelWidth, flagHeight, radii);
		ctx.fill();
		ctx.fillStyle = actor.label;
		ctx.fillText(label, flagX + 5, caretTop - flagHeight * 0.28);
		ctx.globalAlpha = 1;
	}

	/** Hidden while the carets travel; fades in once they have landed. */
	function flagOpacity(): number {
		if (approach < 1) return 0;
		if (landedAt === undefined || lastNow === undefined) return 1;
		return Math.min(1, (lastNow - landedAt) / FLAG_FADE_MS);
	}

	function writeLog(text: string): void {
		if (!log || text === lastLog) return;
		lastLog = text;
		log.textContent = text;
	}

	function tick(now: number): void {
		frame = 0;
		lastNow = now;
		approachStartedAt ??= now;
		approach = Math.min(1, (now - approachStartedAt) / APPROACH_MS);
		if (approach >= 1) {
			landedAt ??= now;
			typingStartedAt ??= now;
			const elapsed = now - typingStartedAt;
			const typing: string[] = [];
			for (const caret of room.carets) {
				const due = Math.floor(
					(elapsed - caret.actor.delayMs) / caret.actor.msPerChar,
				);
				while (caret.typed < Math.min(due, caret.actor.insert.length)) {
					typeOne(room, caret);
				}
				if (due >= 0 && caret.typed < caret.actor.insert.length) {
					typing.push(caret.actor.name);
				}
			}
			const done = room.carets.every((caret) =>
				caret.typed === caret.actor.insert.length
			);
			writeLog(
				typing.length > 0
					? `${typing.join(", ")} typing…`
					: done
					? "All four edits merged. Same text for everyone."
					: "4 people in this document",
			);
			if (done && passes >= PASSES) {
				mergedAt ??= now;
				rest = Math.min(
					1,
					Math.max(0, (now - mergedAt - REST_DELAY_MS) / REST_MS),
				);
				if (rest >= 1) {
					resting = true;
					setReplayState(false);
				}
			} else if (elapsed > FINISHED_AT + HOLD_MS && !fading) {
				// Fade out, start the sentence again, fade back in.
				fading = true;
				surface.style.opacity = "0";
				window.setTimeout(() => {
					room = freshRoom();
					typingStartedAt = undefined;
					passes += 1;
					fading = false;
					surface.style.opacity = "";
				}, FADE_MS);
			}
		} else {
			writeLog(
				approach > 0 ? "Ada, Mei and Kofi joined" : "4 people in this document",
			);
		}
		// Repaint only when the text or the carets moved.
		const state = `${approach}|${flagOpacity()}|${rest}|${room.text}|${
			room.carets.map((caret) => caret.offset).join(",")
		}`;
		if (state !== painted) {
			painted = state;
			draw();
		}
		if (visible && !resting) frame = requestAnimationFrame(tick);
	}

	function schedule(): void {
		if (frame === 0 && !resting) frame = requestAnimationFrame(tick);
	}

	const replayLabel = root.querySelector<HTMLElement>(
		"[data-together-replay-label]",
	);

	function setReplayState(playing: boolean): void {
		if (!replay) return;
		if (playing) {
			replay.setAttribute("aria-disabled", "true");
			replay.setAttribute("data-playing", "");
			if (replayLabel) replayLabel.textContent = "Replaying…";
		} else {
			replay.removeAttribute("aria-disabled");
			replay.removeAttribute("data-playing");
			if (replayLabel) replayLabel.textContent = "Replay";
		}
	}

	function replayRoom(): void {
		if (!resting) return;
		setReplayState(true);
		room = freshRoom();
		rest = 0;
		mergedAt = undefined;
		approach = 0;
		approachStartedAt = undefined;
		typingStartedAt = undefined;
		landedAt = undefined;
		resting = false;
		painted = "";
		writeLog("4 people in this document");
		draw();
		schedule();
	}

	refreshColors();
	new ResizeObserver(resize).observe(canvas);
	onColorSchemeChange(() => {
		refreshColors();
		requestAnimationFrame(draw);
	});
	void document.fonts.load("560 20px Bricolage").then(() => {
		computeMetrics();
		draw();
	});

	if (prefersReducedMotion()) {
		writeLog("All four edits merged. Same text for everyone.");
		return;
	}

	replay?.addEventListener("click", replayRoom);

	trackVisibility(canvas, (isVisible) => {
		visible = isVisible;
		if (visible) schedule();
	});
}
