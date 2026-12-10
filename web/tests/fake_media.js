// Stand-ins for WebCodecs and WebAudio in the Node tests (Node has neither). They keep what they
// were asked and answer as the browser's would, without any real encoding: an "encoded" picture
// is `frame.size` bytes of a pattern the decoder side can check.

export function fakeMedia(options = {}) {
  const log = {
    videoConfigs: [], encoded: [], decodedVideo: [], decoderConfigs: [],
    audioConfigs: [], audioEncoded: 0, decodedAudio: [], audioDecoderConfigs: [], started: [], contexts: [],
  };
  const vp9 = options.vp9 !== false;
  let clock = 0;

  const pattern = (n, seed) => {
    const out = new Uint8Array(n);
    for (let i = 0; i < n; i += 1) out[i] = (i * 7 + seed) & 0xff;
    return out;
  };

  class VideoFrame {
    constructor(init = {}) {
      this.displayWidth = init.width || 640;
      this.displayHeight = init.height || 360;
      this.timestamp = init.timestamp || 0;
      this.size = init.size || 1000;
      this.seed = init.seed || 0;
      this.closed = false;
    }
    close() { this.closed = true; }
  }

  class VideoEncoder {
    static async isConfigSupported(config) {
      return { supported: config.codec === 'vp8' || (vp9 && config.codec.startsWith('vp09')), config };
    }
    constructor({ output, error }) { this.output = output; this.error = error; this.state = 'unconfigured'; this.encodeQueueSize = 0; }
    configure(config) { this.config = config; this.state = 'configured'; log.videoConfigs.push(config); }
    encode(frame, opts) {
      const key = !!(opts && opts.keyFrame);
      const data = pattern(frame.size, frame.seed);
      log.encoded.push({ key, size: frame.size, seed: frame.seed, width: frame.displayWidth });
      const timestamp = frame.timestamp;
      queueMicrotask(() => this.output({
        type: key ? 'key' : 'delta', timestamp, byteLength: data.length, copyTo: (dest) => dest.set(data),
      }));
    }
    close() { this.state = 'closed'; }
  }

  class EncodedVideoChunk {
    constructor({ type, timestamp, data }) { this.type = type; this.timestamp = timestamp; this.data = new Uint8Array(data); }
  }

  class VideoDecoder {
    constructor({ output, error }) { this.output = output; this.error = error; this.state = 'unconfigured'; }
    configure(config) { this.config = config; this.state = 'configured'; log.decoderConfigs.push(config); }
    decode(chunk) {
      log.decodedVideo.push({ type: chunk.type, data: chunk.data, codec: this.config.codec });
      queueMicrotask(() => this.output(new VideoFrame({ width: 640, height: 360 })));
    }
    close() { this.state = 'closed'; }
  }

  class AudioData {
    constructor(init) {
      this.format = init.format;
      this.sampleRate = init.sampleRate;
      this.numberOfFrames = init.numberOfFrames;
      this.numberOfChannels = init.numberOfChannels;
      this.timestamp = init.timestamp;
      this.data = init.data;
    }
    copyTo(dest) { dest.fill(0.25); }
    close() { this.closed = true; }
  }

  class AudioEncoder {
    constructor({ output }) { this.output = output; this.state = 'unconfigured'; this.count = 0; }
    configure(config) { this.config = config; this.state = 'configured'; log.audioConfigs.push(config); }
    encode(data) {
      log.audioEncoded += 1;
      this.count += 1;
      const packet = Uint8Array.of(0x4f, this.count & 0xff, data.numberOfFrames & 0xff);
      queueMicrotask(() => this.output({ byteLength: packet.length, copyTo: (dest) => dest.set(packet) }));
    }
    close() { this.state = 'closed'; }
  }

  class EncodedAudioChunk {
    constructor({ type, timestamp, data }) { this.type = type; this.timestamp = timestamp; this.data = new Uint8Array(data); }
  }

  class AudioDecoder {
    constructor({ output }) { this.output = output; this.state = 'unconfigured'; }
    configure(config) { this.config = config; this.state = 'configured'; log.audioDecoderConfigs.push(config); }
    decode(chunk) {
      log.decodedAudio.push(chunk.data);
      const config = this.config;
      queueMicrotask(() => this.output(new AudioData({
        sampleRate: config.sampleRate, numberOfFrames: config.sampleRate / 50, numberOfChannels: config.numberOfChannels,
      })));
    }
    close() { this.state = 'closed'; }
  }

  class AudioContext {
    constructor(opts = {}) {
      this.sampleRate = opts.sampleRate || 48000;
      this.currentTime = 10;
      this.destination = {};
      this.state = 'running';
      log.contexts.push(this);
    }
    resume() { return Promise.resolve(); }
    close() { this.state = 'closed'; return Promise.resolve(); }
    createBuffer(channels, frames, rate) {
      return { numberOfChannels: channels, length: frames, sampleRate: rate, duration: frames / rate, copyToChannel() {} };
    }
    createBufferSource() {
      return { connect() {}, start: (at) => log.started.push({ ctx: this, at }) };
    }
  }

  /** A track whose pieces (frames or sound) the test pushes. */
  function track(kind) {
    let controller;
    const readable = new ReadableStream({ start(c) { controller = c; } });
    const listeners = {};
    return {
      kind,
      readable,
      push(piece) { controller.enqueue(piece); },
      addEventListener(name, fn) { listeners[name] = fn; },
      removeEventListener(name) { delete listeners[name]; },
      fire(name) { if (listeners[name]) listeners[name](); },
    };
  }

  class MediaStreamTrackProcessor {
    constructor({ track: t }) { this.readable = t.readable; }
  }

  const screenStream = () => {
    const t = track('video');
    return { track: t, getVideoTracks: () => [t], getAudioTracks: () => [] };
  };
  const micStream = () => {
    const t = track('audio');
    return {
      track: t,
      getVideoTracks: () => [],
      getAudioTracks: () => [t],
      speak(n = 1) {
        for (let i = 0; i < n; i += 1) t.push(new AudioData({ sampleRate: 48000, numberOfFrames: 960, numberOfChannels: 1, timestamp: i * 20000 }));
      },
    };
  };

  const media = {
    VideoEncoder, VideoDecoder, EncodedVideoChunk, VideoFrame,
    AudioEncoder, AudioDecoder, EncodedAudioChunk, AudioData, AudioContext,
    MediaStreamTrackProcessor,
    document: {},
    navigator: { mediaDevices: { getDisplayMedia() {}, getUserMedia() {} } },
    now: () => clock,
  };
  return {
    media, log, VideoFrame, screenStream, micStream,
    setClock(t) { clock = t; },
    get clock() { return clock; },
  };
}
