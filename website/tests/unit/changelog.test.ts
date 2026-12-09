import { assertEquals, assertThrows } from "@std/assert";
import {
	CHANGELOG_DIRECTORY,
	ChangelogError,
	compareVersionsDescending,
	entrySummary,
	latestEditorRelease,
	loadReleases,
	nowrapShortLinks,
	parseRelease,
	USER_CHANGE_TYPES,
} from "../../src/lib/changelog.ts";

const REPO_ROOT = new URL("../../../", import.meta.url).pathname;

/** The shape of `fixtures/changelog-release.json`. */
interface FixtureRelease {
	title: string;
	sections: { title: string; entries: Record<string, unknown>[] }[];
}

/** A release exactly as `monochange preview` renders the `website` output. */
const fixture = (): FixtureRelease =>
	JSON.parse(
		Deno.readTextFileSync(
			new URL("./fixtures/changelog-release.json", import.meta.url),
		),
	);

/** The fixture with its only entry changed, as monochange would write it. */
function withEntry(changes: Record<string, unknown>): FixtureRelease {
	const release = fixture();
	const entry = release.sections[0]?.entries[0];
	if (entry === undefined) throw new Error("the fixture has no entry");
	Object.assign(entry, changes);
	return release;
}

Deno.test("a monochange release file parses into version, date, and entries", () => {
	const release = parseRelease(fixture(), "0.1.1.json");
	assertEquals(release.version, "0.1.1");
	assertEquals(release.date, "2026-10-19");
	assertEquals(release.sections.map((section) => section.title), ["New"]);
	const [entry] = release.sections[0]?.entries ?? [];
	assertEquals(entry?.type, "user_feature");
	assertEquals(entry?.summary, "The canvist website is live");
	// The changeset's "User impact" heading is the lint's marker, not content.
	assertEquals(
		entry?.details.startsWith("You can now see what canvist is"),
		true,
	);
});

Deno.test("a developer-stream entry never reaches the site", () => {
	const error = assertThrows(
		() =>
			parseRelease(
				withEntry({ stream: "default", change_type: "feat" }),
				"0.1.2.json",
			),
		ChangelogError,
	);
	assertEquals(
		error.message.includes("only the `user` stream belongs on the website"),
		true,
	);
});

Deno.test("a developer change type is rejected even when labelled as the user stream", () => {
	for (const type of ["feat", "fix", "breaking", "docs", "none"]) {
		assertThrows(
			() => parseRelease(withEntry({ change_type: type }), "0.1.2.json"),
			ChangelogError,
			"is not user-facing",
		);
	}
});

Deno.test("a title without a version and date fails the build", () => {
	const release = fixture();
	release.title =
		"app [0.1.1](https://github.com/canvist/canvist/releases/tag/app/v0.1.1)";
	assertThrows(
		() => parseRelease(release, "0.1.1.json"),
		ChangelogError,
		"must read",
	);
});

Deno.test("the site's user types are exactly monochange's user-stream types", () => {
	const config = Deno.readTextFileSync(`${REPO_ROOT}monochange.toml`);
	const declared = [...config.matchAll(/^(\w+) = \{[^}\n]*stream = "user"/gm)]
		.map(([, type]) => type)
		.sort();
	assertEquals(declared, [...USER_CHANGE_TYPES].sort());
});

Deno.test("every committed release file is a valid user-stream release", async () => {
	const releases = await loadReleases(`${REPO_ROOT}${CHANGELOG_DIRECTORY}`);
	for (const release of releases) {
		for (const section of release.sections) {
			for (const entry of section.entries) {
				assertEquals(USER_CHANGE_TYPES.includes(entry.type), true);
			}
		}
	}
});

Deno.test("releases sort newest first, with a release above its prereleases", () => {
	const versions = [
		"0.2.0-rc.1",
		"0.1.10",
		"0.2.0",
		"0.1.9",
		"1.0.0",
		"0.2.0-rc.2",
	];
	assertEquals(versions.sort(compareVersionsDescending), [
		"1.0.0",
		"0.2.0",
		"0.2.0-rc.2",
		"0.2.0-rc.1",
		"0.1.10",
		"0.1.9",
	]);
});

Deno.test("latestEditorRelease reads the newest release's headlines", () => {
	const markdown = [
		"# Changelog",
		"",
		"## [0.2.2](https://github.com/canvist/canvist/releases/tag/v0.2.2) (2026-11-25)",
		"",
		"### 🚀 Feature",
		"",
		"#### `@canvist/headless` splits into packages",
		"",
		"_Owner:_ [@someone](https://github.com/someone)",
		"",
		"It held everything. Each part now has its own **package**.",
		"",
		"##### Migrating",
		"",
		"- Import from `@canvist/collab`.",
		"",
		"### 🐛 Fixed",
		"",
		"#### Destroying an editor stops its work",
		"",
		"- A destroyed editor no longer calls into [WebAssembly](https://example.test).",
		"- A second `destroy()` does nothing.",
		"",
		"## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)",
		"",
		"### 🚀 Feature",
		"",
		"#### Older",
	].join("\n");
	assertEquals(latestEditorRelease(markdown), {
		version: "0.2.2",
		date: "2026-11-25",
		url: "https://github.com/canvist/canvist/releases/tag/v0.2.2",
		sections: [
			{
				title: "New",
				entries: [{
					title: "`@canvist/headless` splits into packages",
					url:
						"https://github.com/canvist/canvist/blob/v0.2.2/changelog.md#canvistheadless-splits-into-packages",
					summary:
						"It held everything. Each part now has its own package. Existing code needs an edit to upgrade.",
					migration:
						"https://github.com/canvist/canvist/blob/v0.2.2/changelog.md#migrating",
				}],
			},
			{
				title: "Fixed",
				entries: [{
					title: "Destroying an editor stops its work",
					url:
						"https://github.com/canvist/canvist/blob/v0.2.2/changelog.md#destroying-an-editor-stops-its-work",
					summary:
						"A destroyed editor no longer calls into WebAssembly. 1\u00a0more in the notes.",
					migration: null,
				}],
			},
		],
	});
	assertEquals(latestEditorRelease("# Changelog\n"), undefined);
});

Deno.test("latestEditorRelease marks crate names as code and numbers repeated anchors", () => {
	const markdown = [
		"## [0.3.0](https://example.test/v0.3.0) (2026-12-01)",
		"### Fixed",
		"#### Fix it",
		"##### Fix it",
		"#### One crate per extension, combined by canvist_extensions",
		"```md",
		"#### Not a heading",
		"```",
		"#### Fix it",
	].join("\n");
	const entries = latestEditorRelease(markdown)?.sections[0]?.entries ?? [];
	assertEquals(entries.map((entry) => entry.title), [
		"Fix it",
		"One crate per extension, combined by `canvist_extensions`",
		"Fix it",
	]);
	assertEquals(entries.map((entry) => entry.url.split("#")[1]), [
		"fix-it",
		"one-crate-per-extension-combined-by-canvist_extensions",
		"fix-it-2",
	]);
});

Deno.test("entrySummary keeps code spans whole and ends a long sentence at its colon", () => {
	assertEquals(
		entrySummary([
			"Export no longer escapes `a. b`, `` ` `` or `_` in text. Older text.",
		]),
		"Export no longer escapes `a. b`, `` ` `` or `_` in text.",
	);
	assertEquals(
		entrySummary([
			`Each crate is now its own package under \`crates\`: ${
				"a, ".repeat(60)
			}and so on.`,
		]),
		"Each crate is now its own package under `crates`.",
	);
	assertEquals(entrySummary(["| table |", "<details>"]), "");
});

Deno.test("entrySummary gives a leaning sentence its subject, and keeps a count with its noun", () => {
	assertEquals(
		entrySummary([
			"`pkg` carried every feature: a, b and c in one install. Each now has its own package.",
		]),
		"`pkg` carried every feature. Each now has its own package.",
	);
	assertEquals(
		entrySummary(["- Links now resolve.", "- Two.", "- Three."]),
		"Links now resolve. 2\u00a0more in the notes.",
	);
});

Deno.test("latestEditorRelease rewrites commit-style headlines but keeps their anchors", () => {
	const markdown = [
		"## [0.3.0](https://example.test/v0.3.0) (2026-12-01)",
		"### Fixed",
		"#### Fix bugs found reviewing every extension",
		"Links now resolve.",
	].join("\n");
	const entry = latestEditorRelease(markdown)?.sections[0]?.entries[0];
	assertEquals(entry?.title, "Fixes from a review of every extension");
	assertEquals(
		entry?.url.endsWith("#fix-bugs-found-reviewing-every-extension"),
		true,
	);
});

Deno.test("latestEditorRelease files a collapsed Performance group as its own section", () => {
	const markdown = [
		"## [0.3.0](https://example.test/v0.3.0) (2026-12-01)",
		"### Fixed",
		"#### Fix it",
		"<details>",
		"<summary><strong>⚡ Performance</strong></summary>",
		"#### Lay out faster",
		"Layout now skips work.",
		"</details>",
	].join("\n");
	const sections = latestEditorRelease(markdown)?.sections ?? [];
	assertEquals(sections.map((section) => section.title), ["Fixed", "Faster"]);
	assertEquals(sections[1]?.entries[0]?.summary, "Layout now skips work.");
});

Deno.test("short links in an entry's notes never break across lines", () => {
	assertEquals(
		nowrapShortLinks('See the <a href="/pricing">pricing page</a>.'),
		'See the <a href="/pricing" class="nowrap">pricing page</a>.',
	);
	assertEquals(
		nowrapShortLinks('<a class="x" href="/a">one two three</a>'),
		'<a class="nowrap x" href="/a">one two three</a>',
	);
	// Four words may wrap, and a link with markup inside is left alone.
	const long =
		'<a href="/a">one two three four</a> <a href="/b"><code>x</code></a>';
	assertEquals(nowrapShortLinks(long), long);
});
