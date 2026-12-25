// makes a key of the person's own in their browser: its private half is shown
// to them and never sent, its public half fills the form
(() => {
	const form = document.querySelector("[data-own-key]")?.closest("form");
	const make = document.querySelector("[data-own-key]");
	const kept = document.querySelector("[data-own-key-kept]");
	if (!form || !make || !kept || !globalThis.crypto?.subtle) return;
	const ALPHABET =
		"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
	const multibase = (bytes) => {
		let number = bytes.reduce((sum, byte) => sum * 256n + BigInt(byte), 0n);
		let text = "";
		for (; number > 0n; number /= 58n) {
			text = ALPHABET[Number(number % 58n)] + text;
		}
		return "z" + text;
	};
	const decode = (text) =>
		Uint8Array.from(
			atob(text.replaceAll("-", "+").replaceAll("_", "/")),
			(letter) => letter.charCodeAt(0),
		);
	make.hidden = false;
	make.addEventListener("click", async () => {
		const pair = await crypto.subtle.generateKey(
			{ name: "ECDSA", namedCurve: "P-256" },
			true,
			["sign"],
		);
		const jwk = await crypto.subtle.exportKey("jwk", pair.privateKey);
		const y = decode(jwk.y);
		// each led by what kind of key it is, as every tool of the network
		// writes one
		const secret = multibase([0x86, 0x26, ...decode(jwk.d)]);
		const point = [0x80, 0x24, 2 + (y[31] & 1), ...decode(jwk.x)];
		form.elements.key.value = "did:key:" + multibase(point);
		const text = kept.querySelector("textarea");
		text.value = secret;
		kept.hidden = false;
		text.focus();
		text.select();
		const file = kept.querySelector("a");
		file.href = URL.createObjectURL(
			new Blob([`${text.dataset.whose}\n${secret}\n`], {
				type: "text/plain",
			}),
		);
	});
})();
