import { join } from "node:path";
import {
  mkdirSync,
  writeFileSync,
  realpathSync,
  symlinkSync,
  appendFileSync,
  existsSync,
} from "node:fs";
import assert from "node:assert/strict";
// Launch only with the temporary home created by the opt-in Rust test.
// Core's actual files routes, write service and cross-host forwarder come
// from a local OpenRig checkout. The machine registry is synthetic.
const checkout = realpathSync(Bun.argv[2]);
const daemon = join(checkout, "packages/daemon/src");
const { Hono } = await import(join(checkout, "node_modules/hono/dist/index.js"));
const { filesRoutes } = await import(join(daemon, "routes/files.ts"));
const { FileWriteService } = await import(join(daemon, "domain/files/file-write-service.ts"));
const { hostReadThrough } = await import(join(daemon, "domain/hosts/read-through.ts"));
const { setSelfHostId } = await import(join(daemon, "domain/hosts/fanout-contract.ts"));

const base = realpathSync(process.env.HOME!);
assert(
  (base.startsWith("/private/tmp/") || base.startsWith("/tmp/")) &&
    base.endsWith("/lab-files") &&
    !existsSync(join(base, ".started")),
);
writeFileSync(join(base, ".started"), "synthetic-only", { flag: "wx" });
setSelfHostId("test-local");
function serve(label: string, peer = 0) {
  const root = join(base, label);
  mkdirSync(join(root, "review"), { recursive: true });
  const f = (n: string, t: string | Buffer) => writeFileSync(join(root, n), t);
  f(
    "first-turn.md",
    "# First-turn review\n\nUse the selected account on the first message.\n\n## Checks\n\n| Scenario | Result |\n|---|---|\n| New chat | Passed |\n| Existing chat | Passed |\n| Reconnect | Passed |\n",
  );
  f("review/note.md", "# Release notes\n\nReviewed on " + label + ".\n");
  f("review/summary.md", "# Workflow summary\n\nHost " + label + ".\n");
  f("handoff.txt", "Initial text on " + label + ".");
  f(
    "mark.svg",
    '<svg width="220" height="160" xmlns="http://www.w3.org/2000/svg"><rect x="50" y="20" width="120" height="120" rx="24" fill="#8165f4"/><path d="M80 52H140L80 108H140" fill="none" stroke="white" stroke-linecap="round" stroke-linejoin="round" stroke-width="10"/></svg>',
  );
  f(
    "logo.png",
    Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
      "base64",
    ),
  );
  f("partial.txt", "Text for truncation check.\n".repeat(40000));
  f("binary.bin", Buffer.from([0, 1, 2]));
  symlinkSync(join(base, ".started"), join(root, "outside"));
  const allowlist = [{ name: "work", canonicalPath: realpathSync(root) }];
  const write = new FileWriteService({ allowlist, auditFilePath: join(base, label + "-audit.jsonl") });
  const app = new Hono();
  const registry = {
    hosts: peer
      ? [
          {
            id: "Build server",
            transport: "http",
            url: "http://127.0.0.1:" + peer,
            hostId: "test-remote",
            status: "reachable",
          },
        ]
      : [],
  };
  app.use("*", async (c, next) => {
    c.set("filesAllowlist", allowlist);
    c.set("fileWriteService", write);
    c.set("hostRegistryLoader", () => ({ ok: true, registry }));
    await next();
    appendFileSync(
      join(base, "requests.jsonl"),
      JSON.stringify({ label, method: c.req.method, route: c.req.path, status: c.res.status }) + "\n",
    );
  });
  if (peer) app.use("/api/*", hostReadThrough());
  app.get("/api/hosts", (c) => c.json(registry));
  app.route("/api/files", filesRoutes());
  return Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: app.fetch });
}
const other = serve("paired"),
  local = serve("local", other.port);
console.log("http://127.0.0.1:" + local.port);
