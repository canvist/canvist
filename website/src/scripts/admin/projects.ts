/** The projects tab: every project, its plan, and this month's usage. */

import { formatCount, type Project } from "../../lib/admin.ts";
import { h } from "./dom.ts";

const STANDING: Record<Project["standing"], string> = {
	ok: "Within plan",
	approaching: "Near the limit",
	over: "Over, billed",
	capped: "At the free cap",
};

function usage(project: Project): string {
	const included = project.included_documents === null
		? "custom"
		: formatCount(project.included_documents);
	return `${formatCount(project.active_documents)} of ${included}`;
}

function formatSubscription(status: string | null): string {
	if (!status) return "None";
	const clean = status.replaceAll("_", " ");
	return clean.charAt(0).toUpperCase() + clean.slice(1);
}

function row(project: Project, give: (project: Project) => void): HTMLElement {
	const nameId = `project-name-${project.id}`;
	const button = h(
		"button",
		{
			type: "button",
			class: "link-button",
			"aria-describedby": nameId,
		},
		"Give a coupon",
	);
	const standing = h(
		"span",
		{ class: "projects__standing", "data-standing": project.standing },
		STANDING[project.standing],
	);
	button.addEventListener("click", () => give(project));

	const subStatus = project.subscription_status;
	const subAlert = subStatus === "past_due" || subStatus === "unpaid";

	return h(
		"tr",
		{ role: "row" },
		h(
			"th",
			{ scope: "row", role: "rowheader" },
			h("span", { id: nameId, class: "projects__name" }, project.name),
			h("span", { class: "projects__id code-label" }, project.id),
		),
		h(
			"td",
			{ role: "cell", class: "projects__plan", "data-label": "Plan" },
			project.plan,
		),
		h(
			"td",
			{ role: "cell", "data-label": "Documents this month" },
			h("span", { class: "code-label" }, usage(project)),
			standing,
		),
		h(
			"td",
			{
				role: "cell",
				class: "projects__sub",
				"data-label": "Subscription",
				"data-alert": subAlert ? "true" : undefined,
			},
			formatSubscription(subStatus),
		),
		h(
			"td",
			{ role: "cell", class: "projects__action", "data-label": "Action" },
			button,
		),
	);
}

/** Draw `projects` into `target`; `give` starts a private coupon for one. */
export function renderProjects(
	target: HTMLElement,
	projects: Project[],
	give: (project: Project) => void,
): void {
	delete target.dataset["tone"];
	if (projects.length === 0) {
		target.replaceChildren(h("p", { class: "empty" }, "No projects yet."));
		return;
	}

	const head = h(
		"thead",
		{ role: "rowgroup" },
		h(
			"tr",
			{ role: "row" },
			h("th", { scope: "col", role: "columnheader" }, "Project"),
			h("th", { scope: "col", role: "columnheader" }, "Plan"),
			h("th", { scope: "col", role: "columnheader" }, "Documents this month"),
			h("th", { scope: "col", role: "columnheader" }, "Subscription"),
			h(
				"th",
				{ scope: "col", role: "columnheader" },
				h("span", { class: "visually-hidden" }, "Actions"),
			),
		),
	);
	const body = h(
		"tbody",
		{ role: "rowgroup" },
		...projects.map((project) => row(project, give)),
	);
	target.replaceChildren(
		h("table", { class: "projects", role: "table" }, head, body),
	);
}
