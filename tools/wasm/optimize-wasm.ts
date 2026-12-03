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
import { existsSync, statSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const CONVERGE_MAX_RAW_BYTES = 2_500_000;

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

function resolveWasmOpt(): string {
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
