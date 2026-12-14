/**
 * Optimize a built WebAssembly module for size on the wire using `wasm-opt`.
 *
 * `wasm-pack`'s default `wasm-opt` pass inlines small functions, which shrinks
 * raw bytes slightly while inflating gzip size because duplicated bodies
 * compress worse than calls. Passing `-O3` with all inlining thresholds set to
 * `0` produces the smallest gzipped output, and `--converge` trims a bit more
 * on smaller modules (< 2.5 MiB raw) without slowing down multi-megabyte builds
 * under JS-emulated `binaryen`.
 *
 * Usage:
 *   node ../../tools/wasm/optimize-wasm.ts <path-to-bg.wasm> [--simd] [--no-converge]
 *
 * @module
 */
import { execFileSync } from "node:child_process";
import {
	accessSync,
	constants,
	existsSync,
	readFileSync,
	statSync,
	writeFileSync,
} from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const CONVERGE_MAX_RAW_BYTES = 2_500_000;
const MIN_NATIVE_WASM_OPT_VERSION = 132;

const args = process.argv.slice(2);
const enableSimd = args.includes("--simd");
const disableConverge = args.includes("--no-converge");
const targetArg = args.find((arg) => !arg.startsWith("--"));

if (!targetArg) {
	console.error(
		"Usage: optimize-wasm.ts <path-to-wasm> [--simd] [--no-converge]",
	);
	process.exit(1);
}

const modulePath = resolve(process.cwd(), targetArg);

function wasmOptVersion(binary: string): number | undefined {
	try {
		const output = execFileSync(binary, ["--version"], {
			encoding: "utf8",
			stdio: ["ignore", "pipe", "ignore"],
		});
		const match = /\bversion\s+(\d+)/i.exec(output);
		return match ? Number(match[1]) : undefined;
	} catch {
		return undefined;
	}
}

function findNativeWasmOptOnPath(): string | undefined {
	const pathEnv = process.env.PATH ?? "";
	const names = process.platform === "win32"
		? ["wasm-opt.exe", "wasm-opt"]
		: ["wasm-opt"];

	for (const rawDir of pathEnv.split(delimiter)) {
		if (!rawDir) continue;
		// Skip JS-emulated binaryen shims that pnpm/npm prepend to PATH.
		if (rawDir.split(/[\\/]/).includes("node_modules")) continue;

		for (const name of names) {
			const candidate = join(rawDir, name);
			try {
				if (!statSync(candidate).isFile()) continue;
				accessSync(candidate, constants.X_OK);
			} catch {
				continue;
			}

			const version = wasmOptVersion(candidate);
			if (version !== undefined && version >= MIN_NATIVE_WASM_OPT_VERSION) {
				return candidate;
			}
		}
	}

	return undefined;
}

function resolveWasmOpt(): string {
	const override = process.env.WASM_OPT?.trim();
	if (override) {
		return override;
	}

	const native = findNativeWasmOptOnPath();
	if (native) {
		return native;
	}

	const candidates = [
		resolve(process.cwd(), "node_modules/.bin/wasm-opt"),
		fileURLToPath(
			new URL(
				"../../packages/canvist-web/node_modules/.bin/wasm-opt",
				import.meta.url,
			),
		),
	];

	for (const candidate of candidates) {
		if (existsSync(candidate)) {
			return candidate;
		}
	}

	return "wasm-opt";
}

const wasmOpt = resolveWasmOpt();
const rawBytes = statSync(modulePath).size;
const flags = [
	modulePath,
	"-o",
	modulePath,
	"-O3",
];

if (!disableConverge && rawBytes < CONVERGE_MAX_RAW_BYTES) {
	flags.push("--converge");
}

flags.push(
	// No inlining of any kind: duplicated bodies compress worse under gzip/brotli.
	"--flexible-inline-max-function-size=0",
	"--always-inline-max-function-size=0",
	"--one-caller-inline-max-function-size=0",
	"--low-memory-unused",
	"--zero-filled-memory",
	"--strip-debug",
	"--strip-producers",
	"--strip-target-features",
	// Features Rust's wasm32-unknown-unknown target emits.
	"--enable-bulk-memory",
	"--enable-nontrapping-float-to-int",
	"--enable-sign-ext",
	"--enable-mutable-globals",
	"--enable-reference-types",
	"--enable-multivalue",
);

if (enableSimd) {
	flags.push("--enable-simd");
}

execFileSync(wasmOpt, flags, { stdio: "inherit" });

// `wasm-bindgen` duplicates Rust doc comments into both `<name>.d.ts` and
// `<name>.js`. Keeping them in `.d.ts` preserves IDE tooltips while stripping
// `/** ... */` blocks from `.js` shrinks published npm glue (leaving `/* ... */`
// pragmas such as `/* @ts-self-types */` intact).
if (modulePath.endsWith("_bg.wasm")) {
	const gluePath = `${modulePath.slice(0, -"_bg.wasm".length)}.js`;

	if (existsSync(gluePath)) {
		const source = readFileSync(gluePath, "utf8");
		const stripped = source.replace(
			/^[ \t]*\/\*\*[\s\S]*?\*\/[ \t]*\r?\n/gm,
			"",
		);

		if (stripped.length < source.length) {
			writeFileSync(gluePath, stripped, "utf8");
		}
	}
}
