import { assertEquals, assertExists } from "@std/assert";
import { estimate, plans, quote } from "../../src/data/plans.ts";

const BILLING = new URL("../../../docs/src/cloud/billing.md", import.meta.url);
const none = { openSource: false, smallTeam: false };

function money(cell: string): number[] {
	return [...cell.matchAll(/\$([\d,.]+)/g)].map((match) =>
		Number(match[1]?.replace(/,/g, ""))
	);
}

Deno.test("plans match the provisional table in docs/src/cloud/billing.md", async () => {
	const markdown = await Deno.readTextFile(BILLING);
	const rows = markdown
		.split("\n")
		.filter((line) => /^\| (Hobby|Builder|Scale|Enterprise) /.test(line))
		.map((line) => line.split("|").slice(1, -1).map((cell) => cell.trim()));
	assertEquals(rows.length, 4, "billing.md should list four plans");

	for (const [name = "", price = "", included = "", overage = ""] of rows) {
		const plan = plans.find((entry) => entry.name === name);
		assertExists(plan, `website has no ${name} plan`);
		const [monthly, annual] = money(price);
		assertEquals(plan.monthly, monthly, `${name} monthly price`);
		if (annual !== undefined) {
			assertEquals(plan.annual, annual, `${name} annual price`);
		}
		const mads = Number(included.replace(/,/g, ""));
		assertEquals(
			plan.includedMads,
			Number.isNaN(mads) ? undefined : mads,
			`${name} included MADs`,
		);
		assertEquals(plan.overagePer1000, money(overage)[0], `${name} overage`);
	}
});

Deno.test("hobby is free up to its cap and unavailable past it", () => {
	const hobby = plans.find((plan) => plan.id === "hobby");
	assertExists(hobby);
	assertEquals(quote(hobby, 1_000, "monthly", none)?.total, 0);
	assertEquals(quote(hobby, 1_001, "monthly", none), undefined);
});

Deno.test("overage is billed per started 1,000 MADs", () => {
	const builder = plans.find((plan) => plan.id === "builder");
	assertExists(builder);
	assertEquals(quote(builder, 10_001, "monthly", none)?.overage, 2);
	assertEquals(quote(builder, 25_000, "monthly", none)?.total, 29 + 15 * 2);
	assertEquals(quote(builder, 25_000, "annual", none)?.total, 24 + 15 * 2);
});

Deno.test("estimate picks the cheapest plan and hands large usage to a contract", () => {
	assertEquals(estimate(500, "monthly", none).best?.plan.id, "hobby");
	assertEquals(estimate(25_000, "monthly", none).best?.plan.id, "builder");
	// Builder at 200k: 29 + 190 * 2 = 409; Scale: 349 + 50 * 1.5 = 424. Builder still wins.
	assertEquals(estimate(200_000, "monthly", none).best?.plan.id, "builder");
	assertEquals(estimate(400_000, "monthly", none).best?.plan.id, "scale");
	assertEquals(estimate(5_000_000, "monthly", none).contract, true);
});

Deno.test("discounts: Builder is free for open source, small teams pay half", () => {
	assertEquals(
		estimate(5_000, "monthly", { openSource: true, smallTeam: false }).best
			?.total,
		0,
	);
	assertEquals(
		estimate(25_000, "monthly", { openSource: false, smallTeam: true }).best
			?.total,
		(29 + 30) / 2,
	);
});

Deno.test("open source waives the whole Builder invoice and never stacks with small team", () => {
	const builder = plans.find((plan) => plan.id === "builder");
	assertExists(builder);
	const both = { openSource: true, smallTeam: true };
	// The coupon is 100% off, so overage is covered too.
	const waived = quote(builder, 25_000, "monthly", {
		openSource: true,
		smallTeam: false,
	});
	assertEquals(waived?.total, 0);
	assertEquals(waived?.waived, true);
	assertEquals(waived?.overage, 30);
	// One coupon per subscription: the better one (the waiver) applies alone.
	assertEquals(quote(builder, 25_000, "monthly", both)?.total, 0);
	assertEquals(estimate(25_000, "monthly", both).best?.plan.id, "builder");
	// Other plans keep the small-team half.
	const scale = plans.find((plan) => plan.id === "scale");
	assertExists(scale);
	assertEquals(quote(scale, 25_000, "monthly", both)?.waived, false);
	assertEquals(quote(scale, 25_000, "monthly", both)?.total, 349 / 2);
});

Deno.test("conversion prices and the open-source waiver match billing.md", async () => {
	const markdown = await Deno.readTextFile(BILLING);
	const line =
		markdown.split("\n").find((entry) =>
			entry.startsWith("Conversions cost")
		) ?? "";
	const [builderEach, scaleEach] = money(line);
	assertEquals(
		plans.find((plan) => plan.id === "builder")?.conversionEach,
		builderEach,
	);
	assertEquals(
		plans.find((plan) => plan.id === "scale")?.conversionEach,
		scaleEach,
	);
	// The calculator waives Builder's overage for open source, so the docs say so too.
	assertEquals(/Builder free, overage included/.test(line), true);
	for (const plan of plans) {
		if (plan.conversionEach === undefined) continue;
		assertEquals(
			plan.features.some((feature) =>
				feature.includes(`$${plan.conversionEach} each`)
			),
			true,
			`${plan.name} lists its conversion price`,
		);
	}
});
