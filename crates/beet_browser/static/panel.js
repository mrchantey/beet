// Shows the extension's own pages, which its world renders, and passes back each
// link and form. A site is shared from here since a browser takes that only from
// a click.
const api = globalThis.browser ?? chrome;
let here = "/";
let asked = 0;
// what is typed is kept until it is sent, each field by its form and name
const typed = new Map();
const fields = () => [...document.querySelectorAll("form [name]")]
	.filter((field) => field.type !== "hidden")
	.map((field) => [`${field.form.getAttribute("action")} ${field.name}`, field]);
const show = async (method, path) => {
	const turn = ++asked;
	const { status, location, html } = await api.runtime.sendMessage({ method, path });
	if (location && status >= 300 && status < 400) {
		// sent, so typed no more
		for (const [key, field] of fields()) {
			if (key.startsWith(`${path.split("?")[0]} `)) {
				typed.delete(key);
				field.value = field.defaultValue;
			}
		}
		return show("GET", location);
	}
	// another has been asked for since
	if (method === "GET" && turn !== asked) return;
	for (const [key, field] of fields()) {
		if (field.value !== field.defaultValue) typed.set(key, field.value);
		else typed.delete(key);
	}
	const focused = fields().find(([, field]) => field === document.activeElement)?.[0];
	const page = new DOMParser().parseFromString(html, "text/html");
	document.title = page.title;
	for (const { name, value } of page.documentElement.attributes) document.documentElement.setAttribute(name, value);
	document.head.replaceChildren(...page.head.childNodes);
	document.body.replaceWith(page.body);
	for (const [key, field] of fields()) {
		if (typed.has(key)) field.value = typed.get(key);
		if (key === focused) field.focus();
	}
	if (method === "GET") here = path;
	document.documentElement.dataset.status = status;
};
addEventListener("click", (ev) => {
	const site = ev.target.closest("[data-share]")?.dataset.share;
	if (site) {
		ev.preventDefault();
		// asked before anything is awaited, or the browser forgets the click
		return void api.permissions.request({ origins: [site] });
	}
	const link = ev.target.closest("a[href]");
	const url = link && new URL(link.href);
	if (url?.origin !== location.origin) return;
	ev.preventDefault();
	show("GET", url.pathname + url.search);
});
addEventListener("submit", (ev) => {
	ev.preventDefault();
	const form = ev.target;
	const url = new URL(form.getAttribute("action") ?? here, location.origin);
	url.search = new URLSearchParams(new FormData(form, ev.submitter));
	show(form.method.toUpperCase(), url.pathname + url.search);
});
new BroadcastChannel("BEET_CHANNEL").onmessage = () => show("GET", here);
show("GET", here);
