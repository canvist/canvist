/**
 * The website's changelog: the `user` release stream that monochange writes
 * to `src/content/changelog/<version>.json`, one file per app release (see
 * `[changelog.outputs.website]` in `monochange.toml`).
 *
 * Only user-facing change types may reach the page. Parsing rejects any entry
 * from another stream or of another type, so a developer note that slipped
 * into these files fails the build instead of being published.
 */

import { existsSync } from "node:fs";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";

/** Where monochange writes the release files, relative to the repository root. */
export const CHANGELOG_DIRECTORY = "website/src/content/changelog";

/** The user-stream change types declared in `monochange.toml`. */
export const USER_CHANGE_TYPES = [
	"user_feature",
	"user_fix",
	"user_change",
	"pricing",
] as const;

export type UserChangeType = (typeof USER_CHANGE_TYPES)[number];

export interface ChangelogEntry {
	readonly type: UserChangeType;
	readonly summary: string;
	/** Markdown, without the changeset's "User impact" heading. */
	readonly details: string;
}

export interface ChangelogSection {
	readonly title: string;
	readonly entries: readonly ChangelogEntry[];
}

export interface ChangelogRelease {
	readonly version: string;
	/** `YYYY-MM-DD`, the day the release was prepared. */
	readonly date: string;
	readonly sections: readonly ChangelogSection[];
}

/** `changelog_version_title` on the `app` group renders `<version> (<date>)`. */
const TITLE = /^(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?) \((\d{4}-\d{2}-\d{2})\)$/;

/** monochange renders the changeset's `## User impact` two levels deeper. */
const USER_IMPACT_HEADING = /^#{1,6} User impact\s*\n+/;

export class ChangelogError extends Error {
	override name = "ChangelogError";
}

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isUserChangeType(value: unknown): value is UserChangeType {
	return USER_CHANGE_TYPES.some((type) => type === value);
}

function field(
	record: Record<string, unknown>,
	key: string,
	where: string,
): string {
	const value = record[key];
	if (typeof value !== "string") {
		throw new ChangelogError(`${where}: \`${key}\` must be a string`);
	}
	return value;
}

function list(
	record: Record<string, unknown>,
	key: string,
	where: string,
): unknown[] {
	const value = record[key];
	if (!Array.isArray(value)) {
		throw new ChangelogError(`${where}: \`${key}\` must be an array`);
	}
	return value;
}

function parseEntry(value: unknown, where: string): ChangelogEntry {
	if (!isRecord(value)) {
		throw new ChangelogError(`${where}: entries must be objects`);
	}
	const stream = field(value, "stream", where);
	if (stream !== "user") {
		throw new ChangelogError(
			`${where}: entry from the \`${stream}\` stream; only the \`user\` stream belongs on the website`,
		);
	}
	const type = value["change_type"];
	if (!isUserChangeType(type)) {
		throw new ChangelogError(
			`${where}: change type \`${
				String(type)
			}\` is not user-facing (expected one of ${USER_CHANGE_TYPES.join(", ")})`,
		);
	}
	const details = typeof value["details_markdown"] === "string"
		? value["details_markdown"]
		: "";
	return {
		type,
		summary: field(value, "summary", where),
		details: details.replace(USER_IMPACT_HEADING, "").trim(),
	};
}

/**
 * Parse one release file. `source` names the file in error messages.
 *
 * @throws {ChangelogError} when the file is not a user-stream release.
 */
export function parseRelease(value: unknown, source: string): ChangelogRelease {
	if (!isRecord(value)) {
		throw new ChangelogError(`${source}: expected a JSON object`);
	}
	const title = field(value, "title", source);
	const [, version, date] = TITLE.exec(title) ?? [];
	if (version === undefined || date === undefined) {
		throw new ChangelogError(
			`${source}: title \`${title}\` must read \`<version> (<YYYY-MM-DD>)\``,
		);
	}
	const sections = list(value, "sections", source).map((section, index) => {
		const where = `${source} section ${index + 1}`;
		if (!isRecord(section)) {
			throw new ChangelogError(`${where}: sections must be objects`);
		}
		return {
			title: field(section, "title", where),
			entries: list(section, "entries", where).map((entry, position) =>
				parseEntry(entry, `${where} entry ${position + 1}`)
			),
		};
	});
	return { version, date, sections };
}

/**
 * Read and validate every release file in `directory`, newest first. A missing
 * directory means nothing has been released yet.
 */
export async function loadReleases(
	directory: string,
): Promise<ChangelogRelease[]> {
	if (!existsSync(directory)) return [];
	const names = (await readdir(directory)).filter((name) =>
		name.endsWith(".json")
	);
	const releases = await Promise.all(
		names.map(async (name) =>
			parseRelease(
				JSON.parse(await readFile(join(directory, name), "utf8")),
				name,
			)
		),
	);
	return releases.sort((left, right) =>
		compareVersionsDescending(left.version, right.version)
	);
}

/** Compare two semver versions, newest first. */
export function compareVersionsDescending(left: string, right: string): number {
	const parts = (version: string) => {
		const [core = "", prerelease] = version.split("-", 2);
		return { numbers: core.split(".").map(Number), prerelease };
	};
	const a = parts(left);
	const b = parts(right);
	for (let index = 0; index < 3; index++) {
		const difference = (b.numbers[index] ?? 0) - (a.numbers[index] ?? 0);
		if (difference !== 0) return difference;
	}
	// A release outranks its prereleases.
	if (a.prerelease === b.prerelease) return 0;
	if (a.prerelease === undefined) return -1;
	if (b.prerelease === undefined) return 1;
	return b.prerelease.localeCompare(a.prerelease, "en", { numeric: true });
}

/** One headline of an editor release. */
export interface EditorEntry {
	/** The headline, with crate and package names in backticks. */
	title: string;
	/** The headline's anchor in `changelog.md` at the release tag on GitHub. */
	url: string;
	/** One plain sentence on what changed, from the entry's notes (code spans kept in backticks). */
	summary: string;
	/**
	 * The entry's "Migrating" subsection on GitHub when it has one (existing
	 * code needs an edit), otherwise null.
	 */
	migration: string | null;
}

/** One editor release, read from the top of the repository's `changelog.md`. */
export interface EditorRelease {
	version: string;
	date: string;
	url: string;
	sections: { title: string; entries: EditorEntry[] }[];
}

/** monochange's category headings, in the page's own words. */
const EDITOR_SECTION_TITLES: Record<string, string> = {
	feature: "New",
	changed: "Changed",
	fixed: "Fixed",
	performance: "Faster",
};

/** Code spans (single or double backticks), so text inside them is never split or stripped. */
const CODE_SPAN = /``[^`]+(?:`[^`]+)*``|`[^`]+`/g;

/**
 * One plain sentence for an entry, from the first paragraph or list item of
 * its notes: the first sentence that says what is now true ("now", "no
 * longer"), else the first sentence. Links become their text, emphasis is
 * dropped, code spans stay; a long sentence ends at its first colon. A list
 * of changes says how many more the notes hold.
 */
export function entrySummary(body: readonly string[]): string {
	const lines = body.filter((line) =>
		line.trim() !== "" && !/^_(Packages|Owner|Review):?_/.test(line.trim()) &&
		!line.startsWith("|") && !line.startsWith("<")
	);
	const first = lines[0];
	if (first === undefined) return "";
	const isList = first.startsWith("- ");
	// The headline's own list; bold-led items after it are separate changes.
	const bold = first.startsWith("- **");
	let items = 0;
	for (const line of lines) {
		if (!line.startsWith("- ") || line.startsWith("- **") !== bold) break;
		items++;
	}
	const codes: string[] = [];
	const masked = first
		.replace(/^- /, "")
		.replace(CODE_SPAN, (code) => `\u0000${codes.push(code) - 1}\u0000`)
		.replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
		.replace(/\*\*([^*]+)\*\*/g, "$1")
		.replace(/(^|\W)_([^_]+)_(?=\W|$)/g, "$1$2")
		.trim();
	const sentences = masked.split(/(?<=[.!?:])\s+(?=[A-Z\u0000])/);
	const shorten = (text: string, limit = 170) =>
		(text.length > limit && text.includes(": ")
			? text.slice(0, text.indexOf(": "))
			: text).replace(/[:;,]$/, "").replace(/([^.!?])$/, "$1.");
	const lead = sentences[0] ?? "";
	const now = sentences.slice(0, 3).find((text) =>
		/\b(now|no longer)\b/.test(text)
	);
	let sentence = shorten(now ?? lead);
	// "Each now has its own package" needs the sentence that says what "each" is.
	if (now !== undefined && now !== lead && DANGLING.test(now)) {
		sentence = `${shorten(lead, 0)} ${sentence}`;
	}
	const text = sentence.replace(
		/\u0000(\d+)\u0000/g,
		(_, index) => codes[Number(index)] ?? "",
	);
	const more = isList ? items - 1 : 0;
	// "12 more" stays on one line.
	return more > 0 ? `${text} ${more}\u00a0more in the notes.` : text;
}

/** A sentence that leans on the one before it for its subject. */
const DANGLING =
	/^(Each|It|Its|They|Their|This|These|That|Those|Both|Either)\b/;

/**
 * Headlines in `changelog.md` are written as commits ("Fix bugs found…");
 * the page says what is now true. Keyed by the headline as written, so an
 * entry that is renamed upstream simply shows its own words again.
 */
export const EDITOR_HEADLINES: Readonly<Record<string, string>> = {
	"Write the table spans the grid was built with to HTML":
		"Table HTML keeps the spans browsers allow",
	"Fix bugs found reviewing every extension":
		"Fixes from a review of every extension",
	"Escape only what would read as Markdown syntax":
		"Markdown export escapes only what reads as syntax",
	"Lay out long words without rescanning them for every grapheme":
		"Long words lay out without rescanning every grapheme",
};

/** Summaries whose first sentence is too internal to stand alone, keyed the same way. */
export const EDITOR_SUMMARIES: Readonly<Record<string, string>> = {
	"Lay out long words without rescanning them for every grapheme":
		"A word with no break, such as a pasted URL, now wraps without rescanning the whole word at every cut, so a 40,000-character word no longer takes most of a second to lay out.",
};

/**
 * GitHub's heading anchor: lower case, punctuation (backticks, `@`, `/`,
 * `.`) dropped, spaces to hyphens, with `-1`, `-2` … on repeats.
 */
export function githubSlug(heading: string, seen: Map<string, number>): string {
	const base = heading
		.toLowerCase()
		.replace(/[^\p{L}\p{N}\s_-]/gu, "")
		.replace(/\s/g, "-");
	const count = seen.get(base) ?? 0;
	seen.set(base, count + 1);
	return count === 0 ? base : `${base}-${count}`;
}

/** Bare crate names (`canvist_extensions`) read as code, like the package names beside them. */
const codeCrateNames = (text: string) =>
	text
		.split(/(`[^`]*`)/)
		.map((part) =>
			part.startsWith("`")
				? part
				: part.replace(/\b(canvist_[a-z0-9_]+)\b/g, "`$1`")
		)
		.join("");

/**
 * The newest release in the editor's `changelog.md`: its version, date,
 * GitHub release link and the headline of every change, grouped as the
 * page groups them. Each headline links to its own section of
 * `changelog.md` at the release tag, and says when it needs a migration.
 * Returns undefined when there is no release yet.
 */
export function latestEditorRelease(
	markdown: string,
	repositoryUrl = "https://github.com/canvist/canvist",
): EditorRelease | undefined {
	const lines = markdown.split("\n");
	const start = lines.findIndex((line) => line.startsWith("## ["));
	if (start === -1) return undefined;
	const head = /^## \[([^\]]+)\]\(([^)]+)\) \((\d{4}-\d{2}-\d{2})\)/.exec(
		lines[start] ?? "",
	);
	if (!head) return undefined;
	const [, version = "", url = "", date = ""] = head;
	const file = `${repositoryUrl}/blob/v${version}/changelog.md`;
	// Anchors count every heading above, as GitHub does, so repeats get their suffix.
	const seen = new Map<string, number>();
	let inFence = false;
	const headingText = (line: string) => /^#{1,6} (.+)$/.exec(line)?.[1]?.trim();
	for (const line of lines.slice(0, start)) {
		if (line.startsWith("```")) inFence = !inFence;
		const text = inFence ? undefined : headingText(line);
		if (text !== undefined) githubSlug(text, seen);
	}
	const sections: EditorRelease["sections"] = [];
	// Each entry's headline as `changelog.md` writes it, for the override maps.
	const written = new Map<EditorEntry, string>();
	const summaryOf = (entry: EditorEntry, notes: readonly string[]) =>
		EDITOR_SUMMARIES[written.get(entry) ?? ""] ?? entrySummary(notes);
	// The notes under the current headline, for its summary.
	let body: string[] | undefined;
	const finish = () => {
		const entry = sections.at(-1)?.entries.at(-1);
		if (entry && body) entry.summary = summaryOf(entry, body);
		body = undefined;
	};
	for (const line of lines.slice(start)) {
		if (line.startsWith("```")) inFence = !inFence;
		if (inFence) continue;
		if (line.startsWith("## ") && line !== lines[start]) break;
		// Collapsed groups (Performance) open with a <summary>, not a heading.
		const collapsed = /^<summary><strong>\W*(\w[\w ]*)<\/strong><\/summary>/
			.exec(line);
		if (collapsed) {
			finish();
			const key = (collapsed[1] ?? "").trim().toLowerCase();
			sections.push({
				title: EDITOR_SECTION_TITLES[key] ?? (collapsed[1] ?? "").trim(),
				entries: [],
			});
			continue;
		}
		const text = headingText(line);
		if (text === undefined) {
			body?.push(line);
			continue;
		}
		const anchor = githubSlug(text, seen);
		const category = /^### \W*(\w[\w ]*)$/.exec(line);
		if (category) {
			finish();
			const key = (category[1] ?? "").trim().toLowerCase();
			sections.push({
				title: EDITOR_SECTION_TITLES[key] ?? (category[1] ?? "").trim(),
				entries: [],
			});
			continue;
		}
		if (line.startsWith("#### ") && sections.length > 0) {
			finish();
			sections.at(-1)?.entries.push({
				title: codeCrateNames(EDITOR_HEADLINES[text] ?? text),
				url: `${file}#${anchor}`,
				summary: "",
				migration: null,
			});
			written.set(sections.at(-1)?.entries.at(-1) as EditorEntry, text);
			body = [];
			continue;
		}
		if (/^#{5,6} Migrat/i.test(line)) {
			const entry = sections.at(-1)?.entries.at(-1);
			if (entry) {
				entry.migration = `${file}#${anchor}`;
				if (body) entry.summary = summaryOf(entry, body);
				entry.summary =
					`${entry.summary} Existing code needs an edit to upgrade.`.trim();
				body = undefined;
			}
		}
		// Any other heading ends the headline's first paragraph.
		if (
			body && body.some((kept) => kept.trim() !== "" && !kept.startsWith("_"))
		) finish();
	}
	finish();
	return {
		version,
		date,
		url,
		sections: sections.filter((section) => section.entries.length > 0),
	};
}

/**
 * Short links in an entry's notes (three words or fewer, with no markup
 * inside) never break across lines, as DESIGN.md asks of links in muted
 * copy: "pricing page" stays one target, not "pricing / page".
 */
export function nowrapShortLinks(html: string): string {
	return html.replace(
		/<a\b([^>]*)>([^<]*)<\/a>/g,
		(link, attributes: string, text: string) => {
			const words = text.trim().split(/\s+/).filter(Boolean);
			if (words.length === 0 || words.length > 3) return link;
			const withClass = /\bclass\s*=\s*"/.test(attributes)
				? attributes.replace(/\bclass\s*=\s*"/, 'class="nowrap ')
				: `${attributes} class="nowrap"`;
			return `<a${withClass}>${text}</a>`;
		},
	);
}
