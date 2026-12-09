/**
 * Lets the browser paint and handle input before the next step of a long
 * start-up (a module's evaluation, then a mount, then a run), so a slow
 * phone sees several short tasks instead of one long one.
 */
export function yieldToMain(): Promise<void> {
	const scheduler = (globalThis as {
		scheduler?: { yield?: () => Promise<void> };
	}).scheduler;
	if (typeof scheduler?.yield === "function") return scheduler.yield();
	return new Promise((resolve) => setTimeout(resolve, 0));
}
