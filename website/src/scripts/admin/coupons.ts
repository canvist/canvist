/**
 * The coupons tab: a form that makes a public or private coupon (with
 * presets for the offers canvist makes most), and the coupons in Stripe.
 */

import {
	type Coupon,
	describeDiscount,
	endOfDay,
	formatCount,
	type NewCoupon,
	PRESETS,
	type Project,
} from "../../lib/admin.ts";
import * as api from "./api.ts";
import { announce, clearAnnouncement, h, need, showRetryError } from "./dom.ts";

async function copyText(
	text: string,
	fallback: Node,
): Promise<"copied" | "selected"> {
	try {
		await navigator.clipboard.writeText(text);
		return "copied";
	} catch {
		const range = document.createRange();
		range.selectNodeContents(fallback);
		const selection = getSelection();
		selection?.removeAllRanges();
		selection?.addRange(range);
		return "selected";
	}
}

/** The form's controls, found once. */
interface Controls {
	panel: HTMLElement;
	form: HTMLFormElement;
	status: HTMLElement;
	list: HTMLElement;
	listTitle: HTMLElement;
	listStatus: HTMLElement;
	copyLive: HTMLElement;
	name: HTMLInputElement;
	amount: HTMLInputElement;
	currency: HTMLInputElement;
	months: HTMLInputElement;
	code: HTMLInputElement;
	project: HTMLSelectElement;
	maxRedemptions: HTMLInputElement;
	expires: HTMLInputElement;
	limits: HTMLDetailsElement;
}

function todayUtc(): string {
	return new Date().toISOString().slice(0, 10);
}

function controls(root: HTMLElement): Controls {
	return {
		panel: root,
		form: need(root, "[data-coupon-form]"),
		status: need(root, "[data-coupon-status]"),
		list: need(root, "[data-coupon-list]"),
		listTitle: need(root, "#coupon-list-title"),
		listStatus: need(root, "[data-coupon-list-status]"),
		copyLive: need(root, "[data-coupon-copy-live]"),
		name: need(root, "#coupon-name"),
		amount: need(root, "#coupon-amount"),
		currency: need(root, "#coupon-currency"),
		months: need(root, "#coupon-months"),
		code: need(root, "#coupon-code"),
		project: need(root, "#coupon-project"),
		maxRedemptions: need(root, "#coupon-max"),
		expires: need(root, "#coupon-expires"),
		limits: need(root, ".limits"),
	};
}

function choice(form: HTMLFormElement, name: string): string {
	const value = new FormData(form).get(name);
	return typeof value === "string" ? value : "";
}

function setChoice(form: HTMLFormElement, name: string, value: string): void {
	for (
		const input of form.querySelectorAll<HTMLInputElement>(
			`input[name="${name}"]`,
		)
	) {
		input.checked = input.value === value;
	}
}

/** Clear `aria-invalid` / `aria-describedby` across coupon form controls. */
function clearInvalid(ui: Controls): void {
	for (
		const field of [
			ui.name,
			ui.amount,
			ui.currency,
			ui.months,
			ui.code,
			ui.project,
			ui.maxRedemptions,
			ui.expires,
		]
	) {
		field.removeAttribute("aria-invalid");
		if (field.getAttribute("aria-describedby") === ui.status.id) {
			field.removeAttribute("aria-describedby");
		}
	}
}

/** Show only the fields the current choices use. */
function sync(ui: Controls): void {
	const kind = choice(ui.form, "kind");
	const duration = choice(ui.form, "duration");
	const visibility = choice(ui.form, "visibility");
	for (const group of ui.form.querySelectorAll<HTMLElement>("[data-when]")) {
		const [name, value] = (group.dataset["when"] ?? "").split("=");
		const current = { kind, duration, visibility }[name ?? ""];
		group.hidden = current !== value;
	}
	ui.currency.required = kind === "amount";
	ui.months.required = duration === "repeating";
	ui.project.required = visibility === "private";
}

/** Cents per unit of an `amount_off` currency. */
const CENTS = 100;
const CODE_PATTERN = /^[A-Za-z0-9-]{3,40}$/;
const CURRENCY_PATTERN = /^[a-z]{3}$/;

function discountOf(ui: Controls, amount: number) {
	if (choice(ui.form, "kind") !== "amount") return { percent_off: amount };

	return {
		amount_off: Math.round(amount * CENTS),
		currency: ui.currency.value.trim().toLowerCase(),
	};
}

function timingOf(ui: Controls) {
	const duration = choice(ui.form, "duration");
	if (duration === "repeating") {
		return { duration, duration_in_months: Number(ui.months.value) } as const;
	}

	return { duration: duration === "forever" ? "forever" : "once" } as const;
}

function audienceOf(ui: Controls) {
	if (choice(ui.form, "visibility") === "private") {
		return { visibility: "private", project: ui.project.value } as const;
	}

	const code = ui.code.value.trim().toUpperCase();

	return code
		? { visibility: "public", code } as const
		: { visibility: "public" } as const;
}

function limitsOf(
	ui: Controls,
): { max_redemptions?: number; expires_at?: number } {
	const limits: { max_redemptions?: number; expires_at?: number } = {};
	const expires = endOfDay(ui.expires.value);
	if (ui.maxRedemptions.value) {
		limits.max_redemptions = Number(ui.maxRedemptions.value);
	}
	if (expires !== undefined) limits.expires_at = expires;

	return limits;
}

interface ValidationError {
	field: HTMLElement;
	message: string;
	openLimits?: boolean;
}

/** The coupon the form describes, or a problem (and field to focus) to show. */
function read(ui: Controls): NewCoupon | ValidationError {
	const name = ui.name.value.trim();
	const kind = choice(ui.form, "kind");
	const amount = Number(ui.amount.value);
	const duration = choice(ui.form, "duration");
	const audience = audienceOf(ui);

	if (!name) return { field: ui.name, message: "Give the coupon a name." };
	if (!(amount > 0)) {
		return { field: ui.amount, message: "Enter how much it takes off." };
	}
	if (kind !== "amount" && amount > 100) {
		return {
			field: ui.amount,
			message: "A percentage discount must be 100% or less.",
		};
	}
	if (kind === "amount") {
		if (Math.round(amount * CENTS) < 1) {
			return {
				field: ui.amount,
				message: "Enter an amount of at least 0.01.",
			};
		}
		const currency = ui.currency.value.trim().toLowerCase();
		if (!CURRENCY_PATTERN.test(currency)) {
			return {
				field: ui.currency,
				message: "Enter a three-letter currency code, like usd.",
			};
		}
	}
	if (duration === "repeating") {
		const months = Number(ui.months.value);
		if (!Number.isInteger(months) || months < 1 || months > 36) {
			return {
				field: ui.months,
				message: "Enter between 1 and 36 months.",
			};
		}
	}
	if (audience.visibility === "private" && !audience.project) {
		return {
			field: ui.project,
			message: "Pick the project this coupon is for.",
		};
	}
	if (audience.visibility === "public" && audience.code) {
		if (!CODE_PATTERN.test(audience.code)) {
			return {
				field: ui.code,
				message: "Use 3 to 40 letters, numbers, or hyphens for the code.",
			};
		}
	}
	if (ui.maxRedemptions.value.trim() !== "") {
		const max = Number(ui.maxRedemptions.value);
		if (!Number.isInteger(max) || max < 1) {
			return {
				field: ui.maxRedemptions,
				message: "Redemptions allowed must be a whole number of at least 1.",
				openLimits: true,
			};
		}
	}
	if (ui.expires.value.trim() !== "") {
		const expiresAt = endOfDay(ui.expires.value);
		if (expiresAt === undefined || ui.expires.value < todayUtc()) {
			return {
				field: ui.expires,
				message: "Pick today or a future date (UTC).",
				openLimits: true,
			};
		}
	}

	return {
		name,
		...discountOf(ui, amount),
		...timingOf(ui),
		...audience,
		...limitsOf(ui),
	};
}

function applyPreset(ui: Controls, index: number): void {
	const preset = PRESETS[index];
	if (!preset) return;
	const { coupon } = preset;
	clearInvalid(ui);
	clearAnnouncement(ui.status);
	ui.name.value = coupon.name;
	if ("percent_off" in coupon) {
		setChoice(ui.form, "kind", "percent");
		ui.amount.value = String(coupon.percent_off);
	} else {
		setChoice(ui.form, "kind", "amount");
		ui.amount.value = String(coupon.amount_off / CENTS);
		ui.currency.value = coupon.currency;
	}
	setChoice(ui.form, "duration", coupon.duration);
	ui.months.value = String(coupon.duration_in_months ?? 3);
	setChoice(ui.form, "visibility", coupon.visibility);
	ui.code.value = "";
	ui.maxRedemptions.value = "";
	ui.expires.value = "";
	sync(ui);
	ui.name.focus();
}

function buildCopyPill(
	codeText: string,
	codeEl: HTMLElement,
	copyLive: HTMLElement,
): HTMLButtonElement {
	const word = h("span", { "data-copy-word": "" }, "Copy");
	const button = h(
		"button",
		{
			type: "button",
			class: "coupon__copy",
		},
		h(
			"span",
			{ class: "copy-words" },
			h("span", { class: "copy-sizer", "aria-hidden": "true" }, "Selected"),
			word,
		),
		h("span", { class: "visually-hidden" }, ` code ${codeText}`),
	);
	let reset: number | undefined;
	button.addEventListener("click", async () => {
		const outcome = await copyText(codeText, codeEl);
		word.textContent = outcome === "copied" ? "Copied" : "Selected";
		announce(
			copyLive,
			outcome === "copied"
				? `Copied ${codeText} to the clipboard.`
				: `Selected ${codeText}, ready to copy.`,
		);
		clearTimeout(reset);
		reset = window.setTimeout(() => {
			word.textContent = "Copy";
			clearAnnouncement(copyLive);
		}, 1600);
	});
	return button;
}

function audienceLine(
	coupon: Coupon,
	names: Map<string, string>,
	copyLive: HTMLElement,
): HTMLElement {
	const prefix = coupon.visibility === "private"
		? `Private to ${
			coupon.project
				? names.get(coupon.project) ?? coupon.project
				: "one customer"
		}`
		: "Public";
	if (coupon.codes.length === 0) {
		return h("p", { class: "coupon__audience" }, prefix);
	}

	const chips = coupon.codes.map((entry) => {
		const codeEl = h("code", { class: "coupon__code" }, entry.code);
		return h(
			"span",
			{ class: "coupon__code-group" },
			codeEl,
			buildCopyPill(entry.code, codeEl, copyLive),
		);
	});

	return h(
		"div",
		{ class: "coupon__audience-row" },
		h("span", { class: "coupon__audience" }, `${prefix} · `),
		...chips,
	);
}

function couponItem(
	coupon: Coupon,
	names: Map<string, string>,
	copyLive: HTMLElement,
	remove: (coupon: Coupon, item: HTMLElement) => Promise<void>,
): HTMLElement {
	const titleId = `coupon-title-${coupon.id}`;
	const confirm = h("span", { class: "coupon__confirm", hidden: true });
	const deleteButton = h(
		"button",
		{
			type: "button",
			class: "link-button link-button--muted",
			"aria-describedby": titleId,
		},
		"Delete",
	);
	const yes = h("button", {
		type: "button",
		class: "link-button link-button--danger",
		"aria-describedby": titleId,
	}, "Delete it");
	const no = h(
		"button",
		{ type: "button", class: "link-button", "aria-describedby": titleId },
		"Keep",
	);
	confirm.append(
		h("span", { class: "coupon__prompt" }, "Delete this coupon?"),
		yes,
		no,
	);

	const cancelConfirm = () => {
		confirm.hidden = true;
		deleteButton.hidden = false;
		deleteButton.focus();
	};

	deleteButton.addEventListener("click", () => {
		deleteButton.hidden = true;
		confirm.hidden = false;
		no.focus();
	});
	no.addEventListener("click", cancelConfirm);
	confirm.addEventListener("keydown", (event) => {
		if (event.key === "Escape") {
			event.preventDefault();
			cancelConfirm();
		}
	});

	const visibilityTag = h(
		"span",
		{
			class: "status coupon__tag",
			"data-status": coupon.visibility === "private" ? "live" : "planned",
		},
		coupon.visibility === "private" ? "Private" : "Public",
	);

	const item = h(
		"li",
		{
			class: "coupon",
			"data-visibility": coupon.visibility,
			"data-valid": coupon.valid ? "true" : "false",
		},
		h(
			"div",
			{ class: "coupon__main" },
			h(
				"div",
				{ class: "coupon__head" },
				h(
					"p",
					{ id: titleId, class: "coupon__name" },
					coupon.name ?? coupon.id,
				),
				visibilityTag,
			),
			h("p", { class: "coupon__discount" }, describeDiscount(coupon)),
			audienceLine(coupon, names, copyLive),
		),
		h(
			"div",
			{ class: "coupon__side" },
			h(
				"p",
				{ class: "coupon__redeemed code-label" },
				`${formatCount(coupon.times_redeemed)} redeemed`,
			),
			coupon.valid
				? null
				: h("p", { class: "coupon__expired code-label" }, "No longer valid"),
			deleteButton,
			confirm,
		),
	);

	yes.addEventListener("click", async () => {
		yes.disabled = true;
		no.disabled = true;
		yes.textContent = "Deleting…";
		try {
			await remove(coupon, item);
		} catch {
			yes.disabled = false;
			no.disabled = false;
			yes.textContent = "Delete it";
		}
	});

	return item;
}

/** The coupons tab, wired to `root`'s markup. */
export class CouponsTab {
	readonly #ui: Controls;
	#projects: Project[] = [];

	constructor(root: HTMLElement) {
		this.#ui = controls(root);
		this.#ui.expires.min = todayUtc();
		this.#ui.form.addEventListener("change", () => {
			clearInvalid(this.#ui);
			sync(this.#ui);
		});
		this.#ui.form.addEventListener("input", () => clearInvalid(this.#ui));
		this.#ui.form.addEventListener("submit", (event) => {
			event.preventDefault();
			void this.#submit();
		});
		for (
			const button of root.querySelectorAll<HTMLButtonElement>("[data-preset]")
		) {
			button.addEventListener(
				"click",
				() => applyPreset(this.#ui, Number(button.dataset["preset"])),
			);
		}
		sync(this.#ui);
	}

	/** Offer `projects` as private coupons' owners. */
	setProjects(projects: Project[]): void {
		this.#projects = projects;
		const current = this.#ui.project.value;
		this.#ui.project.replaceChildren(
			h("option", { value: "" }, "Pick a project"),
			...projects.map((project) =>
				h("option", { value: project.id }, `${project.name} (${project.id})`)
			),
		);
		this.#ui.project.value = current;
	}

	/** Start a private coupon for `project`. */
	giveTo(project: Project): void {
		clearInvalid(this.#ui);
		setChoice(this.#ui.form, "visibility", "private");
		this.#ui.project.value = project.id;
		sync(this.#ui);
		announce(
			this.#ui.status,
			`Creating a private coupon for ${project.name}. Pick a preset or enter the details.`,
		);
		const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
		this.#ui.form.scrollIntoView({
			block: "nearest",
			behavior: reduced ? "auto" : "smooth",
		});
		this.#ui.name.focus();
	}

	async load(): Promise<void> {
		this.#ui.panel.setAttribute("aria-busy", "true");
		try {
			const list = await api.coupons();
			this.#render(list);
			if (this.#ui.listStatus.dataset["tone"] === "error") {
				clearAnnouncement(this.#ui.listStatus);
			}
		} catch (error) {
			const message = this.#messageOf(error);
			clearAnnouncement(this.#ui.listStatus);
			const empty = h("li", { class: "empty" });
			showRetryError(empty, message, () => void this.load());
			this.#ui.list.replaceChildren(empty);
		} finally {
			this.#ui.panel.removeAttribute("aria-busy");
		}
	}

	#render(coupons: Coupon[]): void {
		const names = new Map(
			this.#projects.map((project) => [project.id, project.name]),
		);
		this.#ui.list.replaceChildren(
			...(coupons.length === 0
				? [
					h(
						"li",
						{ class: "empty" },
						"No coupons yet. Make one with the form.",
					),
				]
				: coupons.map((coupon) =>
					couponItem(
						coupon,
						names,
						this.#ui.copyLive,
						(target, item) => this.#remove(target, item),
					)
				)),
		);
	}

	async #submit(): Promise<void> {
		clearInvalid(this.#ui);
		const coupon = read(this.#ui);
		if ("field" in coupon) {
			if (coupon.openLimits) this.#ui.limits.open = true;
			coupon.field.setAttribute("aria-invalid", "true");
			coupon.field.setAttribute("aria-describedby", this.#ui.status.id);
			announce(this.#ui.status, coupon.message, "error");
			coupon.field.focus();
			return;
		}
		const submit = need<HTMLButtonElement>(
			this.#ui.form,
			"button[type=submit]",
		);
		const idleLabel = submit.textContent ?? "Create coupon";
		submit.disabled = true;
		submit.textContent = "Creating…";
		try {
			const created = await api.createCoupon(coupon);
			const codes = created.coupon.codes.map((code) => code.code).join(", ");
			const label = codes || created.coupon.name || created.coupon.id;
			announce(
				this.#ui.status,
				created.applied
					? `Made ${label} and applied it to the project’s subscription.`
					: `Made ${label}. ${
						coupon.visibility === "private"
							? "Only that project can redeem it."
							: "Anyone can enter it at checkout."
					}`,
			);
			this.#ui.form.reset();
			sync(this.#ui);
			await this.load();
		} catch (error) {
			announce(this.#ui.status, this.#messageOf(error), "error");
		} finally {
			submit.disabled = false;
			submit.textContent = idleLabel;
		}
	}

	async #remove(coupon: Coupon, item: HTMLElement): Promise<void> {
		const items = [...this.#ui.list.querySelectorAll<HTMLElement>(".coupon")];
		const index = items.indexOf(item);
		try {
			await api.deleteCoupon(coupon.id);
			announce(
				this.#ui.listStatus,
				`Deleted ${
					coupon.name ?? coupon.id
				}. Subscriptions already using it keep it until it ends.`,
			);
			await this.load();
			const remaining = [
				...this.#ui.list.querySelectorAll<HTMLButtonElement>(
					".coupon .coupon__side > .link-button",
				),
			];
			const nextTarget = remaining[index] ?? remaining[index - 1];
			if (nextTarget) nextTarget.focus();
			else this.#ui.listTitle.focus();
		} catch (error) {
			announce(this.#ui.listStatus, this.#messageOf(error), "error");
			throw error;
		}
	}

	#messageOf(error: unknown): string {
		return error instanceof api.ApiError &&
				error.code === "billing_not_configured"
			? "Stripe is not configured on this server, so there are no coupons to manage."
			: error instanceof Error
			? error.message
			: "Something went wrong.";
	}
}
