/**
 * The query a link asks search to open with: `#search`, `#search=<query>`,
 * `?search` or `?search=<query>`. `undefined` means the link doesn't ask for
 * search; `""` opens it empty.
 */
export function searchOnArrival(
	hash: string,
	query: string,
): string | undefined {
	const fromHash = /^#search(?:=(.*))?$/.exec(hash);
	if (fromHash !== null) return decodeQuery(fromHash[1] ?? "");
	const params = new URLSearchParams(query);
	if (params.has("search")) return (params.get("search") ?? "").trim();
	return undefined;
}

function decodeQuery(raw: string): string {
	try {
		return decodeURIComponent(raw.replace(/\+/g, " ")).trim();
	} catch {
		return raw.trim();
	}
}
