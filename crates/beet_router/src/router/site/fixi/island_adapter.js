// Beet's adapter around fixi, after the constants `IslandScript::adapter`
// prepends: the global guarding one install per document (`GLOBAL`), the
// library's url and integrity (`FIXI_SRC`, `FIXI_INTEGRITY`), the response
// header naming an island (`HEADER`), the page-load event (`PAGE_LOAD`), the
// attributes `IslandControl` writes (`MANAGED`, `OPTIONAL_TARGET`,
// `TRANSITION`, `OPS`).
//
// fixi owns every request and swap. The adapter owns only beet's policy, and
// only for a control marked `MANAGED`, leaving any other fixi control as fixi
// has it: a refused swap or method never initializes, a request carries the
// body beet chooses and never an enclosing form's fields, a response swaps
// only when it is a successful html fragment naming the island it lands in,
// and a failure keeps whatever the island shows.
(() => {
	if (globalThis[GLOBAL]) return;
	globalThis[GLOBAL] = { fixi: FIXI_SRC };

	const SWAPS = ["innerHTML", "afterbegin", "beforeend", "none"];
	const METHODS = ["GET", "POST"];
	const managed = (elt) => elt instanceof Element && elt.hasAttribute(MANAGED);
	const warn = (elt, message) => console.warn(`beet island: ${message}`, elt);
	const uuid = () =>
		crypto.randomUUID?.() ??
		"10000000-1000-4000-8000-100000000000".replace(/[018]/g, (c) =>
			(c ^ (crypto.getRandomValues(new Uint8Array(1))[0] & (15 >> (c / 4)))).toString(16),
		);

	// refuse a control beet cannot keep inside its region before fixi binds
	// it, and bind beet's hooks to the control itself, since a control that
	// leaves the document no longer reaches a listener on it
	document.addEventListener("fx:init", (ev) => {
		const elt = ev.target;
		if (!managed(elt)) return;
		const swap = elt.getAttribute("fx-swap");
		const method = (elt.getAttribute("fx-method") ?? "GET").toUpperCase();
		const target = elt.getAttribute("fx-target");
		let refused = null;
		if (!SWAPS.includes(swap)) refused = `fx-swap="${swap}" escapes its island`;
		else if (!METHODS.includes(method)) refused = `fx-method="${method}" is not GET or POST`;
		else if (target) {
			try {
				document.querySelector(target);
			} catch {
				refused = `fx-target="${target}" is no selector`;
			}
		}
		if (refused) {
			ev.preventDefault();
			warn(elt, `refused, ${refused}`);
		} else if (!elt.__beetHooks) {
			elt.__beetHooks = true;
			// fixi's events bubble, so a control nested in another is not its
			for (const [name, hook] of HOOKS)
				elt.addEventListener(name, (ev) => ev.target === ev.currentTarget && hook(ev));
		}
	});

	// the request beet sends: same origin, html, its own body, no transition
	const config = (ev) => {
		const elt = ev.currentTarget;
		const cfg = ev.detail.cfg;
		const cancel = (why) => {
			ev.preventDefault();
			warn(elt, `sent nothing, ${why}`);
		};
		if (new URL(cfg.action, location.href).origin !== location.origin)
			return cancel(`fx-action="${cfg.action}" is another origin`);
		// fixi falls back to the control when its target selector matches nothing
		const selector = elt.getAttribute("fx-target");
		if (selector && !document.querySelector(selector)) {
			if (elt.getAttribute(OPTIONAL_TARGET) !== "optional")
				return cancel(`fx-target="${selector}" matches nothing`);
			cfg.swap = "none";
		}
		if (cfg.swap !== "none" && cfg.target.localName !== "beet-island")
			return cancel(`its target <${cfg.target.localName}> is not a server island`);
		cfg.island = cfg.swap === "none" ? null : cfg.target.getAttribute("name");
		cfg.headers.Accept = "text/html";
		cfg.mode = "same-origin";
		cfg.credentials = "same-origin";
		cfg.redirect = "follow";
		if (cfg.method === "GET") {
			cfg.body = new URLSearchParams();
		} else {
			cfg.cache = "no-store";
			cfg.headers["Content-Type"] = "application/json";
			cfg.body = JSON.stringify({
				ops: JSON.parse(elt.getAttribute(OPS) ?? "[]"),
				page: location.pathname,
				island: cfg.island ?? undefined,
				// the load's token names its change, so a retry changes it once
				token: cfg.trigger?.detail?.token,
			});
		}
		if (!elt.hasAttribute(TRANSITION)) cfg.transition = null;
	};

	const before = (ev) => {
		const cfg = ev.detail.cfg;
		if (cfg.swap !== "none") cfg.target.setAttribute("aria-busy", "true");
	};

	// swap only a successful html fragment naming the island it lands in
	const after = (ev) => {
		const elt = ev.currentTarget;
		const cfg = ev.detail.cfg;
		const response = cfg.response;
		const keep = (why) => {
			ev.preventDefault();
			warn(elt, `${cfg.method} ${cfg.action} kept the island's content, ${why}`);
		};
		if (!response.ok) return keep(`status ${response.status}`);
		if (response.redirected && new URL(response.url).origin !== location.origin)
			return keep(`redirected to ${response.url}`);
		if (cfg.swap === "none") return;
		if (!cfg.target.isConnected) return keep("its island left the document");
		const named = response.headers.get(HEADER);
		if (named !== cfg.island) return keep(`the response names island "${named}", not "${cfg.island}"`);
		const media = response.headers.get("content-type") ?? "";
		if (!/^text\/html\b/i.test(media)) return keep(`the response is ${media || "untyped"}, not html`);
	};

	const error = (ev) => warn(ev.currentTarget, `${ev.detail.cfg.action} failed, ${ev.detail.error}`);

	// fixi's finally runs before its swap, so it only clears the busy state
	const done = (ev) => {
		const cfg = ev.detail.cfg;
		if (cfg.swap !== "none") cfg.target.removeAttribute("aria-busy");
	};

	const HOOKS = [
		["fx:config", config],
		["fx:before", before],
		["fx:after", after],
		["fx:error", error],
		["fx:finally", done],
	];

	// the one way to rebind a control whose attributes changed: fixi reads
	// its trigger as it binds, so the control is unbound and bound again
	globalThis[GLOBAL].rebind = (elt) => {
		if (elt.__fixi) elt.removeEventListener(elt.__fixi.evt, elt.__fixi);
		delete elt.__fixi;
		elt.dispatchEvent(new CustomEvent("fx:process", { bubbles: true }));
	};

	// one page load, relayed to every control it triggers with a token of its
	// own, a control fixi has yet to bind firing once it does
	const fire = (elt, token) => elt.dispatchEvent(new CustomEvent(PAGE_LOAD, { detail: { token } }));
	document.addEventListener(PAGE_LOAD, (ev) => {
		if (ev.target !== document) return;
		const token = uuid();
		for (const elt of document.querySelectorAll(`[${MANAGED}][fx-trigger="${PAGE_LOAD}"]`)) {
			if (elt.__fixi) fire(elt, token);
			else elt.__beetLoad = token;
		}
	});
	document.addEventListener(
		"fx:inited",
		(ev) => {
			const elt = ev.target;
			const token = elt.__beetLoad;
			if (token === undefined) return;
			delete elt.__beetLoad;
			fire(elt, token);
		},
		true,
	);

	// a served document loading is a page load; a late install is not, unless the
	// navigation that asked for it was done before it arrived
	const load = () => document.dispatchEvent(new CustomEvent(PAGE_LOAD));
	if (document.readyState === "loading")
		document.addEventListener("DOMContentLoaded", load);
	else if (document.currentScript?.hasAttribute("data-page-load")) load();

	// the library, from this origin, unless the page already carries it; one
	// arriving after the document loaded starts the scan its own listener missed
	if (!document.__fixi_mo && !document.querySelector("script[data-beet-fixi]")) {
		const script = document.createElement("script");
		script.src = FIXI_SRC;
		script.integrity = FIXI_INTEGRITY;
		script.dataset.beetFixi = "";
		script.onload = () => {
			if (document.readyState === "loading") return;
			document.__fixi_mo.observe(document.documentElement, { childList: true, subtree: true });
			document.body.dispatchEvent(new CustomEvent("fx:process", { bubbles: true }));
		};
		script.onerror = () => console.warn(`beet island: ${FIXI_SRC} did not load, islands keep their fallback`);
		document.head.append(script);
	}
})();
