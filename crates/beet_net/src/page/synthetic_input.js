// One step of a person's input as script can give it: the events a browser would
// dispatch, then what it would do on them, which it does for no untrusted one but
// a click. `state` is one page's, kept from one step to the next.
function (state, action, value) {
	const editable = (node) =>
		node?.isContentEditable
		|| node?.matches?.("textarea, input:not([type=button], [type=checkbox], [type=color], [type=file], [type=image], [type=radio], [type=range], [type=reset], [type=submit])");
	const held = (key) => state.held?.has(key) ?? false;
	const modifiers = () => ({
		altKey: held("Alt"),
		ctrlKey: held("Control"),
		shiftKey: held("Shift"),
	});
	const focused = () => {
		let node = document.activeElement ?? document.body;
		while (node.shadowRoot?.activeElement) node = node.shadowRoot.activeElement;
		return node;
	};
	const pointer = (names, target, buttons, detail) => {
		const init = {
			bubbles: true, cancelable: true, composed: true, view: window,
			clientX: state.x, clientY: state.y, button: 0, buttons, detail,
			...modifiers(),
		};
		return names.map((name) => target.dispatchEvent(
			name.startsWith("pointer")
				? new PointerEvent(name, { ...init, pointerId: 1, pointerType: "mouse", isPrimary: true })
				: new MouseEvent(name, init),
		)).every((allowed) => allowed);
	};
	const under = () => {
		let node = document.elementFromPoint(state.x, state.y);
		while (node?.shadowRoot) {
			const inner = node.shadowRoot.elementFromPoint(state.x, state.y);
			if (!inner || inner === node) break;
			node = inner;
		}
		return node;
	};
	const click = (target) => {
		if (!target.disabled) pointer(["click"], target, 0, 1);
	};
	const moveCaret = (node, toEnd) => {
		if (node.isContentEditable) {
			getSelection().modify("move", toEnd ? "forward" : "backward", "lineboundary");
			return;
		}
		const place = toEnd ? node.value.length : 0;
		// an input whose type has no selection, ie a number's, has no caret to move
		try { node.setSelectionRange(place, place); } catch { }
	};
	const choose = (select, index) => {
		if (index < 0 || index === select.selectedIndex) return;
		select.selectedIndex = index;
		select.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
		select.dispatchEvent(new Event("change", { bubbles: true }));
	};
	const typeAhead = (select, char) => {
		const now = performance.now();
		const typed = now - (state.typedAt ?? -Infinity) < 1000 ? state.typed + char : char;
		state.typed = typed;
		state.typedAt = now;
		// a first character moves on from the option chosen, any later one holds it
		const start = Math.max(select.selectedIndex, 0) + (typed.length === 1 ? 1 : 0);
		const count = select.options.length;
		for (let step = 0; step < count; step++) {
			const index = (start + step) % count;
			const option = select.options[index];
			if (!option.disabled && option.label.toLowerCase().startsWith(typed.toLowerCase()))
				return choose(select, index);
		}
	};
	const enter = (node) => {
		if (node.isContentEditable) return document.execCommand("insertParagraph");
		if (node.matches("textarea")) return document.execCommand("insertLineBreak");
		if (node.matches("a[href], button, summary, input:is([type=button], [type=reset], [type=submit], [type=image])"))
			return click(node);
		if (!node.form || !node.matches("input")) return;
		const submit = [...node.form.elements].find((part) => part.type === "submit" || part.type === "image");
		if (submit) click(submit);
		else node.form.requestSubmit();
	};
	const press = (node, key) => {
		if (held("Control") || held("Alt")) return;
		if (key === "Enter") return enter(node);
		if (node.matches("select")) {
			if (key === "ArrowDown") return choose(node, Math.min(node.selectedIndex + 1, node.options.length - 1));
			if (key === "ArrowUp") return choose(node, Math.max(node.selectedIndex - 1, 0));
			if ([...key].length === 1) return typeAhead(node, key);
			return;
		}
		if (editable(node)) {
			if ([...key].length === 1) return document.execCommand("insertText", false, key);
			if (key === "Backspace") return document.execCommand("delete");
			if (key === "Delete") return document.execCommand("forwardDelete");
			if (key === "End" || key === "Home") return moveCaret(node, key === "End");
		}
	};
	const codes = {
		Backspace: 8, Tab: 9, Enter: 13, Shift: 16, Control: 17, Alt: 18,
		Escape: 27, " ": 32, PageUp: 33, PageDown: 34, End: 35, Home: 36,
		ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Delete: 46,
	};
	const keyboard = (name, target, key) => {
		const code = codes[key] ?? ([...key].length === 1 ? key.toUpperCase().charCodeAt(0) : 0);
		return target.dispatchEvent(new KeyboardEvent(name, {
			key, bubbles: true, cancelable: true, composed: true, view: window,
			// what a page written before `key` reads
			keyCode: code, which: code,
			...modifiers(),
		}));
	};

	switch (action) {
		case "movePointer": {
			const box = value.getBoundingClientRect();
			state.x = box.left + box.width / 2;
			state.y = box.top + box.height / 2;
			const target = under();
			if (!target) throw new Error("the pointer was moved out of view");
			if (target !== state.over) {
				if (state.over?.isConnected) pointer(["pointerout", "mouseout"], state.over, 0, 0);
				pointer(["pointerover", "mouseover"], target, 0, 0);
			}
			state.over = target;
			pointer(["pointermove", "mousemove"], target, 0, 0);
			return;
		}
		case "pressPointer": {
			const target = under();
			if (!target) return;
			state.pressed = target;
			if (!pointer(["pointerdown", "mousedown"], target, 1, 1)) return;
			const focusable = target.closest(
				"a[href], button, input, select, textarea, summary, [tabindex], [contenteditable]",
			);
			if (focusable) focusable.focus({ preventScroll: true });
			else focused().blur?.();
			return;
		}
		case "releasePointer": {
			const target = under();
			const pressed = state.pressed;
			state.pressed = null;
			if (!target) return;
			pointer(["pointerup", "mouseup"], target, 0, 1);
			// a click is of what holds both the press and the release
			let clicked = pressed;
			while (clicked && !clicked.contains(target)) clicked = clicked.parentElement;
			if (clicked) click(clicked);
			return;
		}
		case "pressKey": {
			const target = focused();
			const allowed = keyboard("keydown", target, value);
			(state.held ??= new Set()).add(value);
			if (!allowed) return;
			// only a key that writes is told of again
			if (([...value].length === 1 || value === "Enter") && !keyboard("keypress", target, value))
				return;
			press(focused(), value);
			return;
		}
		case "releaseKey": {
			state.held?.delete(value);
			const target = focused();
			const allowed = keyboard("keyup", target, value);
			// a space presses its button as it is let go
			if (allowed && value === " "
				&& target.matches("button, summary, input:is([type=button], [type=checkbox], [type=radio], [type=reset], [type=submit])"))
				click(target);
			return;
		}
	}
}
