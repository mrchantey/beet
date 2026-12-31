// The audio worklet `CaptureWorklet::file` holds: it posts a microphone's audio
// to rust, mono, in runs of four render quanta.
class BeetCapture extends AudioWorkletProcessor {
	constructor() { super(); this.run = []; this.len = 0; }
	process(inputs) {
		const input = inputs[0];
		if (input && input[0]) {
			this.run.push(input[0].slice());
			this.len += input[0].length;
			if (this.len >= 512) {
				const samples = new Float32Array(this.len);
				let offset = 0;
				for (const block of this.run) { samples.set(block, offset); offset += block.length; }
				this.port.postMessage(samples, [samples.buffer]);
				this.run = []; this.len = 0;
			}
		}
		return true;
	}
}
registerProcessor('beet-capture', BeetCapture);
