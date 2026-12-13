/**
 * The brand masters from `assets/brand/vector`, inlined so the logo paints in
 * the first frame with no extra request.
 *
 * The light and `-dark` files differ only in their two fills, so the site
 * inlines the light master and maps those fills to theme tokens. That keeps
 * one copy of the geometry and lets `light-dark()` pick the right pair.
 */
import lockupSvg from "../../../assets/brand/vector/lockup.svg?raw";
import markSvg from "../../../assets/brand/vector/mark.svg?raw";

const INK = /fill="#17141F"/gi;
const PAINT = /fill="#3B2CF5"/gi;

/** Strips the master's fixed size, title and fills so CSS controls them. */
function themable(svg: string, label: string): string {
	return svg
		.replace(/\s(width|height)="[^"]*"/g, "")
		.replace(/<title>[^<]*<\/title>\s*/, "")
		.replace(/aria-label="[^"]*"/, `aria-label="${label}"`)
		.replace(INK, 'fill="var(--logo-ink, currentColor)"')
		.replace(
			PAINT,
			'fill="var(--logo-paint, currentColor)" class="logo-caret"',
		);
}

const lockup = themable(lockupSvg, "canvist");
/** Header copy of the lockup with `#canvist-lockup`, `#canvist-words`, and `#canvist-caret` so hero and footer can `<use>` them. */
export const lockupDef = lockup
	.replace(
		/(<svg\b[^>]*>)([\s\S]*)(<\/svg>)/,
		'$1<g id="canvist-lockup">$2</g>$3',
	)
	.replace(
		/<path(?=[^>]*fill="var\(--logo-ink)/,
		'<path id="canvist-words"',
	)
	.replace(
		/<path(?=[^>]*class="logo-caret")/,
		'<path id="canvist-caret"',
	);
/** Lightweight footer reference to the header's `#canvist-lockup` paths. */
export const lockupUse =
	'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240.1 64" role="img" aria-label="canvist"><use href="#canvist-lockup"/></svg>';
export const mark = themable(markSvg, "canvist");

export const GITHUB_URL = "https://github.com/canvist/canvist";

/** The GitHub mark path (`viewBox="0 0 16 16"`), shared across header, pricing and services. */
export const GITHUB_MARK_PATH =
	"M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z";
