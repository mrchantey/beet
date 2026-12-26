function(worked){
	'use strict';
	const clean = (text) => (text ?? '').replace(/\s+/g, ' ').trim();
	const tag = (node) => node.localName;
	const inputs = {
		button: 'button', submit: 'button', reset: 'button', image: 'button', checkbox: 'checkbox',
		radio: 'radio', range: 'slider', number: 'spinbutton', search: 'searchbox', file: 'file',
	};
	const roles = {
		a: 'link', button: 'button', summary: 'button', textarea: 'textbox', img: 'img', iframe: 'frame',
		h1: 'heading', h2: 'heading', h3: 'heading', h4: 'heading', h5: 'heading', h6: 'heading',
	};
	const role = (node) => {
		const declared = clean(node.getAttribute('role')).split(' ')[0];
		if (declared) return declared;
		if (tag(node) === 'input') return inputs[node.type] ?? 'textbox';
		if (tag(node) === 'select') return node.multiple ? 'listbox' : 'combobox';
		if (tag(node) === 'a' && !node.hasAttribute('href')) return '';
		return roles[tag(node)] ?? (node.isContentEditable ? 'textbox' : '');
	};
	// a field once seen as a password's is one still where its page shows it as text
	const passwords = (globalThis[Symbol.for('beet/passwords')] ??= new WeakSet());
	const spelled = /\b(pass ?(word|code|phrase)|passwd|pwd|otp|totp|pin|2fa|mfa|(one time|verification|security|login|sign in|auth(entication)?) (pass)?code)\b/i;
	// what only its user may type: what the page says is so, or calls so
	const secret = (node) => {
		if (node.type === 'password') passwords.add(node);
		if (passwords.has(node)) return true;
		const typed = tag(node) === 'textarea' || node.isContentEditable
			|| (tag(node) === 'input' && !inputs[node.type]);
		return typed && [node.getAttribute('autocomplete'), node.getAttribute('name'), node.id, name(node)]
			.some((said) => spelled.test((said ?? '').replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/[^\p{L}\p{N}]+/gu, ' ')));
	};
	const texts = (nodes) => clean([...nodes].map((node) => node?.textContent).join(' '));
	// a label's words but what the field in it holds, which changes as it is typed in
	const said = (label, field) => {
		if (label === field) return '';
		if (label.nodeType === Node.TEXT_NODE) return label.data;
		return [...label.childNodes].map((child) => said(child, field)).join('');
	};
	const name = (node) => {
		const by = (node.getAttribute('aria-labelledby') ?? '').split(/\s+/).filter(Boolean);
		const field = ['input', 'textarea', 'select'].includes(tag(node)) || node.isContentEditable;
		const pressed = tag(node) === 'input' && inputs[node.type] === 'button';
		return texts(by.map((id) => node.getRootNode().getElementById?.(id)))
			|| clean(node.getAttribute('aria-label'))
			|| clean([...node.labels ?? []].map((label) => said(label, node)).join(' '))
			|| (pressed && clean(node.value || node.alt || node.type))
			|| clean(node.getAttribute('alt'))
			|| (!field && clean(node.innerText ?? node.textContent))
			|| texts([...node.querySelectorAll('img[alt]')].map((img) => ({ textContent: img.alt })))
			|| clean(node.getAttribute('placeholder'))
			|| clean(node.getAttribute('title'))
			|| '';
	};
	const value = (node) => {
		if (secret(node)) return null;
		if (tag(node) === 'select') return texts(node.selectedOptions);
		if (['checkbox', 'radio'].includes(node.type)) return node.checked ? 'checked' : 'unchecked';
		if (tag(node) === 'textarea' || (tag(node) === 'input' && inputs[node.type] !== 'button')) return node.value;
		if (node.isContentEditable) return clean(node.innerText);
		return node.getAttribute('aria-checked') ?? null;
	};
	const describe = (node) => ({
		role: role(node),
		name: name(node),
		value: value(node),
		secret: secret(node),
		disabled: node.matches(':disabled') || node.getAttribute('aria-disabled') === 'true',
	});
	if (this) return describe(this);

	const nodes = [...document.querySelectorAll(worked)];
	const places = new Map(nodes.map((node, place) => [node, place]));
	const items = [];
	let line = '';
	const flush = () => {
		const text = clean(line);
		line = '';
		if (text) items.push({ role: 'text', name: text });
	};
	// `named` where the words are the name of a field told of by itself
	const walk = (node, named = false) => {
		if (node.nodeType === Node.TEXT_NODE) {
			if (!named) line += node.data;
			return;
		}
		if (node.nodeType !== Node.ELEMENT_NODE) return;
		const { display, visibility } = getComputedStyle(node);
		if (display === 'none') return;
		const place = places.get(node);
		const known = place !== undefined || ['heading', 'img', 'frame'].includes(role(node));
		if (known && visibility === 'visible') {
			flush();
			const item = describe(node);
			if (place !== undefined || item.name) items.push({ ...item, place });
			return;
		}
		if (visibility !== 'visible') {
			// what is below one hidden may show itself again
			for (const child of node.children) walk(child, named);
			return;
		}
		const inline = display.startsWith('inline') || display === 'contents';
		if (!inline) flush();
		named ||= tag(node) === 'label' && places.has(node.control);
		for (const child of node.childNodes) walk(child, named);
		if (!inline || tag(node) === 'br') flush();
	};
	if (document.body) walk(document.body);
	flush();
	return { count: nodes.length, items };
}
