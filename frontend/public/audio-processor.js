class AudioProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.bufferSize = 4096;
    this.buffer = new Float32Array(this.bufferSize);
    this.bufferIndex = 0;
  }

  process(inputs, outputs, parameters) {
    const input = inputs[0];
    if (!input || !input[0]) return true;

    const inputChannel = input[0];

    for (let i = 0; i < inputChannel.length; i++) {
      this.buffer[this.bufferIndex++] = inputChannel[i];

      if (this.bufferIndex >= this.bufferSize) {
        // Downsample from sampleRate (e.g., 44100 or 48000) to target 16000 Hz
        const pcm16 = this.downsampleTo16k(this.buffer, sampleRate);
        this.port.postMessage(pcm16, [pcm16.buffer]);
        this.bufferIndex = 0;
      }
    }

    return true;
  }

  downsampleTo16k(buffer, sourceSampleRate) {
    if (sourceSampleRate === 16000) {
      const pcm16 = new Int16Array(buffer.length);
      for (let i = 0; i < buffer.length; i++) {
        const s = Math.max(-1, Math.min(1, buffer[i]));
        pcm16[i] = s < 0 ? s * 0x8000 : s * 0x7FFF;
      }
      return pcm16;
    }

    const ratio = sourceSampleRate / 16000;
    const newLength = Math.round(buffer.length / ratio);
    const result = new Int16Array(newLength);

    for (let i = 0; i < newLength; i++) {
      const index = Math.round(i * ratio);
      if (index < buffer.length) {
        const s = Math.max(-1, Math.min(1, buffer[index]));
        result[i] = s < 0 ? s * 0x8000 : s * 0x7FFF;
      }
    }

    return result;
  }
}

registerProcessor('audio-processor', AudioProcessor);
