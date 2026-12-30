// Loopback Soniox protocol for voice_live.py. No PCM, tokens or headers are logged.
import { appendFileSync, writeFileSync } from "node:fs";

const key = (await Bun.stdin.text()).trim();
if (!key) throw new Error("Missing fixture key");

type Stream = {
  id: number;
  configured: boolean;
  blocks: number;
  samples: number;
  short: boolean;
  revisions: number;
  eos: boolean;
  final: boolean;
};

function fail(reason: string) {
  writeFileSync("failure", reason);
}

let connections = 0;
const endpoint = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  fetch(request, server) {
    if (
      new URL(request.url).pathname === "/transcribe-websocket" &&
      request.headers.get("authorization") === "Bearer " + key &&
      connections < 4 &&
      server.upgrade(request, {
        data: {
          id: ++connections, configured: false, blocks: 0, samples: 0, short: false,
          revisions: 0, eos: false, final: false,
        },
      })
    ) return;
    // This includes unexpected model requests and retries through the WAV path.
    fail("Unexpected provider request");
    return new Response(null, { status: 403 });
  },
  websocket: {
    data: {} as Stream,
    maxPayloadLength: 256 * 1024,
    message(ws, message) {
      const s = ws.data;
      function reject() {
        fail("Invalid Soniox stream");
        ws.close(1008);
      }
      if (s.eos) return reject();
      if (typeof message !== "string") {
        // A 120 ms block of 16 kHz mono PCM16. Finish can flush one short tail.
        const size = message.byteLength;
        if (!s.configured || s.short || !size || size % 2 || size > 3840) return reject();
        s.short = size < 3840;
        s.samples += size / 2;
        s.blocks++;
        if (s.blocks === 1 || s.blocks === 4) {
          const text = s.blocks === 1 ? "check" : "check the draft";
          ws.send(JSON.stringify({ tokens: [{ text, is_final: false }] }));
          s.revisions++;
        }
        return;
      }
      if (message === "") {
        // Empty text, never empty binary, signals end of audio.
        if (s.id === 1 || s.revisions !== 2) return reject();
        s.eos = true;
        setTimeout(() => {
          if (ws.readyState !== 1) return;
          ws.send(JSON.stringify({ tokens: [
            { text: s.id === 2 ? "Discarded." : "Check the draft.", is_final: true },
            { text: "<fin>", is_final: true },
          ] }));
          ws.send(JSON.stringify({ tokens: [], finished: true }));
          s.final = true;
        }, s.id === 2 ? 2600 : 250);
        return;
      }
      try {
        const config = JSON.parse(message);
        if (s.configured) {
          if (config.type !== "keepalive") reject();
          return;
        }
        if (
          "api_key" in config || config.model !== "stt-rt-v6" ||
          config.audio_format !== "pcm_s16le" || config.sample_rate !== 16000 ||
          config.num_channels !== 1 || JSON.stringify(config.language_hints) !== '["ru","en"]'
        ) return reject();
        s.configured = true;
      } catch {
        reject();
      }
    },
    close(ws) {
      appendFileSync("streams.jsonl", JSON.stringify(ws.data) + "\n");
    },
  },
});
console.log(endpoint.port);
