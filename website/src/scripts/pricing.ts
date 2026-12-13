import {
	type Billing,
	estimate,
	plans,
	SMALL_TEAM_DISCOUNT,
} from "../data/plans.ts";

/** The slider is logarithmic: position 0 is zero, 1000 is one million MADs. */
const SLIDER_MAX = 1000;
const MADS_AT_MAX = 1_000_000;

export function sliderToMads(position: number): number {
	if (position <= 0) return 0;
	const raw = 10 ** ((position / SLIDER_MAX) * Math.log10(MADS_AT_MAX));
	// Two significant figures reads like a real estimate, not a random number.
	const magnitude = 10 ** Math.max(0, Math.floor(Math.log10(raw)) - 1);
	return Math.round(raw / magnitude) * magnitude;
}

/**
 * The nearest slider position after `position`, in `direction` (1 or -1),
 * whose rounded count differs from the count at `position`. `undefined` at
 * either end.
 */
export function nextDistinctPosition(
	position: number,
	direction: 1 | -1,
): number | undefined {
	const current = sliderToMads(position);
	for (
		let next = position + direction;
		next >= 0 && next <= SLIDER_MAX;
		next += direction
	) {
		if (sliderToMads(next) !== current) return next;
	}
	return undefined;
}

export function madsToSlider(mads: number): number {
	if (mads <= 1) return 0;
	return Math.min(
		SLIDER_MAX,
		Math.round((Math.log10(mads) / Math.log10(MADS_AT_MAX)) * SLIDER_MAX),
	);
}

const whole = new Intl.NumberFormat("en-US", {
	style: "currency",
	currency: "USD",
	maximumFractionDigits: 0,
});
const cents = new Intl.NumberFormat("en-US", {
	style: "currency",
	currency: "USD",
	minimumFractionDigits: 2,
	maximumFractionDigits: 2,
});

/** Whole dollars as "$29"; anything with cents always shows two places, "$300.50". */
export function money(value: number): string {
	return Number.isInteger(value) ? whole.format(value) : cents.format(value);
}
const count = new Intl.NumberFormat("en-US");

/** The most the number field accepts; past this an estimate means nothing. */
const MADS_LIMIT = 10_000_000;

/** Reads "25,000", "25000" or "25 000" as 25000; anything without digits is `undefined`. */
export function parseMads(text: string): number | undefined {
	const digits = text.replace(/[^0-9]/g, "");
	if (digits === "") return undefined;
	return Math.min(MADS_LIMIT, Number(digits));
}

export function mountPricing(scope: ParentNode): void {
	const range = scope.querySelector<HTMLInputElement>("[data-mads-range]");
	const number = scope.querySelector<HTMLInputElement>("[data-mads-number]");
	const osi = scope.querySelector<HTMLInputElement>("[data-opt-osi]");
	const small = scope.querySelector<HTMLInputElement>("[data-opt-small]");
	const planOut = scope.querySelector<HTMLElement>("[data-calc-plan]");
	const totalOut = scope.querySelector<HTMLElement>("[data-calc-total]");
	const detailOut = scope.querySelector<HTMLElement>("[data-calc-detail]");
	const cta = scope.querySelector<HTMLAnchorElement>("[data-calc-cta]");
	const ctaLabel = scope.querySelector<HTMLElement>("[data-calc-cta-label]");
	const ctaGithub = scope.querySelector<SVGElement>("[data-calc-cta-github]");
	const announcer = scope.querySelector<HTMLElement>("[data-calc-announce]");
	const billingButtons = [
		...scope.querySelectorAll<HTMLButtonElement>("[data-billing-option]"),
	];
	if (
		!range || !number || !osi || !small || !planOut || !totalOut || !detailOut
	) {
		throw new Error("Pricing calculator markup is incomplete");
	}

	let billing: Billing = "monthly";
	let mads = parseMads(number.value) ?? 0;

	/**
	 * The result updates on every slider step, but screen readers hear it only
	 * once the value settles, so dragging never queues a stream of prices.
	 */
	let announceTimer: ReturnType<typeof setTimeout> | undefined;
	function announce(): void {
		clearTimeout(announceTimer);
		announceTimer = setTimeout(() => {
			if (!announcer || !planOut || !totalOut || !detailOut) return;
			announcer.textContent = [planOut, totalOut, detailOut]
				.map((element) => element.textContent?.trim())
				.filter(Boolean)
				.join(", ");
		}, 400);
	}

	/** The slider is logarithmic, so it announces documents, not its position. */
	function describeRange(): void {
		if (!range) return;
		range.setAttribute("aria-valuetext", `${count.format(mads)} documents`);
		// WebKit has no filled-track part, so the track paints up to this point.
		const min = Number(range.min) || 0;
		const max = Number(range.max) || 1;
		const share = (Number(range.value) - min) / (max - min);
		range.style.setProperty("--range-fill", `${(share * 100).toFixed(2)}%`);
	}

	/** The calculator's next step is the picked plan card's own button. */
	function syncCta(planId: string): void {
		const source = scope.querySelector<HTMLAnchorElement>(
			`[data-plan="${planId}"] .plan__cta`,
		);
		if (!cta || !ctaLabel || !source) return;
		cta.href = source.href;
		cta.setAttribute("aria-label", source.getAttribute("aria-label") ?? "");
		const onGithub = source.querySelector("svg") !== null;
		const planCard = source.closest("[data-plan]");
		const name = (
			planCard?.querySelector("[data-plan-name]") ??
				planCard?.querySelector(".plan__name")
		)?.textContent?.trim();
		const label = source.textContent?.trim() ?? "";
		// "Early access" alone is vague away from its card, so name the plan.
		ctaLabel.textContent = onGithub && name ? `${label} to ${name}` : label;
		ctaGithub?.toggleAttribute("hidden", !onGithub);
	}

	function render(speak = true): void {
		if (!planOut || !totalOut || !detailOut || !osi || !small) return;
		if (speak) announce();
		const discounts = { openSource: osi.checked, smallTeam: small.checked };
		const result = estimate(mads, billing, discounts);
		syncCta(
			result.contract || !result.best ? "enterprise" : result.best.plan.id,
		);

		if (result.contract || !result.best) {
			planOut.textContent = "Enterprise";
			totalOut.textContent = "Let’s talk";
			detailOut.textContent = `At ${
				count.format(mads)
			} MADs a contract with custom limits costs less than self-serve overage.`;
		} else {
			const { best } = result;
			planOut.textContent = best.plan.name;
			// Nothing to pay has no billing period: it is simply free.
			const free = best.total === 0;
			totalOut.textContent = free ? "Free" : money(best.total);
			// An annual plan bills its base fee yearly and its overage every
			// month (docs/src/cloud/billing.md), so say which part is which.
			// One coupon per subscription: the small-team half never stacks
			// on the open-source waiver.
			const factor = discounts.smallTeam && !best.waived
				? 1 - SMALL_TEAM_DISCOUNT
				: 1;
			const parts: string[] = [];
			if (free) {
				// Nothing to add: the total already says "Free".
			} else if (billing === "annual" && best.overage > 0) {
				const base = best.base * factor;
				const overage = money(best.overage * factor);
				parts.push(
					base > 0
						? `per month: ${money(base)}/mo (${
							money(base * 12)
						} billed yearly) + ${overage} overage billed monthly`
						: `per month: ${overage} overage, billed monthly`,
				);
			} else if (billing === "annual") {
				// Say the yearly charge itself, so "$24" never reads as $24 a year.
				parts.push(
					`per month: ${money(best.base * factor * 12)} billed yearly`,
				);
				if (best.overage > 0) {
					parts.push(`includes ${money(best.overage * factor)} of overage`);
				}
			} else {
				parts.push("per month, billed monthly");
				if (best.overage > 0) {
					parts.push(`includes ${money(best.overage * factor)} of overage`);
				}
			}
			if (free && best.plan.id === "hobby") {
				parts.push(
					`up to ${count.format(best.plan.includedMads ?? 0)} MADs, no card`,
				);
			}
			if (best.waived) {
				parts.push(
					best.overage > 0
						? "Builder is free for open source, usage included"
						: "Builder is free for open source",
				);
				if (discounts.smallTeam) {
					parts.push("the open-source waiver applies instead of 50% off");
				}
			} else if (discounts.smallTeam && !free) {
				parts.push("50% off for the first year");
			}
			detailOut.textContent = parts.join(" · ");
		}

		const totals = plans.map((plan) => result.quotes[plan.id]?.total);
		const max = Math.max(
			1,
			...totals.filter((value): value is number => value !== undefined),
		);
		for (const plan of plans) {
			const row = scope.querySelector<HTMLElement>(
				`[data-calc-bar="${plan.id}"]`,
			);
			const fill = row?.querySelector<HTMLElement>(".calc__bar-fill");
			const value = row?.querySelector<HTMLElement>(".calc__bar-value");
			if (!row || !fill || !value) continue;
			const quote = result.quotes[plan.id];
			fill.style.setProperty(
				"--fill",
				quote ? String(Math.max(0.015, quote.total / max)) : "0",
			);
			if (quote || plan.id === "enterprise") {
				value.textContent = quote ? money(quote.total) : "custom";
			} else {
				// Heard out of the bar's context, "over 1,000" needs its unit.
				const context = document.createElement("span");
				context.className = "visually-hidden";
				context.textContent = " monthly active documents, past this plan’s cap";
				value.replaceChildren(
					`over ${count.format(plan.includedMads ?? 0)}`,
					context,
				);
			}
			const isBest = !result.contract && result.best?.plan.id === plan.id;
			row.toggleAttribute("data-best", isBest);
			const bestNote = row.querySelector<HTMLElement>("[data-bar-best]");
			if (bestNote) bestNote.textContent = isBest ? " (lowest cost)" : "";
		}

		for (const card of scope.querySelectorAll<HTMLElement>("[data-plan]")) {
			const id = card.dataset["plan"];
			const highlighted = result.contract
				? id === "enterprise"
				: id === result.best?.plan.id;
			card.toggleAttribute("data-highlighted", highlighted);
			const pickedNote = card.querySelector<HTMLElement>("[data-plan-picked]");
			if (pickedNote) {
				pickedNote.textContent = highlighted
					? " (recommended for your usage)"
					: "";
			}
		}
	}

	function setBilling(next: Billing): void {
		billing = next;
		for (const button of billingButtons) {
			button.setAttribute(
				"aria-checked",
				String(button.dataset["billingOption"] === next),
			);
			button.tabIndex = button.dataset["billingOption"] === next ? 0 : -1;
		}
		for (
			const amount of scope.querySelectorAll<HTMLElement>(
				"[data-price-monthly]",
			)
		) {
			const value = Number(
				next === "annual"
					? amount.dataset["priceAnnual"]
					: amount.dataset["priceMonthly"],
			);
			amount.textContent = money(value);
		}
		// The yearly total under each card: its line is always reserved, so
		// switching never moves the cards.
		for (
			const yearly of scope.querySelectorAll<HTMLElement>("[data-plan-yearly]")
		) {
			const text = next === "annual"
				? yearly.dataset["annualText"]
				: yearly.dataset["monthlyText"];
			if (text !== undefined) yearly.textContent = text;
		}
		render();
	}

	const calculator = scope.querySelector<HTMLElement>("[data-calculator]");
	const ssrMads = calculator?.dataset["ssrMads"];
	const initialSlider = String(madsToSlider(mads));
	const matchesSsr = ssrMads !== undefined && mads === Number(ssrMads) &&
		range.value === initialSlider && !osi.checked && !small.checked;
	if (!matchesSsr) {
		range.value = initialSlider;
		describeRange();
	}
	// The slider has 1,000 steps but rounds to two significant figures, so
	// neighbouring steps can name the same count. An arrow key moves to the
	// next step that names a different one, so every press says something new.
	range.addEventListener("keydown", (event) => {
		const direction = event.key === "ArrowRight" || event.key === "ArrowUp"
			? 1
			: event.key === "ArrowLeft" || event.key === "ArrowDown"
			? -1
			: 0;
		if (direction === 0) return;
		const next = nextDistinctPosition(Number(range.value), direction);
		if (next === undefined) return;
		event.preventDefault();
		range.value = String(next);
		range.dispatchEvent(new Event("input", { bubbles: true }));
	});
	range.addEventListener("input", () => {
		mads = sliderToMads(Number(range.value));
		number.value = count.format(mads);
		describeRange();
		render();
	});
	// Typing leaves the field alone (reformatting would move the caret); the
	// digits are grouped once the visitor leaves it.
	number.addEventListener("input", () => {
		const value = parseMads(number.value);
		if (value === undefined) return;
		mads = value;
		range.value = String(madsToSlider(mads));
		describeRange();
		render();
	});
	number.addEventListener("change", () => {
		number.value = count.format(mads);
	});
	osi.addEventListener("change", () => render());
	small.addEventListener("change", () => render());
	for (const button of billingButtons) {
		button.addEventListener(
			"click",
			() =>
				setBilling(
					button.dataset["billingOption"] === "annual" ? "annual" : "monthly",
				),
		);
		button.addEventListener("keydown", (event) => {
			if (
				event.key !== "ArrowLeft" && event.key !== "ArrowRight" &&
				event.key !== "ArrowUp" && event.key !== "ArrowDown"
			) return;
			event.preventDefault();
			const next: Billing = billing === "annual" ? "monthly" : "annual";
			setBilling(next);
			billingButtons.find((other) => other.dataset["billingOption"] === next)
				?.focus();
		});
	}
	// SSR already matches the starting state; only re-render when restored form state differs.
	if (!matchesSsr) render(false);
}
