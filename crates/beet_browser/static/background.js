// Starts the runtime the extension carries, handing it the functions it may ask
// of a page. The build names the runtime and the package it runs.
globalThis.browser ??= chrome;
import init, { run_extension } from "./BEET_RUNTIME.js";
import functions from "./functions.js";

globalThis.beetFunctions = functions;
// a worker refuses a module that awaits as it loads
init({ module_or_path: browser.runtime.getURL("BEET_RUNTIME.wasm") })
	.then(() => run_extension("BEET_PACKAGE"));
