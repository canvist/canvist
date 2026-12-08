/**
 * What a code block's Copy button copies, for its accessible name: "Copy
 * TypeScript code", so a list of buttons tells the blocks apart. The visible
 * word stays "Copy"; the rest is read, not shown. `label` is the block's
 * language label as the build wrote it ("TypeScript", "Diagram", or empty).
 */
export function copyTarget(label: string): string {
	const name = label.trim();
	if (name === "") return "code";
	if (name === "Diagram") return "diagram";
	return `${name} code`;
}
