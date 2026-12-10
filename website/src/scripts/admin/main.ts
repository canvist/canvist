/**
 * The admin dashboard at /admin: sign-in by email, then analytics,
 * coupons and projects in tabs.
 *
 * A sign-in link lands here as `/admin#token=…`. The fragment never reaches
 * a server log; it is traded for a session cookie and wiped from the
 * address bar at once.
 */

import type { Project } from "../../lib/admin.ts";
import { renderReport } from "./analytics.ts";
import * as api from "./api.ts";
import { CouponsTab } from "./coupons.ts";
import { announce, clearAnnouncement, need, showRetryError } from "./dom.ts";
import { renderProjects } from "./projects.ts";

const root = need<HTMLElement>(document, "[data-admin]");
const status = need<HTMLElement>(root, "[data-admin-status]");
const signInView = need<HTMLElement>(root, '[data-view="sign-in"]');
const dashboardView = need<HTMLElement>(root, '[data-view="dashboard"]');
const signedIn = need<HTMLElement>(root, "[data-signed-in]");
const signedOutNote = root.querySelector<HTMLElement>("[data-signed-out]");
const couponsTab = new CouponsTab(need(root, "#panel-coupons"));

let days = 30;
let reportToken = 0;
let projects: Project[] = [];

function messageOf(error: unknown): string {
	return error instanceof Error ? error.message : "Something went wrong.";
}

function syncScrollFocus(container: HTMLElement): void {
	if (container.scrollWidth > container.clientWidth + 1) {
		container.setAttribute("tabindex", "0");
	} else {
		container.removeAttribute("tabindex");
	}
}

function showSignIn(message?: string, moveFocus = false): void {
	status.hidden = true;
	dashboardView.hidden = true;
	signedIn.hidden = true;
	if (signedOutNote) signedOutNote.hidden = false;
	signInView.hidden = false;
	const result = need<HTMLElement>(signInView, "[data-sign-in-result]");
	if (message) {
		announce(result, message, "error");
	} else {
		clearAnnouncement(result);
	}
	if (moveFocus) {
		need<HTMLInputElement>(signInView, "#admin-email").focus();
	}
}

async function loadReport(): Promise<void> {
	const panel = need<HTMLElement>(root, "#panel-analytics");
	const reportTarget = need<HTMLElement>(panel, "[data-report]");
	const requestId = ++reportToken;
	const requestedDays = days;
	panel.setAttribute("aria-busy", "true");
	try {
		const report = await api.report(requestedDays);
		if (requestId !== reportToken) return;
		renderReport(panel, report, requestedDays);
	} catch (error) {
		if (requestId !== reportToken) return;
		showRetryError(reportTarget, messageOf(error), () => void loadReport());
	} finally {
		if (requestId === reportToken) panel.removeAttribute("aria-busy");
	}
}

async function loadProjects(): Promise<void> {
	const panel = need<HTMLElement>(root, "#panel-projects");
	const target = need<HTMLElement>(panel, "[data-projects]");
	panel.setAttribute("aria-busy", "true");
	try {
		projects = await api.projects();
		couponsTab.setProjects(projects);
		renderProjects(target, projects, (project) => {
			selectTab("coupons");
			couponsTab.giveTo(project);
		});
		syncScrollFocus(target);
	} catch (error) {
		showRetryError(target, messageOf(error), () => void loadProjects());
		target.removeAttribute("tabindex");
	} finally {
		panel.removeAttribute("aria-busy");
	}
}

function showDashboard(admin: string): void {
	const fromSignIn = !signInView.hidden;
	status.hidden = true;
	signInView.hidden = true;
	dashboardView.hidden = false;
	signedIn.hidden = false;
	if (signedOutNote) signedOutNote.hidden = true;
	need(root, "[data-admin-who]").textContent = admin;
	if (fromSignIn) {
		need<HTMLElement>(root, "#tab-analytics").focus();
	}
	void loadReport();
	void loadProjects().then(() => couponsTab.load());
}

/** Tabs follow the ARIA pattern: arrow/Home/End keys move, selected one is in tab order. */
function selectTab(name: string, focus = false): void {
	for (const tab of root.querySelectorAll<HTMLButtonElement>('[role="tab"]')) {
		const selected = tab.dataset["tab"] === name;
		tab.setAttribute("aria-selected", String(selected));
		tab.tabIndex = selected ? 0 : -1;
		need<HTMLElement>(root, `#${tab.getAttribute("aria-controls")}`).hidden =
			!selected;
		if (selected && focus) tab.focus();
	}
	if (name === "projects") {
		syncScrollFocus(need<HTMLElement>(root, "[data-projects]"));
	}
}

function wireTabs(): void {
	const tabs = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
	for (const [index, tab] of tabs.entries()) {
		tab.addEventListener("click", () => selectTab(tab.dataset["tab"] ?? ""));
		tab.addEventListener("keydown", (event) => {
			const nextIndex = event.key === "ArrowRight"
				? (index + 1) % tabs.length
				: event.key === "ArrowLeft"
				? (index - 1 + tabs.length) % tabs.length
				: event.key === "Home"
				? 0
				: event.key === "End"
				? tabs.length - 1
				: undefined;
			if (nextIndex === undefined) return;
			event.preventDefault();
			const next = tabs[nextIndex];
			selectTab(next?.dataset["tab"] ?? "", true);
		});
	}
}

function wireRange(): void {
	for (
		const button of root.querySelectorAll<HTMLButtonElement>("[data-days]")
	) {
		button.addEventListener("click", () => {
			const nextDays = Number(button.dataset["days"]);
			if (nextDays === days) return;
			days = nextDays;
			for (
				const other of root.querySelectorAll<HTMLButtonElement>("[data-days]")
			) {
				other.setAttribute("aria-pressed", String(other === button));
			}
			void loadReport();
		});
	}
}

function wireSignIn(): void {
	const form = need<HTMLFormElement>(signInView, "[data-sign-in]");
	const emailInput = need<HTMLInputElement>(form, "#admin-email");
	const result = need<HTMLElement>(signInView, "[data-sign-in-result]");
	const submit = need<HTMLButtonElement>(form, "button[type=submit]");
	const clearEmailInvalid = () => {
		emailInput.removeAttribute("aria-invalid");
		if (emailInput.getAttribute("aria-describedby") === result.id) {
			emailInput.removeAttribute("aria-describedby");
		}
	};
	emailInput.addEventListener("input", clearEmailInvalid);

	form.addEventListener("submit", async (event) => {
		event.preventDefault();
		clearEmailInvalid();
		const email = emailInput.value.trim();
		if (!email || !emailInput.validity.valid) {
			emailInput.setAttribute("aria-invalid", "true");
			emailInput.setAttribute("aria-describedby", result.id);
			announce(
				result,
				email
					? "Enter a valid email address."
					: "Enter your admin email address.",
				"error",
			);
			emailInput.focus();
			return;
		}
		const idleLabel = submit.textContent ?? "Email me a link";
		submit.disabled = true;
		submit.textContent = "Sending…";
		try {
			await api.requestLink(email);
			announce(
				result,
				"If that address can sign in, a link is on its way. It works for 15 minutes.",
			);
		} catch (error) {
			announce(result, messageOf(error), "error");
		} finally {
			submit.disabled = false;
			submit.textContent = idleLabel;
		}
	});

	const signOutButton = need<HTMLButtonElement>(root, "[data-sign-out]");
	signOutButton.addEventListener("click", async () => {
		const idleLabel = signOutButton.textContent ?? "Sign out";
		signOutButton.disabled = true;
		signOutButton.textContent = "Signing out…";
		try {
			await api.signOut();
			showSignIn(undefined, true);
		} catch (error) {
			status.hidden = false;
			announce(status, messageOf(error), "error");
		} finally {
			signOutButton.disabled = false;
			signOutButton.textContent = idleLabel;
		}
	});
}

/** canvist Cloud answers 404 on every admin route until admins are configured. */
const NOT_SET_UP = 404;

/** Arrived from a sign-in link: trade its token, then wipe it from the address bar. */
async function signInWithLink(token: string): Promise<void> {
	history.replaceState(null, "", location.pathname);

	try {
		showDashboard(await api.startSession(token));
	} catch (error) {
		if (error instanceof api.ApiError && error.status === NOT_SET_UP) {
			status.hidden = false;
			announce(
				status,
				"Admin is not set up on this server: set CANVIST_ADMIN_EMAILS and CANVIST_ADMIN_URL.",
				"error",
			);
			return;
		}
		if (
			error instanceof api.ApiError &&
			(error.status === 400 || error.status === 401)
		) {
			// Links are not single-use: an expired or forged one lands here either
			// way, and either way the answer is to ask again.
			showSignIn("That link has expired. Ask for a new one.", true);
			return;
		}
		showSignIn(
			`${messageOf(error)} Ask for a new link or try again in a moment.`,
			true,
		);
	}
}

/** Arrived directly: resume the session cookie's session, if any. */
async function resumeSession(): Promise<void> {
	try {
		const admin = await api.currentAdmin();
		if (admin === null) {
			showSignIn();
			return;
		}
		showDashboard(admin);
	} catch (error) {
		if (error instanceof api.ApiError && error.status === 401) {
			showSignIn();
			return;
		}
		if (error instanceof api.ApiError && error.status === NOT_SET_UP) {
			status.hidden = false;
			announce(
				status,
				"Admin is not set up on this server: set CANVIST_ADMIN_EMAILS and CANVIST_ADMIN_URL.",
				"error",
			);
			return;
		}
		status.hidden = false;
		showRetryError(status, messageOf(error), () => void resumeSession());
	}
}

wireTabs();
wireRange();
wireSignIn();
window.addEventListener("resize", () => {
	syncScrollFocus(need<HTMLElement>(root, "[data-projects]"));
});

function linkToken(): string | null {
	return new URLSearchParams(location.hash.slice(1)).get("token");
}

// A link opened in a tab already on /admin changes only the fragment.
window.addEventListener("hashchange", () => {
	const token = linkToken();
	if (token) void signInWithLink(token);
});

const token = linkToken();
void (token ? signInWithLink(token) : resumeSession());
