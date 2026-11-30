// Beatlab output limiter: a look-ahead brickwall peak limiter (stereo-linked),
// run as an AudioWorklet after the loudness-normalization gain.
//
// For every input sample it works out the gain needed to keep that sample
// under the ceiling. A sliding-window minimum over the look-ahead, an
// upward-only release smoother and a box filter of the same length turn that
// into a smooth gain curve which is guaranteed to be at or below the needed
// gain by the time the (delayed) sample is output. Peaks never exceed the
// ceiling, nothing is clipped, and gain changes are spread over the window
// instead of bending the waveform.
//
// The player only lets a track's measured true peak reach ~1 dB above the
// ceiling, so in practice this is a safety net that rarely does any work.
class BeatlabLimiter extends AudioWorkletProcessor {
  static get parameterDescriptors() {
    return [{ name: 'ceiling', defaultValue: 0.891, minValue: 0.1, maxValue: 1, automationRate: 'k-rate' }];
  }

  constructor(options) {
    super();
    const o = (options && options.processorOptions) || {};
    this.L = Math.max(16, Math.round((sampleRate * (o.lookaheadMs || 5)) / 1000));
    this.rel = Math.exp(-1 / ((sampleRate * (o.releaseMs || 300)) / 1000));
    this.delay = [new Float32Array(this.L), new Float32Array(this.L)];
    this.dPos = 0;
    // Monotonic deque for the sliding-window minimum.
    this.winVal = new Float64Array(this.L);
    this.winIdx = new Float64Array(this.L);
    this.head = 0;
    this.tail = 0;
    this.n = 0;
    this.smooth = 1;
    this.box = new Float64Array(this.L).fill(1);
    this.boxPos = 0;
    this.boxSum = this.L;
  }

  process(inputs, outputs, params) {
    const input = inputs[0];
    const output = outputs[0];
    if (!output || !output.length) return true;
    const frames = output[0].length;
    const ceil = params.ceiling[0];
    const inL = input && input[0] ? input[0] : null;
    const inR = input && input.length > 1 ? input[1] : inL;
    const outL = output[0];
    const outR = output.length > 1 ? output[1] : null;
    const L = this.L;
    const dl = this.delay[0];
    const dr = this.delay[1];
    const wv = this.winVal;
    const wi = this.winIdx;
    const box = this.box;
    for (let i = 0; i < frames; i++) {
      const xl = inL ? inL[i] : 0;
      const xr = inR ? inR[i] : 0;
      const peak = Math.max(Math.abs(xl), Math.abs(xr));
      const need = peak > ceil ? ceil / peak : 1;
      const n = this.n++;
      while (this.tail > this.head && wv[(this.tail - 1) % L] >= need) this.tail--;
      wv[this.tail % L] = need;
      wi[this.tail % L] = n;
      this.tail++;
      while (wi[this.head % L] <= n - L) this.head++;
      const target = wv[this.head % L];
      // Instant attack (smoothed by the box filter), slow release.
      this.smooth = target < this.smooth ? target : target + (this.smooth - target) * this.rel;
      this.boxSum += this.smooth - box[this.boxPos];
      box[this.boxPos] = this.smooth;
      this.boxPos = (this.boxPos + 1) % L;
      const g = Math.min(1, this.boxSum / L);
      // Delay the audio by L-1 samples so the gain lands on the peak.
      const p = this.dPos;
      const q = (p + 1) % L;
      dl[p] = xl;
      dr[p] = xr;
      outL[i] = dl[q] * g;
      if (outR) outR[i] = dr[q] * g;
      this.dPos = q;
    }
    return true;
  }
}

registerProcessor('beatlab-limiter', BeatlabLimiter);
