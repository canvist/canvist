/**
 * canvist's code colours: one hue (Paint) at a few strengths, plus Ink and
 * Paper, so code on the site never borrows another palette and nothing in it
 * reads as an error. Every colour is at least 4.5:1 on the code background
 * (`--raised`: white in light mode, #201C2B in dark).
 *
 * The docs' Shiki highlighting uses the two themes below; the sandbox editor
 * uses the same values as CSS variables (`src/styles/sandbox.css`). Change
 * them together.
 */
export const codeColours = {
	light: {
		text: "#17141f", // Ink, 18.2:1
		keyword: "#3b2cf5", // Paint, 7.3:1
		tint: "#6355d4", // functions, types, numbers: a lighter Paint, 5.5:1
		string: "#4d4762", // --text-muted, 8.8:1
		comment: "#6b6584", // italic, 5.5:1
		background: "#ffffff",
	},
	dark: {
		text: "#f5f3ff", // Paper, 15.2:1
		keyword: "#a49cff", // chip 5, 7.0:1
		tint: "#cfc8ff", // chip 6, 10.6:1
		string: "#b9b3d3", // --text-muted, 8.3:1
		comment: "#948daf", // italic, 5.3:1
		background: "#201c2b",
	},
} as const;

type Palette = (typeof codeColours)[keyof typeof codeColours];

function theme(name: string, type: "light" | "dark", colours: Palette) {
	return {
		name,
		type,
		fg: colours.text,
		bg: colours.background,
		colors: {
			"editor.foreground": colours.text,
			"editor.background": colours.background,
		},
		settings: [
			{
				settings: { foreground: colours.text, background: colours.background },
			},
			{
				scope: ["comment", "punctuation.definition.comment"],
				settings: { foreground: colours.comment, fontStyle: "italic" },
			},
			{
				scope: [
					"keyword",
					"storage",
					"storage.type",
					"storage.modifier",
					"variable.language",
					"constant.language",
					"entity.name.tag",
					"punctuation.definition.tag",
					"support.type.property-name.json",
				],
				settings: { foreground: colours.keyword },
			},
			{
				scope: [
					"string",
					"string.template",
					"punctuation.definition.string",
					"markup.inline.raw",
					"markup.raw",
				],
				settings: { foreground: colours.string },
			},
			{
				scope: [
					"entity.name.function",
					"support.function",
					"meta.function-call entity.name.function",
					"entity.name.type",
					"entity.name.class",
					"entity.other.inherited-class",
					"support.type",
					"support.class",
					"entity.other.attribute-name",
					"constant.numeric",
					"constant.other",
					"variable.other.constant",
					"entity.name.namespace",
					"entity.name.module",
				],
				settings: { foreground: colours.tint },
			},
			{
				scope: ["markup.heading", "markup.bold"],
				settings: { foreground: colours.keyword, fontStyle: "bold" },
			},
			{ scope: ["markup.italic"], settings: { fontStyle: "italic" } },
		],
	};
}

export const canvistLight = theme("canvist-light", "light", codeColours.light);
export const canvistDark = theme("canvist-dark", "dark", codeColours.dark);
