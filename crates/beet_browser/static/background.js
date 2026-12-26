// Starts the runtime the extension carries, handing it the functions it may ask
// of a page, and hands it what the panel asks. The build names the runtime,
// the package it runs and the hosts it is held to.
globalThis.browser ??= chrome;
import init, { respond_extension, run_extension } from "./BEET_RUNTIME.js";
import functions from "./functions.js";

globalThis.beetFunctions = functions;
const extension = browser.runtime.getURL("");
// a worker refuses a module that awaits as it loads
const started = init({ module_or_path: browser.runtime.getURL("BEET_RUNTIME.wasm") });

// Chromium's debugger, in an extension given it. Cancel on the browser's bar stops
// it until its user starts it again, so that is heard here as the background loads
// and kept past it
let kept;
if (browser.debugger) {
	const setStopped = (stopped) => {
		globalThis.beetDebugger.stopped = stopped;
		return browser.storage.local.set({ stopped });
	};
	globalThis.beetDebugger = { stopped: false, setStopped };
	browser.debugger.onDetach.addListener((from, reason) => { if (reason === "canceled_by_user") setStopped(true); });
	// the browser goes on holding what a background held as it died, which this one
	// would neither know of nor let go
	const lost = async () => {
		for (const { id } of await browser.tabs.query({})) await browser.debugger.detach({ tabId: id }).catch(() => {});
	};
	kept = Promise.all([
		browser.storage.local.get("stopped").then(({ stopped }) => { globalThis.beetDebugger.stopped ||= !!stopped; }),
		lost(),
	]);
}
started.then(() => kept).then(() => run_extension("BEET_PACKAGE", BEET_HOSTS));

// A browser starts a stopped background only for an event listened to as it
// loads. These wake it and no more: the world reads what changed for itself.
browser.permissions.onAdded.addListener(() => {});
browser.permissions.onRemoved.addListener(() => {});

const answer = async ({ method, path }) => {
	await started;
	const response = await respond_extension(new Request(new URL(path, extension), { method, headers: { accept: "text/html" } }));
	return { status: response.status, location: response.headers.get("location"), html: await response.text() };
};
browser.runtime.onMessage.addListener((message, sender, send) => {
	// a site's page wakes the background as it loads and is told nothing
	if (!sender.url?.startsWith(extension)) return;
	answer(message).then(send, (err) => send({ status: 500, html: String(err) }));
	return true;
});

// the button opens the panel, each browser's own
if (browser.sidePanel) browser.sidePanel.setPanelBehavior({ openPanelOnActionClick: true });
else browser.action.onClicked.addListener(() => browser.sidebarAction.toggle());
